//! Small bounded TTL cache used for metadata, previews and chapter content.
//!
//! Values are cloned while the lock is held; callers never hold the mutex
//! across an `.await`.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

struct Entry<V> {
    inserted_at: Instant,
    sequence: u64,
    value: V,
}

struct Inner<K, V> {
    entries: HashMap<K, Entry<V>>,
    next_sequence: u64,
}

pub struct TtlCache<K, V> {
    ttl: Duration,
    capacity: usize,
    clock: Arc<dyn Clock>,
    inner: Mutex<Inner<K, V>>,
}

impl<K, V> TtlCache<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    pub fn new(ttl: Duration, capacity: usize, clock: Arc<dyn Clock>) -> Self {
        Self {
            ttl,
            capacity: capacity.max(1),
            clock,
            inner: Mutex::new(Inner {
                entries: HashMap::new(),
                next_sequence: 0,
            }),
        }
    }

    pub fn with_system_clock(ttl: Duration, capacity: usize) -> Self {
        Self::new(ttl, capacity, Arc::new(SystemClock))
    }

    pub fn get(&self, key: &K) -> Option<V> {
        let now = self.clock.now();
        let mut inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if inner
            .entries
            .get(key)
            .is_some_and(|entry| {
                now.saturating_duration_since(entry.inserted_at) >= self.ttl
            })
        {
            inner.entries.remove(key);
        }
        inner.entries.get(key).map(|entry| entry.value.clone())
    }

    pub fn insert(&self, key: K, value: V) {
        let now = self.clock.now();
        let mut inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.entries.retain(|_, entry| {
            now.saturating_duration_since(entry.inserted_at) < self.ttl
        });
        let sequence = inner.next_sequence;
        inner.next_sequence = inner.next_sequence.wrapping_add(1);
        inner.entries.insert(
            key,
            Entry {
                inserted_at: now,
                sequence,
                value,
            },
        );
        while inner.entries.len() > self.capacity {
            let Some(oldest) = inner
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.sequence)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            inner.entries.remove(&oldest);
        }
    }

    pub fn clear(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entries
            .clear();
    }

    pub fn len(&self) -> usize {
        let now = self.clock.now();
        let mut inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.entries.retain(|_, entry| {
            now.saturating_duration_since(entry.inserted_at) < self.ttl
        });
        inner.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct FakeClock {
        now: Mutex<Instant>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                now: Mutex::new(Instant::now()),
            }
        }

        fn advance(&self, duration: Duration) {
            let mut now = self.now.lock().unwrap();
            *now += duration;
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            *self.now.lock().unwrap()
        }
    }

    #[test]
    fn ttl_expires_and_rebuilds() {
        let clock = Arc::new(FakeClock::new());
        let cache = TtlCache::new(Duration::from_secs(10), 2, clock.clone());
        cache.insert("a".to_string(), 1);
        assert_eq!(cache.get(&"a".to_string()), Some(1));
        clock.advance(Duration::from_secs(9));
        assert_eq!(cache.get(&"a".to_string()), Some(1));
        clock.advance(Duration::from_secs(1));
        assert_eq!(cache.get(&"a".to_string()), None);
        cache.insert("a".to_string(), 2);
        assert_eq!(cache.get(&"a".to_string()), Some(2));
    }

    #[test]
    fn capacity_evicts_oldest_inserted_entry() {
        let clock = Arc::new(FakeClock::new());
        let cache = TtlCache::new(Duration::from_secs(60), 2, clock);
        cache.insert("a".to_string(), 1);
        cache.insert("b".to_string(), 2);
        cache.insert("c".to_string(), 3);
        assert_eq!(cache.get(&"a".to_string()), None);
        assert_eq!(cache.get(&"b".to_string()), Some(2));
        assert_eq!(cache.get(&"c".to_string()), Some(3));
    }

    #[test]
    fn keys_are_isolated() {
        let cache = TtlCache::with_system_clock(Duration::from_secs(60), 4);
        cache.insert(("book".to_string(), 1usize), "one".to_string());
        cache.insert(("book".to_string(), 2usize), "two".to_string());
        assert_eq!(
            cache.get(&("book".to_string(), 1usize)),
            Some("one".to_string())
        );
        assert_eq!(
            cache.get(&("book".to_string(), 2usize)),
            Some("two".to_string())
        );
        assert_eq!(cache.get(&("other".to_string(), 1usize)), None);
    }
}


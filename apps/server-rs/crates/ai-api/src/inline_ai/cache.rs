//! Ghost 预判的进程内 LRU 缓存（64 条，TTL 5 分钟）。
//!
//! 同一锚点 / 同一上下文在短时间内重复停笔（移开光标又移回来）时直接命中，
//! 不再调用上游模型。

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CAPACITY: usize = 64;
const TTL: Duration = Duration::from_secs(300);

struct Entry {
    value: String,
    inserted_at: Instant,
    seq: u64,
}

struct GhostCache {
    entries: Mutex<HashMap<u64, Entry>>,
    seq: AtomicU64,
}

fn cache() -> &'static GhostCache {
    static CACHE: OnceLock<GhostCache> = OnceLock::new();
    CACHE.get_or_init(|| GhostCache {
        entries: Mutex::new(HashMap::new()),
        seq: AtomicU64::new(1),
    })
}

/// 计算缓存键：对传入片段与 `max_chars` 做进程内稳定哈希。
pub(crate) fn cache_key(parts: &[&str], max_chars: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    for part in parts {
        part.hash(&mut hasher);
    }
    max_chars.hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn get(key: u64) -> Option<String> {
    let mut guard = cache()
        .entries
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let expired = guard
        .get(&key)
        .map(|entry| entry.inserted_at.elapsed() >= TTL)
        .unwrap_or(false);
    if expired {
        guard.remove(&key);
        return None;
    }
    guard.get(&key).map(|entry| entry.value.clone())
}

pub(crate) fn put(key: u64, value: String) {
    let mut guard = cache()
        .entries
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.retain(|_, entry| entry.inserted_at.elapsed() < TTL);
    if !guard.contains_key(&key) && guard.len() >= CAPACITY {
        if let Some(oldest) = guard
            .iter()
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(key, _)| *key)
        {
            guard.remove(&oldest);
        }
    }
    let seq = cache().seq.fetch_add(1, Ordering::Relaxed);
    guard.insert(
        key,
        Entry {
            value,
            inserted_at: Instant::now(),
            seq,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_and_key_stability() {
        let key = cache_key(&["他推开门，", "屋里很暗。", "", ""], 18);
        assert_eq!(key, cache_key(&["他推开门，", "屋里很暗。", "", ""], 18));
        assert_ne!(key, cache_key(&["他推开门，", "屋里很暗。", "", ""], 25));
        put(key, "他停下脚步。".to_string());
        assert_eq!(get(key).as_deref(), Some("他停下脚步。"));
    }
}

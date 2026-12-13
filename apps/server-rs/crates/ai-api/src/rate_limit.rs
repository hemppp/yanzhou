//! 进程内限流（对应 TS `middleware/rate-limiter.ts`）。
//!
//! 语义：
//!   - 固定窗口（从窗口内第一次请求开始计时）；
//!   - 每用户维度（本地单用户固定为 `local-user`）；
//!   - `/api/ai/*` 常规端点 20 次/分钟，`/api/ai/ghost` 40 次/分钟；
//!   - 超限返回 429 + `Retry-After`，并始终附带
//!     `X-RateLimit-Limit / Remaining / Reset`。
//!
//! 与 TS 的差异（有意）：TS 的 `buckets` 是模块级 Map，所有 `rateLimit()`
//! 中间件实例（含 ghost）共享同一组计数，注释里「独立限流」的意图并未真正实现。
//! 这里为每个限流器维护独立计数桶，符合注释与产品语义。
//!
//! 限流只防「一分钟内打满」，与具体的 AI 服务商配置无关，也不区分版本 ——
//! 会员体系已于 2026-12-13 移除，不再有每日额度与会员豁免。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::http::HeaderValue;
use axum::response::Response;
use serde_json::json;

struct Entry {
    count: u32,
    reset_at_ms: i64,
}

pub struct RateLimiter {
    max_requests: u32,
    window_ms: i64,
    buckets: OnceLock<Mutex<HashMap<String, Entry>>>,
}

#[derive(Debug, Clone)]
pub struct LimitOutcome {
    pub limit: u32,
    pub remaining: u32,
    pub reset_at_secs: i64,
    pub retry_after_secs: Option<i64>,
}

impl RateLimiter {
    pub const fn new(max_requests: u32, window: Duration) -> Self {
        Self {
            max_requests,
            window_ms: window.as_millis() as i64,
            buckets: OnceLock::new(),
        }
    }

    pub fn check(&self, key: &str) -> LimitOutcome {
        let now = novel_db::now_ms();
        let mut buckets = self
            .buckets
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // 顺带清理过期条目，避免长期运行内存膨胀。
        if buckets.len() > 1024 {
            buckets.retain(|_, entry| entry.reset_at_ms >= now);
        }

        let entry = buckets.entry(key.to_string()).or_insert_with(|| Entry {
            count: 0,
            reset_at_ms: now + self.window_ms,
        });
        if entry.reset_at_ms < now {
            entry.count = 0;
            entry.reset_at_ms = now + self.window_ms;
        }
        entry.count += 1;

        let remaining = self.max_requests.saturating_sub(entry.count);
        let retry_after_secs = if entry.count > self.max_requests {
            let remaining_ms = (entry.reset_at_ms - now).max(0);
            Some((remaining_ms + 999) / 1000)
        } else {
            None
        };

        LimitOutcome {
            limit: self.max_requests,
            remaining,
            reset_at_secs: (entry.reset_at_ms + 999) / 1000,
            retry_after_secs,
        }
    }
}

pub static AI_RATE_LIMITER: RateLimiter = RateLimiter::new(20, Duration::from_secs(60));
pub static GHOST_RATE_LIMITER: RateLimiter = RateLimiter::new(40, Duration::from_secs(60));

fn header(value: impl ToString) -> HeaderValue {
    HeaderValue::from_str(&value.to_string()).unwrap_or_else(|_| HeaderValue::from_static("0"))
}

/// 把限流响应头写到任意响应上（成功 / 失败 / 429 都要带）。
pub fn apply_headers(response: &mut Response, outcome: &LimitOutcome) {
    let headers = response.headers_mut();
    headers.insert("x-ratelimit-limit", header(outcome.limit));
    headers.insert("x-ratelimit-remaining", header(outcome.remaining));
    headers.insert("x-ratelimit-reset", header(outcome.reset_at_secs));
    if let Some(retry) = outcome.retry_after_secs {
        headers.insert("retry-after", header(retry));
    }
}

/// 构建 429 响应体。
pub fn limited_body(retry_after_secs: i64) -> serde_json::Value {
    json!({
        "error": {
            "code": "RATE_LIMITED",
            "message": format!("请求过于频繁，请在 {retry_after_secs} 秒后重试"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_window_blocks_after_limit() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        assert!(limiter.check("u1").retry_after_secs.is_none());
        assert!(limiter.check("u1").retry_after_secs.is_none());
        let third = limiter.check("u1");
        assert!(third.retry_after_secs.is_some());
        assert_eq!(third.remaining, 0);
        // 不同 key 互不影响。
        assert!(limiter.check("u2").retry_after_secs.is_none());
    }
}

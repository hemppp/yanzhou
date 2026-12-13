//! 网页搜索路由：与 TS `modules/search.ts` + `search-service.ts` 对齐。
//!
//! `POST /api/search` 代理 DuckDuckGo：
//! 1. 命中 60s 内存缓存直接返回；
//! 2. 调用 Instant Answer JSON API（8s 超时）；
//! 3. 失败/无结果时回退到 HTML 端点（10s 超时）并解析结果。
//!
//! 响应形状：`{ "data": { "results": [{ "title", "url", "snippet" }] } }`。
//! 外部网络失败时返回空数组（与 TS `searchWeb` 一致）。
//!
//! 限流：每用户每分钟最多 10 次（固定窗口），进程内状态；超限返回 429
//! `RATE_LIMITED`，并附带 `X-RateLimit-*` / `Retry-After` 响应头。
//!
//! 与 TS 的差异：
//! - 缓存/限流清理依赖访问时惰性删除，不使用后台定时器（避免额外线程）；
//! - 请求体反序列化失败（类型不符）发生在限流之前，因此不计入配额且返回 axum 默认
//!   错误，而非 TS 的 400 `VALIDATION_ERROR`；
//! - 未引入 regex 依赖，HTML 解析以等价的手写扫描实现。

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::now_ms;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tracing::{error, warn};

use crate::AppState;

const CACHE_TTL_MS: i64 = 60_000;
const RATE_LIMIT_MAX: i64 = 10;
const RATE_WINDOW_MS: i64 = 60_000;

#[derive(Debug, Clone, Serialize)]
pub struct SearchResultItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

struct CacheEntry {
    results: Vec<SearchResultItem>,
    expire_at: i64,
}

struct RateEntry {
    count: i64,
    reset_at: i64,
}

static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
static RATE_BUCKETS: OnceLock<Mutex<HashMap<String, RateEntry>>> = OnceLock::new();
static HTTP_CLIENT: OnceLock<Client> = OnceLock::new();

fn cache_map() -> &'static Mutex<HashMap<String, CacheEntry>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rate_map() -> &'static Mutex<HashMap<String, RateEntry>> {
    RATE_BUCKETS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn http_client() -> &'static Client {
    HTTP_CLIENT.get_or_init(|| {
        Client::builder()
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/search", post(search))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchInput {
    query: Option<String>,
    max_results: Option<i64>,
}

enum RateDecision {
    Allowed { remaining: i64, reset_at: i64 },
    Limited { retry_after: i64, reset_at: i64 },
}

fn check_rate(user_id: &str, now: i64) -> RateDecision {
    let mut buckets = lock(rate_map());
    // 惰性清理过期桶（替代 TS 的 5 分钟定时器）。
    buckets.retain(|_, entry| entry.reset_at >= now);

    let key = format!("user:{user_id}");
    let entry = buckets.entry(key).or_insert(RateEntry {
        count: 0,
        reset_at: now + RATE_WINDOW_MS,
    });
    if entry.reset_at < now {
        entry.count = 0;
        entry.reset_at = now + RATE_WINDOW_MS;
    }
    entry.count += 1;

    if entry.count > RATE_LIMIT_MAX {
        let retry_after = ((entry.reset_at - now) + 999) / 1000;
        RateDecision::Limited {
            retry_after: retry_after.max(1),
            reset_at: entry.reset_at,
        }
    } else {
        RateDecision::Allowed {
            remaining: RATE_LIMIT_MAX - entry.count,
            reset_at: entry.reset_at,
        }
    }
}

fn add_rate_headers(headers: &mut HeaderMap, remaining: i64, reset_at: i64) {
    headers.insert(
        HeaderName::from_static("x-ratelimit-limit"),
        HeaderValue::from_static("10"),
    );
    if let Ok(value) = HeaderValue::from_str(&remaining.max(0).to_string()) {
        headers.insert(HeaderName::from_static("x-ratelimit-remaining"), value);
    }
    if let Ok(value) = HeaderValue::from_str(&((reset_at + 999) / 1000).to_string()) {
        headers.insert(HeaderName::from_static("x-ratelimit-reset"), value);
    }
}

fn rate_limited_response(retry_after: i64, reset_at: i64) -> Response {
    let body = json!({
        "error": {
            "code": "RATE_LIMITED",
            "message": format!("请求过于频繁，请在 {retry_after} 秒后重试"),
        }
    });
    let mut response = (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
    add_rate_headers(response.headers_mut(), 0, reset_at);
    if let Ok(value) = HeaderValue::from_str(&retry_after.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

async fn search(
    State(state): State<AppState>,
    Json(body): Json<SearchInput>,
) -> Response {
    // 本地版无登录态；限流按本地用户 id 分桶（等价 TS keyBy:'user'）。
    let user_id = match state.db.ensure_local_user().await {
        Ok(user_id) => user_id,
        Err(err) => {
            return AppError::internal(format!("本地用户初始化失败: {err}")).into_response()
        }
    };

    let now = now_ms();
    let (remaining, reset_at) = match check_rate(&user_id, now) {
        RateDecision::Limited {
            retry_after,
            reset_at,
        } => return rate_limited_response(retry_after, reset_at),
        RateDecision::Allowed {
            remaining,
            reset_at,
        } => (remaining, reset_at),
    };

    let validated: AppResult<(String, usize)> = (|| {
        let query = body
            .query
            .as_deref()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("搜索关键词不能为空"))?
            .to_string();
        // 与 JS String.length 对齐（UTF-16 码元）。
        if query.encode_utf16().count() > 500 {
            return Err(AppError::bad_request("搜索关键词过长"));
        }
        let max_results = body.max_results.unwrap_or(5);
        if !(1..=20).contains(&max_results) {
            return Err(AppError::bad_request("maxResults 必须在 1-20 之间"));
        }
        Ok((query, max_results as usize))
    })();

    let (query, max_results) = match validated {
        Ok(values) => values,
        Err(err) => {
            let mut response = err.into_response();
            add_rate_headers(response.headers_mut(), remaining, reset_at);
            return response;
        }
    };

    let results = search_web(&query, max_results).await;
    let mut response = Json(json!({ "data": { "results": results } })).into_response();
    *response.status_mut() = StatusCode::OK;
    add_rate_headers(response.headers_mut(), remaining, reset_at);
    response
}

fn cache_get(key: &str, now: i64) -> Option<Vec<SearchResultItem>> {
    let mut cache = lock(cache_map());
    match cache.get(key) {
        Some(entry) if entry.expire_at > now => Some(entry.results.clone()),
        Some(_) => {
            cache.remove(key);
            None
        }
        None => None,
    }
}

fn cache_put(key: &str, results: Vec<SearchResultItem>, expire_at: i64) {
    let mut cache = lock(cache_map());
    let now = now_ms();
    cache.retain(|_, entry| entry.expire_at >= now);
    cache.insert(
        key.to_string(),
        CacheEntry { results, expire_at },
    );
}

/// 执行网页搜索（带 60s 内存缓存）。
async fn search_web(query: &str, max_results: usize) -> Vec<SearchResultItem> {
    let cache_key = format!("{query}::{max_results}");
    let now = now_ms();
    if let Some(results) = cache_get(&cache_key, now) {
        return results;
    }

    if let Some(results) = query_duckduckgo_api(http_client(), query, max_results).await {
        if !results.is_empty() {
            cache_put(&cache_key, results.clone(), now_ms() + CACHE_TTL_MS);
        }
        return results;
    }

    match query_duckduckgo_html(http_client(), query, max_results).await {
        Ok(results) => {
            if !results.is_empty() {
                cache_put(&cache_key, results.clone(), now_ms() + CACHE_TTL_MS);
            }
            results
        }
        Err(err) => {
            error!("[SearchService] 所有搜索方式均失败: {err}");
            Vec::new()
        }
    }
}

/// DuckDuckGo Instant Answer API；失败或无结果返回 None，由上层回退 HTML。
async fn query_duckduckgo_api(
    client: &Client,
    query: &str,
    max_results: usize,
) -> Option<Vec<SearchResultItem>> {
    let url = format!(
        "https://api.duckduckgo.com/?q={}&format=json&skip_disambig=1&no_html=1",
        encode_uri_component(query)
    );

    let response = match client
        .get(url)
        .header(header::ACCEPT, "application/json")
        .timeout(Duration::from_secs(8))
        .send()
        .await
    {
        Ok(response) => response,
        Err(err) => {
            warn!("[SearchService] DuckDuckGo API 调用失败: {err}");
            return None;
        }
    };

    if !response.status().is_success() {
        return None;
    }

    let data: Value = match response.json().await {
        Ok(value) => value,
        Err(_) => return None,
    };

    let mut results = Vec::new();

    let abstract_text = data
        .get("AbstractText")
        .and_then(Value::as_str)
        .unwrap_or("");
    let abstract_url = data
        .get("AbstractURL")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !abstract_text.is_empty() && !abstract_url.is_empty() {
        let source = data
            .get("AbstractSource")
            .and_then(Value::as_str)
            .unwrap_or("");
        results.push(SearchResultItem {
            title: if source.is_empty() {
                "摘要".to_string()
            } else {
                source.to_string()
            },
            url: abstract_url.to_string(),
            snippet: abstract_text.to_string(),
        });
    }

    if let Some(items) = data.get("Results").and_then(Value::as_array) {
        for item in items.iter().take(max_results) {
            let text = item.get("Text").and_then(Value::as_str).unwrap_or("");
            let first_url = item
                .get("FirstURL")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !text.is_empty() && !first_url.is_empty() {
                let title = text.split(" - ").next().unwrap_or(text);
                let title = if title.is_empty() { text } else { title };
                results.push(SearchResultItem {
                    title: title.to_string(),
                    url: first_url.to_string(),
                    snippet: text.to_string(),
                });
            }
        }
    }

    if results.is_empty() {
        None
    } else {
        results.truncate(max_results);
        Some(results)
    }
}

/// DuckDuckGo HTML 回退端点。
async fn query_duckduckgo_html(
    client: &Client,
    query: &str,
    max_results: usize,
) -> anyhow::Result<Vec<SearchResultItem>> {
    let url = format!(
        "https://html.duckduckgo.com/html/?q={}&kl=cn-zh",
        encode_uri_component(query)
    );

    let response = client
        .get(url)
        .header(header::ACCEPT, "text/html")
        .header(
            header::USER_AGENT,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        )
        .timeout(Duration::from_secs(10))
        .send()
        .await?;

    if !response.status().is_success() {
        anyhow::bail!("DuckDuckGo HTML 请求失败: {}", response.status());
    }

    let html = response.text().await?;
    Ok(parse_duckduckgo_html(&html, max_results))
}

/// 解析 HTML 结果（等价 TS `parseDuckDuckGoHTML` 的正则与实体解码）。
fn parse_duckduckgo_html(html: &str, max_results: usize) -> Vec<SearchResultItem> {
    const ANCHOR: &str = "<a class=\"result__a\"";
    const SNIPPET: &str = "<a class=\"result__snippet\"";

    let mut results = Vec::new();
    let mut search_from = 0usize;

    while results.len() < max_results {
        let Some(rel) = html[search_from..].find(ANCHOR) else {
            break;
        };
        let anchor_start = search_from + rel;
        let Some(open_end_rel) = html[anchor_start..].find('>') else {
            break;
        };
        let open_end = anchor_start + open_end_rel;
        let Some(href) = extract_attr(&html[anchor_start..open_end], "href") else {
            search_from = open_end + 1;
            continue;
        };

        let title_start = open_end + 1;
        let Some(title_end_rel) = html[title_start..].find("</a>") else {
            break;
        };
        let title_end = title_start + title_end_rel;
        let raw_title = &html[title_start..title_end];
        if raw_title.contains('<') {
            // 正则 `([^<]*)` 不允许标题内出现标签；从下一个候选锚点继续。
            search_from = anchor_start + ANCHOR.len();
            continue;
        }

        let after_title = title_end + "</a>".len();
        let Some(snippet_rel) = html[after_title..].find(SNIPPET) else {
            break;
        };
        let snippet_start = after_title + snippet_rel;
        let Some(snippet_open_rel) = html[snippet_start..].find('>') else {
            break;
        };
        let snippet_open = snippet_start + snippet_open_rel;
        let content_start = snippet_open + 1;
        let Some(content_end_rel) = html[content_start..].find("</a>") else {
            break;
        };
        let content_end = content_start + content_end_rel;
        let raw_snippet = &html[content_start..content_end];

        let title = decode_html_entities(raw_title);
        let snippet = decode_html_entities(&strip_tags(raw_snippet));
        if !title.is_empty() && !snippet.is_empty() {
            results.push(SearchResultItem {
                title,
                url: href.to_string(),
                snippet,
            });
        }

        search_from = content_end + "</a>".len();
    }

    results
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// 去标签：等价 TS `replace(/<[^>]*>/g, '')`。
fn strip_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('<') {
        output.push_str(&rest[..pos]);
        let after = &rest[pos..];
        if let Some(end) = after.find('>') {
            rest = &after[end + 1..];
        } else {
            output.push_str(after);
            rest = "";
            break;
        }
    }
    output.push_str(rest);
    output
}

/// 解码有限 HTML 实体，等价 TS `decodeHTMLEntities`。
fn decode_html_entities(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        output.push_str(&rest[..pos]);
        let after = &rest[pos..];
        match after[1..].find(';') {
            Some(rel) => {
                if rel == 0 {
                    // `&;` 不匹配 TS 的 `&[^;]+;`，原样保留 &。
                    output.push('&');
                    rest = &after[1..];
                } else {
                    let entity = &after[..rel + 2];
                    output.push_str(replacement_for(entity).unwrap_or(entity));
                    rest = &after[rel + 2..];
                }
            }
            None => {
                output.push_str(after);
                rest = "";
            }
        }
    }
    output.push_str(rest);
    output
}

fn replacement_for(entity: &str) -> Option<&'static str> {
    match entity {
        "&amp;" => Some("&"),
        "&lt;" => Some("<"),
        "&gt;" => Some(">"),
        "&quot;" => Some("\""),
        "&#39;" => Some("'"),
        "&nbsp;" => Some(" "),
        _ => None,
    }
}

/// 等价 JS `encodeURIComponent`（保留 A-Z a-z 0-9 - _ . ! ~ * ' ( )）。
fn encode_uri_component(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => output.push(byte as char),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                output.push('%');
                output.push(HEX[(byte >> 4) as usize] as char);
                output.push(HEX[(byte & 0x0F) as usize] as char);
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_html_results_like_ts_regex() {
        let html = concat!(
            "<a class=\"result__a\" href=\"https://example.com/1\">Example &amp; One</a>",
            "<span>noise</span>",
            "<a class=\"result__snippet\" href=\"x\">Snippet <b>bold</b> text</a>",
            "<a class=\"result__a\" href=\"https://example.com/2\">Second</a>",
            "<a class=\"result__snippet\">Second snippet</a>"
        );
        let results = parse_duckduckgo_html(html, 5);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Example & One");
        assert_eq!(results[0].url, "https://example.com/1");
        assert_eq!(results[0].snippet, "Snippet bold text");
        assert_eq!(results[1].title, "Second");
    }

    #[test]
    fn decodes_known_entities_only() {
        assert_eq!(decode_html_entities("a&amp;b&lt;c&gt;d&quot;e&#39;f&nbsp;g"), "a&b<c>d\"e'f g");
        assert_eq!(decode_html_entities("&unknown; &;"), "&unknown; &;");
    }

    #[test]
    fn encodes_like_encode_uri_component() {
        assert_eq!(encode_uri_component("a b&c"), "a%20b%26c");
        assert_eq!(encode_uri_component("中文"), "%E4%B8%AD%E6%96%87");
        assert_eq!(encode_uri_component("-_.!~*'()"), "-_.!~*'()");
    }
}

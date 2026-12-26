//! 浏览器端 API 客户端（fetch / gloo-net）。
//!
//! 与 React 版 `@novel-plugins/data-core/api/apiClient` 的合同保持一致：
//! - 同源 `/api`（开发态由 Vite/Rust 反代）
//! - 成功解包 `{ "data": ... }`
//! - 错误读取 `{ "error": { "code", "message" } }`
//! - 自动附加 `X-Project-Id`（项目级接口）

use std::cell::RefCell;
use std::fmt;

use futures::FutureExt;
use gloo_net::http::{Request, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde::Serialize;

thread_local! {
    static CURRENT_PROJECT_ID: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn set_current_project_id(id: Option<String>) {
    CURRENT_PROJECT_ID.with(|slot| *slot.borrow_mut() = id);
}

/// 当前项目 id 的快照（供面板在挂载时自行拉项目级数据）。
pub fn current_project_id_snapshot() -> Option<String> {
    current_project_id()
}

fn current_project_id() -> Option<String> {
    CURRENT_PROJECT_ID.with(|slot| slot.borrow().clone())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl ApiError {
    fn network(message: impl Into<String>) -> Self {
        Self { status: 0, code: "NETWORK_ERROR".into(), message: message.into() }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}): {}", self.code, self.status, self.message)
    }
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Deserialize)]
struct ErrorBody {
    code: String,
    message: String,
}

/// API 根路径。桌面/Web 同源部署；开发态由反代处理。
fn api_base() -> String {
    "/api".to_string()
}

fn with_common_headers(builder: RequestBuilder) -> RequestBuilder {
    let mut builder = builder.header("Accept", "application/json");
    if let Some(pid) = current_project_id() {
        builder = builder.header("X-Project-Id", &pid);
    }
    builder
}

/// 从「状态码 + 响应体原文」解出 `data`。GET 需要先拿到原文写缓存，
/// 所以把解码从 Response 上拆出来。
fn decode_text<T: DeserializeOwned>(status: u16, text: String) -> Result<T, ApiError> {
    if !(200..300).contains(&status) {
        if let Ok(err) = serde_json::from_str::<ErrorEnvelope>(&text) {
            return Err(ApiError {
                status,
                code: err.error.code,
                message: err.error.message,
            });
        }
        // 非标准错误体（如 axum 提取错误）保留原文，便于定位。
        return Err(ApiError {
            status,
            code: "HTTP_ERROR".into(),
            message: if text.is_empty() { format!("HTTP {status}") } else { text },
        });
    }
    let envelope: Envelope<T> = serde_json::from_str(&text).map_err(|e| ApiError {
        status,
        code: "INVALID_RESPONSE".into(),
        message: format!("响应不是合法 JSON 合同: {e}; body={text}"),
    })?;
    Ok(envelope.data)
}

async fn send<T: DeserializeOwned>(request: Request) -> Result<T, ApiError> {
    let response = request.send().await.map_err(|e| ApiError::network(e.to_string()))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| ApiError::network(e.to_string()))?;
    decode_text(status, text)
}

fn build(builder: RequestBuilder) -> Result<Request, ApiError> {
    builder.build().map_err(|e| ApiError::network(e.to_string()))
}

/// 进行中的 GET：同一缓存键的并发请求合并成一个。
///
/// 项目页里「快捷短语」和它的计数条、「批注高亮层」和章节头的批注数，
/// 会同时请求同一条路径。合并之后它们共用一次网络往返，
/// 回调各自拿到同一份结果。
type InflightText = futures::future::Shared<
    futures::future::LocalBoxFuture<'static, Result<String, ApiError>>,
>;

thread_local! {
    static INFLIGHT: RefCell<std::collections::HashMap<String, InflightText>> =
        RefCell::new(std::collections::HashMap::new());
}

/// 真正发请求并把成功响应写进缓存。
///
/// 失败（非 2xx）转成 `ApiError`：错误体走 `decode_text` 的解析分支，
/// 非标准错误体保留原文。这里**不做 unwrap** —— 2xx 之外若响应体恰好
/// 也是合法 `{data}`，`decode_text` 会返回 Ok，unwrap 会 panic。
async fn fetch_text(key: String, path: String) -> Result<String, ApiError> {
    let url = format!("{}{}", api_base(), &path);
    let request = build(with_common_headers(Request::get(&url)))?;
    let response = request.send().await.map_err(|e| ApiError::network(e.to_string()))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| ApiError::network(e.to_string()))?;
    if (200..300).contains(&status) {
        crate::services::cache::put(&key, &text);
        return Ok(text);
    }
    // 统一走错误解析；`T = serde_json::Value` 只是为了让成功分支类型成立。
    match decode_text::<serde_json::Value>(status, text.clone()) {
        Err(err) => Err(err),
        // 理论上不会到这里（2xx 以外 decode 仍成功），按 HTTP 错误兜底。
        Ok(_) => Err(ApiError {
            status,
            code: "HTTP_ERROR".into(),
            message: text,
        }),
    }
}

/// GET：缓存 → 进行中请求合并 → 网络。
///
/// 1. 命中 `services::cache`：同步反序列化返回，零网络；
/// 2. 已有同路径请求在飞：等它，不重复发；
/// 3. 都没有：发请求，成功后写缓存。
pub async fn api_get<T: DeserializeOwned>(path: &str) -> Result<T, ApiError> {
    let key = cache_key(path);
    if let Some(body) = crate::services::cache::get(&key) {
        if let Ok(envelope) = serde_json::from_str::<Envelope<T>>(&body) {
            return Ok(envelope.data);
        }
        // 缓存内容与当前类型不符（极少见：同一路径换了类型）→ 丢弃重拉。
        crate::services::cache::invalidate_all();
    }

    let shared = INFLIGHT.with(|map| {
        if let Some(existing) = map.borrow().get(&key) {
            return existing.clone();
        }
        let key_for_fetch = key.clone();
        let path = path.to_string();
        let fut = async move { fetch_text(key_for_fetch, path).await }
            // `boxed_local`：wasm 单线程，不需要 Send 约束。
            .boxed_local()
            .shared();
        map.borrow_mut().insert(key.clone(), fut.clone());
        fut
    });

    let text = shared.await;
    // 请求结束后从表里摘掉：后续请求要么命中缓存，要么重新发起。
    INFLIGHT.with(|map| {
        map.borrow_mut().remove(&key);
    });
    decode_text::<T>(200, text?)
}

/// 不读缓存、不写缓存的 GET。
///
/// 用于必须反映实时数据的接口（如删除影响预览、删除报告）：这些数据会在
/// 其它面板的写入后变化，30 秒 GET 缓存会给出过期的预览 / 旧报告。
pub async fn api_get_fresh<T: DeserializeOwned>(path: &str) -> Result<T, ApiError> {
    let url = format!("{}{}", api_base(), path);
    let request = build(with_common_headers(Request::get(&url)))?;
    let response = request.send().await.map_err(|e| ApiError::network(e.to_string()))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| ApiError::network(e.to_string()))?;
    decode_text(status, text)
}

/// 缓存键。
///
/// **默认只用路径**：绝大多数项目级接口把项目 id 写进了路径
/// （`/chapters/projects/{pid}`、`/outline/projects/{pid}` 等），或者资源 id
/// 本身全局唯一（`/chapters/{chapter_id}`）。如果这里再加「当前项目」前缀，
/// 从项目页回书架后当前项目还挂着，`/projects` 的键就变成 `<pid>:/projects`，
/// 和落地页预取写入的 `/projects` 对不上 —— 缓存全部落空。
///
/// 只有**靠 `X-Project-Id` 选数据、路径里没有项目 id** 的接口才需要前缀，
/// 目前是 Auto 工作台的 `/plugins/autowrite/*`。
fn cache_key(path: &str) -> String {
    let header_scoped = path.starts_with("/plugins/autowrite");
    match (header_scoped, current_project_id()) {
        (true, Some(pid)) => format!("{pid}:{path}"),
        _ => path.to_string(),
    }
}

pub async fn api_post<T: DeserializeOwned, B: Serialize>(path: &str, body: &B) -> Result<T, ApiError> {
    let url = format!("{}{}", api_base(), path);
    let request = with_common_headers(Request::post(&url))
        .header("Content-Type", "application/json")
        .json(body)
        .map_err(|e| ApiError::network(e.to_string()))?;
    let result = send(request).await;
    // 写成功后缓存一律失效：下一次读必须看到新数据。
    if result.is_ok() {
        crate::services::cache::invalidate_all();
    }
    result
}

pub async fn api_put<T: DeserializeOwned, B: Serialize>(path: &str, body: &B) -> Result<T, ApiError> {
    let url = format!("{}{}", api_base(), path);
    let request = with_common_headers(Request::put(&url))
        .header("Content-Type", "application/json")
        .json(body)
        .map_err(|e| ApiError::network(e.to_string()))?;
    let result = send(request).await;
    if result.is_ok() {
        crate::services::cache::invalidate_all();
    }
    result
}

/// PUT 并返回完整响应体（`{ data, impact? }`）。
///
/// 用于 `PUT /api/chapters/{id}`：清空正文触发联动清理时，`impact` 在顶层而不是
/// `data` 内；`api_put` 只解包 `data`，会把它丢掉。
pub async fn api_put_full<B: Serialize>(
    path: &str,
    body: &B,
) -> Result<serde_json::Value, ApiError> {
    let url = format!("{}{}", api_base(), path);
    let request = with_common_headers(Request::put(&url))
        .header("Content-Type", "application/json")
        .json(body)
        .map_err(|e| ApiError::network(e.to_string()))?;
    let response = request.send().await.map_err(|e| ApiError::network(e.to_string()))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| ApiError::network(e.to_string()))?;
    if !(200..300).contains(&status) {
        return match decode_text::<serde_json::Value>(status, text) {
            Err(err) => Err(err),
            Ok(_) => Err(ApiError {
                status,
                code: "HTTP_ERROR".into(),
                message: "HTTP error".into(),
            }),
        };
    }
    crate::services::cache::invalidate_all();
    serde_json::from_str::<serde_json::Value>(&text).map_err(|e| ApiError {
        status,
        code: "INVALID_RESPONSE".into(),
        message: format!("响应不是合法 JSON 合同: {e}"),
    })
}

pub async fn api_delete<T: DeserializeOwned>(path: &str) -> Result<T, ApiError> {
    let url = format!("{}{}", api_base(), path);
    let request = build(with_common_headers(Request::delete(&url)))?;
    let result = send(request).await;
    if result.is_ok() {
        crate::services::cache::invalidate_all();
    }
    result
}

// ---- 业务便捷方法（按需扩展） ----

pub async fn list_projects() -> Result<Vec<crate::models::Project>, ApiError> {
    api_get("/projects").await
}

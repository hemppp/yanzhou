//! 动态插件兼容层。
//!
//! 现有插件是 TypeScript + Cordis + Hono，运行时从磁盘 import，
//! 直接迁到 Rust 需要新的插件 ABI（WASM/WASI 或子进程协议）。在 ABI 落地前，
//! 本 crate 做两件事：
//!
//! 1. [`sidecar`]：管理 Bun 插件宿主进程（启动 / 日志 / 健康检查 / 优雅关闭）；
//! 2. [`router`]：把 `/api/plugins/*` 反向代理到该进程（`PLUGIN_HOST_URL`）。
//!
//! 未配置或 sidecar 未启动时，代理返回 `SERVICE_UNAVAILABLE`（503），
//! 不会静默 404。

use axum::body::Body;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use novel_core::{AppError, AppResult};

pub mod sidecar;

pub use sidecar::{Sidecar, SidecarConfig, Supervisor};

/// 读取 sidecar 的 `/api/health`。
///
/// 宿主 `/api/health` 用它把插件运行时状态（`plugins`）透传给前端与管理界面；
/// sidecar 不可达时返回 `None`，调用方保持空列表。
pub async fn fetch_health(base_url: &str) -> Option<serde_json::Value> {
    let url = format!("{}/api/health", base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(1500))
        .build()
        .ok()?;
    let response = client.get(&url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

#[derive(Clone)]
struct PluginHostState {
    base_url: Option<String>,
    client: reqwest::Client,
}

/// 构造 `/api/plugins/*` 反向代理路由。
///
/// `plugin_host_url` 为 `None` 时所有插件请求返回 503 `SERVICE_UNAVAILABLE`。
pub fn router(plugin_host_url: Option<String>) -> Router {
    router_from_base_url(
        plugin_host_url.map(|url| url.trim_end_matches('/').to_string()),
    )
}

/// 与 [`router`] 相同，但接受已启动 sidecar 的基地址。
pub fn router_for_sidecar(sidecar: &Sidecar) -> Router {
    router(Some(sidecar.base_url().to_string()))
}

fn router_from_base_url(base_url: Option<String>) -> Router {
    let state = PluginHostState {
        base_url,
        client: reqwest::Client::new(),
    };
    Router::new()
        // 精确路径也走代理：确保「未配置/未启动」时是 503 而不是 axum 的 404。
        .route("/api/plugins", any(proxy))
        .route("/api/plugins/", any(proxy))
        .route("/api/plugins/{*path}", any(proxy))
        // 插件管理器本身也是以插件身份挂载在 sidecar 中（Settings 页依赖）。
        .route("/api/plugin-manager", any(proxy))
        .route("/api/plugin-manager/", any(proxy))
        .route("/api/plugin-manager/{*path}", any(proxy))
        .with_state(state)
}

async fn proxy(State(state): State<PluginHostState>, request: Request) -> AppResult<Response> {
    let Some(base_url) = state.base_url.as_deref() else {
        return Err(AppError::Unavailable(
            "插件宿主未配置或未启动（设置 PLUGIN_HOST_URL，或由 Supervisor 启动 sidecar）"
                .to_string(),
        ));
    };

    let method = request.method().clone();
    let uri = request.uri().clone();
    let path_and_query = uri
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or(uri.path());
    let url = format!("{base_url}{path_and_query}");

    let headers = request.headers().clone();
    let body = axum::body::to_bytes(request.into_body(), 16 * 1024 * 1024)
        .await
        .map_err(|err| AppError::bad_request(format!("读取插件请求体失败: {err}")))?;

    let mut upstream = state.client.request(method.clone(), &url);
    for (name, value) in headers.iter() {
        if name == "host" || name == "content-length" {
            continue;
        }
        upstream = upstream.header(name, value);
    }
    if !body.is_empty() {
        upstream = upstream.body(body);
    }

    let response = upstream
        .send()
        .await
        .map_err(|err| AppError::Unavailable(format!("插件宿主不可达: {err}")))?;

    let status = response.status();
    let content_type = response.headers().get("content-type").cloned();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| AppError::Unavailable(format!("读取插件响应失败: {err}")))?;

    let mut builder = Response::builder().status(status);
    if let Some(value) = content_type {
        builder = builder.header("content-type", value);
    }
    builder
        .body(Body::from(bytes))
        .map_err(|err| AppError::internal(err.to_string()))
}

//! 三个内置插件面板的 Leptos 实现（对应 React 插件的 Web 面）：
//!
//! | key          | React 源                                                   | 数据来源 |
//! |--------------|------------------------------------------------------------|----------|
//! | `publish`    | `apps/plugins/manual/publish/web/*`                        | `/api/plugins/publish/*` |
//! | `typography` | `apps/plugins/shared/typography/web/index.tsx`             | 本机 localStorage + CSS 变量 |
//! | `factions`   | `apps/plugins/manual/worldbuilding/src/web/index.tsx`      | `/api/plugins/worldbuilding`（失败时降级角色+标签） |
//!
//! 插件 REST 路由由动态插件宿主注册，响应格式与 `services::api` 的主导
//! `{ "data": ... }` 合同**不完全一致**（`/platforms` 直接返回对象、`/records`
//! 包在 `data` 里），因此这里提供一个宽松解包器：有 `data` 就取 `data`，
//! 否则用整个 JSON 体 —— 与 React 版 `json?.data ?? json` 同口径。
//!
//! 本模块不依赖 `app.rs` / `pages/*`，由上层页面通过 [`plugin_panel`] 接线。

// 面板由上层页面按 key 接线；接线前这些导出在 crate 内暂时没有引用。
#![allow(dead_code)]

pub mod factions;
pub mod publish;
pub mod typography;

use serde::de::DeserializeOwned;
use serde_json::Value;

use leptos::prelude::*;

use crate::services::ApiError;

pub use factions::FactionsPanel;
pub use publish::PublishPanel;
pub use typography::TypographyPanel;

/// 按插件面板 key 生成 Leptos 视图。
///
/// - `publish`    → 发布中心（项目级）
/// - `typography` → 字体排版（用户级，忽略 `project_id`）
/// - `factions`   → 势力（项目级）
pub fn plugin_panel(key: &str, project_id: String) -> Option<AnyView> {
    match key {
        "publish" => Some(view! { <PublishPanel project_id=project_id/> }.into_any()),
        "typography" => Some(view! { <TypographyPanel/> }.into_any()),
        "factions" => Some(view! { <FactionsPanel project_id=project_id/> }.into_any()),
        _ => None,
    }
}

/// 插件 REST 客户端：可指定 HTTP 方法、项目头与 JSON 请求体。
pub(crate) async fn plugin_request<T: DeserializeOwned>(
    method: &str,
    path: &str,
    project_id: &str,
    body: Option<&Value>,
) -> Result<T, ApiError> {
    let mut builder = match method {
        "POST" => gloo_net::http::Request::post(path),
        "PUT" => gloo_net::http::Request::put(path),
        "DELETE" => gloo_net::http::Request::delete(path),
        _ => gloo_net::http::Request::get(path),
    }
    .header("Accept", "application/json");
    if !project_id.trim().is_empty() {
        builder = builder.header("X-Project-Id", project_id);
    }

    let request = match body {
        Some(value) => builder
            .header("Content-Type", "application/json")
            .json(value)
            .map_err(network_error)?,
        None => builder.build().map_err(network_error)?,
    };
    let response = request.send().await.map_err(network_error)?;
    let status = response.status();
    let text = response.text().await.map_err(network_error)?;

    let parsed: Value = serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.clone()));
    if !(200..300).contains(&status) {
        return Err(error_from_body(status, &parsed, &text));
    }

    // 与 React 版 `json?.data ?? json` 一致：插件路由两种返回风格都存在。
    let payload = match parsed {
        Value::Object(mut map) => map.remove("data").unwrap_or(Value::Object(map)),
        other => other,
    };
    serde_json::from_value::<T>(payload).map_err(|err| ApiError {
        status,
        code: "INVALID_RESPONSE".into(),
        message: format!("插件响应不是预期 JSON: {err}"),
    })
}

fn network_error(err: gloo_net::Error) -> ApiError {
    ApiError {
        status: 0,
        code: "NETWORK_ERROR".into(),
        message: err.to_string(),
    }
}

fn error_from_body(status: u16, body: &Value, raw: &str) -> ApiError {
    if let Some(error) = body.get("error") {
        if let Some(message) = error.as_str() {
            return ApiError {
                status,
                code: "HTTP_ERROR".into(),
                message: message.to_string(),
            };
        }
        if let Some(obj) = error.as_object() {
            return ApiError {
                status,
                code: obj
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("HTTP_ERROR")
                    .to_string(),
                message: obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(raw)
                    .to_string(),
            };
        }
    }
    ApiError {
        status,
        code: "HTTP_ERROR".into(),
        message: if raw.is_empty() {
            format!("HTTP {status}")
        } else {
            raw.to_string()
        },
    }
}

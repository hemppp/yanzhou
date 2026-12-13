//! 设置 → 插件：列出插件状态、启用/禁用、守护器动作与依赖检查。
//!
//! 数据源：`GET /api/plugin-manager`（由 Rust plugin-host 代理到 Bun sidecar；
//! sidecar 未启动时返回 503）。
//! 动作：`POST /api/plugin-manager/{id}/enable|disable|promote|re-quarantine`。
//!
//! 注意：该接口的响应体**没有** `{ data: ... }` 外壳（与 `/api/ai/*` 不同），
//! 因此这里直接走 gloo-net，而不是 `services::api_get`。

use gloo_net::http::{Request, RequestBuilder};
use leptos::prelude::*;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use wasm_bindgen_futures::spawn_local;

use crate::components::{ErrorBanner, Spinner};
use crate::services::ApiError;

// ============================================================
// 合同
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginListResponse {
    #[serde(default)]
    pub plugins: Vec<PluginItem>,
    #[serde(default)]
    pub deps: Option<DependencyAnalysis>,
    #[serde(default)]
    pub guardian_policy: Option<GuardianPolicy>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub required_by: Vec<String>,
    #[serde(default)]
    pub guardian: Option<GuardianInfo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianInfo {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub errors: i64,
    #[serde(default)]
    pub invocations: i64,
    #[serde(default)]
    pub last_error: Option<GuardianLastError>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianLastError {
    #[serde(default, rename = "where")]
    pub location: Option<String>,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianPolicy {
    #[serde(default)]
    pub promote_after_sessions: i64,
    #[serde(default)]
    pub error_threshold: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyAnalysis {
    #[serde(default)]
    pub missing: Vec<MissingDependency>,
    #[serde(default)]
    pub cycles: Vec<Vec<String>>,
    #[serde(default)]
    pub ok: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingDependency {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub missing: Vec<String>,
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

fn network_error(err: impl std::fmt::Display) -> ApiError {
    ApiError {
        status: 0,
        code: "NETWORK_ERROR".to_string(),
        message: err.to_string(),
    }
}

async fn send_raw<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, ApiError> {
    let response = request.send().await.map_err(network_error)?;
    let status = response.status();
    let text = response.text().await.map_err(network_error)?;
    if !(200..300).contains(&status) {
        if let Ok(envelope) = serde_json::from_str::<ErrorEnvelope>(&text) {
            return Err(ApiError {
                status,
                code: envelope.error.code,
                message: envelope.error.message,
            });
        }
        return Err(ApiError {
            status,
            code: "HTTP_ERROR".to_string(),
            message: if text.is_empty() {
                format!("HTTP {status}")
            } else {
                text
            },
        });
    }
    serde_json::from_str::<T>(&text).map_err(|err| ApiError {
        status,
        code: "INVALID_RESPONSE".to_string(),
        message: format!("响应不是合法 JSON: {err}; body={text}"),
    })
}

pub async fn fetch_plugin_list() -> Result<PluginListResponse, ApiError> {
    // 与 `services::api_get` 同一条缓存线：预取（`cache::prefetch_settings`）
    // 写进 `/plugin-manager`，这里先读缓存，切到「插件」分区就不再等。
    // 该接口不经 `api_get`（响应没有 `{data}` 外层），所以缓存读写在这里自己做。
    const PATH: &str = "/plugin-manager";
    if let Some(body) = crate::services::cache::get(PATH) {
        if let Ok(list) = serde_json::from_str::<PluginListResponse>(&body) {
            return Ok(list);
        }
        crate::services::cache::invalidate_all();
    }
    let request = Request::get("/api/plugin-manager").header("Accept", "application/json");
    let response = request.send().await.map_err(network_error)?;
    let status = response.status();
    let text = response.text().await.map_err(network_error)?;
    if !(200..300).contains(&status) {
        return send_raw_err(status, text);
    }
    crate::services::cache::put(PATH, &text);
    serde_json::from_str::<PluginListResponse>(&text).map_err(|err| ApiError {
        status,
        code: "INVALID_RESPONSE".to_string(),
        message: format!("响应不是合法 JSON: {err}; body={text}"),
    })
}

/// 非 2xx 的错误体解析（与 `send_raw` 同一口径）。
fn send_raw_err<T>(status: u16, text: String) -> Result<T, ApiError> {
    if let Ok(envelope) = serde_json::from_str::<ErrorEnvelope>(&text) {
        return Err(ApiError {
            status,
            code: envelope.error.code,
            message: envelope.error.message,
        });
    }
    Err(ApiError {
        status,
        code: "HTTP_ERROR".to_string(),
        message: if text.is_empty() {
            format!("HTTP {status}")
        } else {
            text
        },
    })
}

pub async fn plugin_action(id: &str, action: &str) -> Result<(), ApiError> {
    let encoded = js_sys::encode_uri_component(id)
        .as_string()
        .unwrap_or_else(|| id.to_string());
    let url = format!("/api/plugin-manager/{encoded}/{action}");
    let result = post_action(&url).await;
    // 写操作：无论成败都失效缓存，避免开关后列表仍是旧状态。
    crate::services::cache::invalidate_all();
    result
}

async fn post_action(url: &str) -> Result<(), ApiError> {
    let response = Request::post(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status();
    let text = response.text().await.map_err(network_error)?;
    if !(200..300).contains(&status) {
        if let Ok(envelope) = serde_json::from_str::<ErrorEnvelope>(&text) {
            return Err(ApiError {
                status,
                code: envelope.error.code,
                message: envelope.error.message,
            });
        }
        return Err(ApiError {
            status,
            code: "HTTP_ERROR".to_string(),
            message: if text.is_empty() {
                format!("HTTP {status}")
            } else {
                text
            },
        });
    }
    Ok(())
}

// ============================================================
// 展示辅助
// ============================================================

fn status_label(status: &str) -> &'static str {
    match status {
        "ok" => "运行中",
        "disabled" => "已禁用",
        "error" => "错误",
        _ => "跳过",
    }
}

fn status_color(status: &str) -> &'static str {
    match status {
        "ok" => "hsl(var(--state-done, 142 71% 45%))",
        "disabled" => "hsl(var(--state-idle, 215 20% 65%))",
        "error" => "hsl(var(--state-blocked, 0 84% 60%))",
        _ => "hsl(var(--state-running, 38 92% 50%))",
    }
}

fn guardian_label(state: &str) -> &'static str {
    match state {
        "quarantined" => "隔离中",
        "trusted" => "已放行",
        _ => "已熔断",
    }
}

fn guardian_color(state: &str) -> &'static str {
    match state {
        "quarantined" => "hsl(var(--state-running, 38 92% 50%))",
        "trusted" => "hsl(var(--state-done, 142 71% 45%))",
        _ => "hsl(var(--state-blocked, 0 84% 60%))",
    }
}

struct GuardianActionDef {
    endpoint: &'static str,
    label: &'static str,
    confirm: String,
    green: bool,
}

fn guardian_action_def(state: &str, name: &str) -> GuardianActionDef {
    match state {
        "quarantined" => GuardianActionDef {
            endpoint: "promote",
            label: "立即放行",
            confirm: format!(
                "「{name}」：放行该插件？放行后不再受隔离箱熔断约束（错误仍会计数展示）。"
            ),
            green: true,
        },
        "trusted" => GuardianActionDef {
            endpoint: "re-quarantine",
            label: "重新隔离",
            confirm: format!(
                "「{name}」：把该插件重新放回隔离箱？计数清零，重新进入观察期。"
            ),
            green: false,
        },
        _ => GuardianActionDef {
            endpoint: "re-quarantine",
            label: "重置并重新隔离",
            confirm: format!(
                "「{name}」：重置该插件回隔离箱？若它已被熔断禁用，将清零计数并重新挂载启用。"
            ),
            green: false,
        },
    }
}

fn guardian_button_style(green: bool) -> &'static str {
    if green {
        "background: rgba(34,197,94,0.12); color: hsl(var(--state-done, 142 71% 45%)); border: 0.5px solid rgba(34,197,94,0.35);"
    } else {
        "background: color-mix(in srgb, hsl(var(--state-running, 38 92% 50%)) 12%, transparent); color: hsl(var(--state-running, 38 92% 50%)); border: 0.5px solid rgba(245,158,11,0.35);"
    }
}

fn toggle_button_style(enabled: bool) -> &'static str {
    if enabled {
        "background: rgba(239,68,68,0.1); color: hsl(var(--state-blocked, 0 84% 60%)); border: 0.5px solid rgba(239,68,68,0.35);"
    } else {
        "background: rgba(34,197,94,0.12); color: hsl(var(--state-done, 142 71% 45%)); border: 0.5px solid rgba(34,197,94,0.35);"
    }
}

// ============================================================
// 面板
// ============================================================

#[component]
pub fn PluginsPanel() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let busy_id = RwSignal::new(None::<String>);
    let notice = RwSignal::new(None::<(bool, String)>);

    let data = LocalResource::new(move || {
        let _ = refresh.get();
        async move { fetch_plugin_list().await }
    });

    let run_action =
        move |id: String, action: &'static str, ok_text: String, confirm: Option<String>| {
            if let Some(message) = confirm {
                let confirmed = web_sys::window()
                    .and_then(|window| window.confirm_with_message(&message).ok())
                    .unwrap_or(false);
                if !confirmed {
                    return;
                }
            }
            busy_id.set(Some(id.clone()));
            notice.set(None);
            spawn_local(async move {
                match plugin_action(&id, action).await {
                    Ok(()) => {
                        notice.set(Some((true, ok_text)));
                        refresh.update(|value| *value += 1);
                    }
                    Err(err) => {
                        notice.set(Some((false, format!("操作失败: {}", err.message))));
                    }
                }
                busy_id.set(None);
            });
        };

    view! {
        <div class="space-y-4">
            {move || match data.get() {
                None => view! { <Spinner/> }.into_any(),
                Some(Err(err)) => {
                    view! {
                        <div class="space-y-3">
                            <ErrorBanner error=err/>
                            <p class="text-xs" style="color: hsl(var(--muted-foreground))">
                                "若返回 503，说明插件宿主（Bun sidecar）未配置或未启动。"
                            </p>
                            <button
                                type="button"
                                class="nm-btn-mist-soft rounded-md px-3 py-1.5 text-sm"
                                on:click=move |_| refresh.update(|value| *value += 1)
                            >
                                "重试"
                            </button>
                        </div>
                    }
                        .into_any()
                }
                Some(Ok(resp)) => {
                    let mut plugins = resp.plugins;
                    plugins.sort_by_key(|plugin| plugin.order);
                    let total = plugins.len();
                    let enabled_count = plugins.iter().filter(|plugin| plugin.enabled).count();
                    let deps_ok = resp.deps.as_ref().map(|deps| deps.ok).unwrap_or(true);
                    let has_issue =
                        !deps_ok || plugins.iter().any(|plugin| plugin.status == "error");
                    let missing = resp
                        .deps
                        .as_ref()
                        .map(|deps| deps.missing.clone())
                        .unwrap_or_default();
                    let cycles = resp
                        .deps
                        .as_ref()
                        .map(|deps| deps.cycles.clone())
                        .unwrap_or_default();
                    let guardian_policy = resp.guardian_policy;

                    view! {
                        <div class="flex flex-wrap items-center gap-3 text-sm">
                            <span style="color: hsl(var(--ink-light) / 0.7)">
                                {format!("共 {total} 个插件，启用 {enabled_count} 个")}
                            </span>
                            <span
                                class="flex items-center gap-1 rounded-full px-2 py-0.5 text-xs"
                                style=if has_issue {
                                    "background: color-mix(in srgb, hsl(var(--state-blocked, 0 84% 60%)) 12%, transparent); color: hsl(var(--state-blocked, 0 84% 60%))"
                                } else {
                                    "background: color-mix(in srgb, hsl(var(--state-done, 142 71% 45%)) 12%, transparent); color: hsl(var(--state-done, 142 71% 45%))"
                                }
                            >
                                {if has_issue { "依赖异常" } else { "依赖健康" }}
                            </span>
                            {guardian_policy
                                .map(|policy| {
                                    view! {
                                        <span
                                            class="text-xs"
                                            style="color: hsl(var(--ink-light) / 0.6)"
                                        >
                                            {format!(
                                                "隔离箱：连续 {} 个会话零错误自动放行 · {} 次错误熔断",
                                                policy.promote_after_sessions,
                                                policy.error_threshold,
                                            )}
                                        </span>
                                    }
                                })}
                            <button
                                type="button"
                                class="nm-btn-mist-soft flex items-center gap-1 rounded-md px-2.5 py-1 text-xs"
                                title="刷新"
                                on:click=move |_| refresh.update(|value| *value += 1)
                            >
                                "⟳ 刷新"
                            </button>
                        </div>

                        {move || {
                            notice
                                .get()
                                .map(|(ok, text)| {
                                    view! {
                                        <div
                                            class="rounded-md p-3 text-sm"
                                            style=if ok {
                                                "background: rgb(var(--glass-tint) / 0.4); color: hsl(var(--ink-light))"
                                            } else {
                                                "background: color-mix(in srgb, hsl(var(--state-blocked, 0 84% 60%)) 10%, transparent); color: hsl(var(--state-blocked, 0 84% 60%))"
                                            }
                                        >
                                            {text}
                                        </div>
                                    }
                                })
                        }}

                        {(!missing.is_empty() || !cycles.is_empty())
                            .then(|| {
                                view! {
                                    <div class="space-y-2">
                                        {missing
                                            .iter()
                                            .map(|item| {
                                                view! {
                                                    <div
                                                        class="flex items-start gap-2 rounded-md p-3 text-sm"
                                                        style="background: color-mix(in srgb, hsl(var(--state-blocked, 0 84% 60%)) 10%, transparent); color: hsl(var(--state-blocked, 0 84% 60%))"
                                                    >
                                                        <span>"⚠"</span>
                                                        <span>
                                                            {format!(
                                                                "插件 {} 声明依赖 {}，但该插件不存在 → 已跳过",
                                                                item.id,
                                                                item.missing.join(", "),
                                                            )}
                                                        </span>
                                                    </div>
                                                }
                                            })
                                            .collect_view()}
                                        {cycles
                                            .iter()
                                            .map(|cycle| {
                                                view! {
                                                    <div
                                                        class="flex items-start gap-2 rounded-md p-3 text-sm"
                                                        style="background: color-mix(in srgb, hsl(var(--state-running, 38 92% 50%)) 12%, transparent); color: hsl(var(--state-running, 38 92% 50%))"
                                                    >
                                                        <span>"⚠"</span>
                                                        <span>
                                                            {format!("循环依赖: {}", cycle.join(" → "))}
                                                        </span>
                                                    </div>
                                                }
                                            })
                                            .collect_view()}
                                    </div>
                                }
                            })}

                        {plugins
                            .is_empty()
                            .then(|| {
                                view! {
                                    <div
                                        class="rounded-lg border border-dashed border-border px-4 py-8 text-center text-sm"
                                        style="color: hsl(var(--muted-foreground))"
                                    >
                                        "插件宿主已连接，但当前没有已挂载的插件。"
                                    </div>
                                }
                            })}

                        <div class="space-y-2">
                            {plugins
                                .into_iter()
                                .map(|plugin| {
                                    let name = plugin.name.clone();
                                    let name_for_guardian = plugin.name.clone();
                                    let id = plugin.id.clone();
                                    let id_for_guardian = plugin.id.clone();
                                    let id_for_toggle_action = plugin.id.clone();
                                    let id_for_toggle_disabled = plugin.id.clone();
                                    let id_for_toggle_label = plugin.id.clone();
                                    let error = plugin.error.clone();
                                    let guardian = plugin.guardian.clone();
                                    let permissions_count = plugin.permissions.len();
                                    let depends_on = plugin.depends_on.join(", ");
                                    let required_by = plugin.required_by.join(", ");
                                    let enabled = plugin.enabled;
                                    let status = plugin.status.clone();
                                    let opacity = if enabled { "1" } else { "0.62" };

                                    let toggle_action = if enabled { "disable" } else { "enable" };
                                    let toggle_ok = format!(
                                        "「{}」已{}",
                                        name,
                                        if enabled { "禁用" } else { "启用" },
                                    );
                                    let toggle_confirm = if enabled
                                        && !plugin.required_by.is_empty()
                                    {
                                        Some(format!(
                                            "禁用「{}」后，依赖它的插件也将受影响：{}。确定禁用？",
                                            name,
                                            plugin.required_by.join(", "),
                                        ))
                                    } else {
                                        None
                                    };
                                    let toggle_label = if enabled { "禁用" } else { "启用" };
                                    let toggle_style = toggle_button_style(enabled);
                                    let toggle_title = if enabled {
                                        "禁用此插件（逆序清理其注册资源）"
                                    } else {
                                        "启用此插件（重新 apply）"
                                    };

                                    let (guardian_endpoint, guardian_action_label, guardian_confirm, guardian_green) =
                                        match guardian.as_ref() {
                                            Some(info) => {
                                                let action =
                                                    guardian_action_def(&info.state, &name_for_guardian);
                                                (
                                                    Some(action.endpoint),
                                                    action.label.to_string(),
                                                    Some(action.confirm),
                                                    action.green,
                                                )
                                            }
                                            None => (None, String::new(), None, false),
                                        };

                                    let guardian_button = guardian_endpoint.map(|endpoint| {
                                        let action_id = id_for_guardian.clone();
                                        let disabled_id = id_for_guardian.clone();
                                        let label_id = id_for_guardian.clone();
                                        let label = guardian_action_label.clone();
                                        let ok_text = format!("「{name_for_guardian}」已处理");
                                        let confirm = guardian_confirm.clone();
                                        let title = guardian_confirm.clone().unwrap_or_default();
                                        view! {
                                            <button
                                                type="button"
                                                class="flex shrink-0 items-center gap-1.5 rounded-md px-3 py-1.5 text-sm font-medium disabled:opacity-50"
                                                style=guardian_button_style(guardian_green)
                                                title=title
                                                on:click=move |_| {
                                                    run_action(
                                                        action_id.clone(),
                                                        endpoint,
                                                        ok_text.clone(),
                                                        confirm.clone(),
                                                    )
                                                }
                                                disabled=move || {
                                                    busy_id.get().as_deref() == Some(disabled_id.as_str())
                                                }
                                            >
                                                {move || {
                                                    if busy_id.get().as_deref() == Some(label_id.as_str()) {
                                                        "处理中...".to_string()
                                                    } else {
                                                        label.clone()
                                                    }
                                                }}
                                            </button>
                                        }
                                    });

                                    view! {
                                        <div
                                            class="rounded-lg border p-3"
                                            style=format!(
                                                "border-color: hsl(var(--border) / 0.5); opacity: {opacity}",
                                            )
                                        >
                                            <div class="flex items-center justify-between gap-3">
                                                <div class="min-w-0">
                                                    <div class="flex flex-wrap items-center gap-2">
                                                        <span class="text-sm font-medium">{name.clone()}</span>
                                                        <span
                                                            class="font-mono text-xs"
                                                            style="color: hsl(var(--ink-light) / 0.5)"
                                                        >
                                                            {id.clone()}
                                                        </span>
                                                        <span
                                                            class="rounded-full px-2 py-0.5 text-xs"
                                                            style=format!(
                                                                "background: color-mix(in srgb, {} 12%, transparent); color: {}",
                                                                status_color(&status),
                                                                status_color(&status),
                                                            )
                                                        >
                                                            {status_label(&status)}
                                                        </span>
                                                        {guardian
                                                            .as_ref()
                                                            .map(|info| {
                                                                view! {
                                                                    <span
                                                                        class="rounded-full px-2 py-0.5 text-xs"
                                                                        style=format!(
                                                                            "background: color-mix(in srgb, {} 12%, transparent); color: {}",
                                                                            guardian_color(&info.state),
                                                                            guardian_color(&info.state),
                                                                        )
                                                                    >
                                                                        {guardian_label(&info.state)}
                                                                    </span>
                                                                }
                                                            })}
                                                    </div>
                                                    {error
                                                        .map(|message| {
                                                            view! {
                                                                <div
                                                                    class="mt-1 text-xs"
                                                                    style="color: hsl(var(--state-blocked, 0 84% 60%))"
                                                                >
                                                                    {message}
                                                                </div>
                                                            }
                                                        })}
                                                    {guardian
                                                        .as_ref()
                                                        .map(|info| {
                                                            view! {
                                                                <div
                                                                    class="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs"
                                                                    style="color: hsl(var(--ink-light) / 0.6)"
                                                                >
                                                                    <span>{format!("会话 {}", info.sessions)}</span>
                                                                    <span>{format!("错误 {}", info.errors)}</span>
                                                                    <span>{format!("调用 {}", info.invocations)}</span>
                                                                </div>
                                                            }
                                                        })}
                                                    {guardian
                                                        .as_ref()
                                                        .and_then(|info| info.last_error.as_ref())
                                                        .map(|last| {
                                                            let location =
                                                                last.location.clone().unwrap_or_default();
                                                            view! {
                                                                <div
                                                                    class="mt-1 text-xs"
                                                                    style="color: hsl(var(--state-blocked, 0 84% 60%))"
                                                                >
                                                                    {format!(
                                                                        "最近错误 @ {}: {}",
                                                                        location,
                                                                        last.message,
                                                                    )}
                                                                </div>
                                                            }
                                                        })}
                                                    <div
                                                        class="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs"
                                                        style="color: hsl(var(--ink-light) / 0.6)"
                                                    >
                                                        {(permissions_count > 0)
                                                            .then(|| {
                                                                view! {
                                                                    <span>{format!("🛡 {} 项权限", permissions_count)}</span>
                                                                }
                                                            })}
                                                        {(!depends_on.is_empty())
                                                            .then(|| {
                                                                view! { <span>{format!("依赖: {depends_on}")}</span> }
                                                            })}
                                                        {(!required_by.is_empty())
                                                            .then(|| {
                                                                view! { <span>{format!("被依赖: {required_by}")}</span> }
                                                            })}
                                                    </div>
                                                </div>
                                                <div class="flex shrink-0 items-center gap-2">
                                                    {guardian_button}
                                                    <button
                                                        type="button"
                                                        class="flex shrink-0 items-center gap-1.5 rounded-md px-3 py-1.5 text-sm font-medium disabled:opacity-50"
                                                        style=toggle_style
                                                        title=toggle_title
                                                        on:click=move |_| {
                                                            run_action(
                                                                id_for_toggle_action.clone(),
                                                                toggle_action,
                                                                toggle_ok.clone(),
                                                                toggle_confirm.clone(),
                                                            )
                                                        }
                                                        disabled=move || {
                                                            busy_id.get().as_deref()
                                                                == Some(id_for_toggle_disabled.as_str())
                                                        }
                                                    >
                                                        {move || {
                                                            if busy_id.get().as_deref()
                                                                == Some(id_for_toggle_label.as_str())
                                                            {
                                                                "处理中...".to_string()
                                                            } else {
                                                                toggle_label.to_string()
                                                            }
                                                        }}
                                                    </button>
                                                </div>
                                            </div>
                                        </div>
                                    }
                                })
                                .collect_view()}
                        </div>
                    }
                        .into_any()
                }
            }}
        </div>
    }
}

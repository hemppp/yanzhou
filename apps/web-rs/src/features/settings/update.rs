//! 设置 → 更新。
//!
//! 桌面端（Electron 或 Tauri 壳）通过 preload / 初始化脚本注入
//! `window.desktopAPI.updater*`；浏览器模式下没有该接口，显示「仅桌面端可用」。
//!
//! 接口契约见 `apps/web/src/types/desktop-api.d.ts`，Tauri 侧实现见
//! `apps/desktop-tauri/src/desktop_api.rs`（9 个方法，键名逐字一致）。

use leptos::prelude::*;
use js_sys::{Function, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};

fn api() -> Option<JsValue> {
    let window = web_sys::window()?;
    let value = Reflect::get(&window, &JsValue::from_str("desktopAPI")).ok()?;
    if value.is_undefined() || value.is_null() {
        None
    } else {
        Some(value)
    }
}

/// 调 `desktopAPI.<method>(args…)`，返回 Promise 解析后的值。
fn call(api: &JsValue, method: &str, args: &[JsValue]) -> Option<js_sys::Promise> {
    let function = Reflect::get(api, &JsValue::from_str(method)).ok()?;
    let function = function.dyn_ref::<Function>()?;
    let array = js_sys::Array::new();
    for arg in args {
        array.push(arg);
    }
    // Function::apply 收 Array（可变参数用 call 时 Array 需要展开）。
    function.apply(&api.clone(), &array).ok().map(|value| value.unchecked_into())
}

fn field(value: &JsValue, key: &str) -> String {
    Reflect::get(value, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

fn field_bool(value: &JsValue, key: &str) -> bool {
    Reflect::get(value, &JsValue::from_str(key))
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq)]
struct UpdaterState {
    app_version: String,
    base_url: String,
    phase: String,
    percent: f64,
    message: String,
}

#[component]
pub fn UpdatePanel() -> impl IntoView {
    let available = api().is_some();
    let state = RwSignal::new(None::<UpdaterState>);
    let status = RwSignal::new(None::<(bool, String)>);
    let busy = RwSignal::new(false);
    let (base_url, set_base_url) = signal(String::new());

    // 首次加载：读状态。
    if let Some(api) = api() {
        let api_for_load = api.clone();
        spawn_local(async move {
            if let Some(promise) = call(&api_for_load, "updaterGetState", &[]) {
                if let Ok(value) = JsFuture::from(promise).await {
                    let progress = Reflect::get(&value, &JsValue::from_str("progress"))
                        .unwrap_or(JsValue::UNDEFINED);
                    let parsed = UpdaterState {
                        app_version: field(&value, "appVersion"),
                        base_url: field(&value, "baseUrl"),
                        phase: field(&progress, "phase"),
                        percent: Reflect::get(&progress, &JsValue::from_str("percent"))
                            .ok()
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0),
                        message: field(&progress, "message"),
                    };
                    set_base_url.set(parsed.base_url.clone());
                    state.set(Some(parsed));
                }
            }
        });
    }

    let check = move |_| {
        let Some(api) = api() else { return };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        status.set(None);
        let api = api.clone();
        spawn_local(async move {
            // 先保存更新源（若用户改过）。
            let url = base_url.get_untracked();
            if !url.is_empty() {
                if let Some(promise) = call(&api, "updaterSetBaseUrl", &[JsValue::from_str(&url)]) {
                    let _ = JsFuture::from(promise).await;
                }
            }
            let result = match call(&api, "updaterCheck", &[]) {
                Some(promise) => JsFuture::from(promise).await.ok(),
                None => None,
            };
            match result {
                Some(value) => {
                    if field_bool(&value, "ok") {
                        let outdated = field_bool(&value, "appOutdated");
                        let message = if outdated {
                            "发现新版本".to_string()
                        } else {
                            "已是最新版本".to_string()
                        };
                        status.set(Some((true, message)));
                    } else {
                        let error = field(&value, "error");
                        status.set(Some((
                            false,
                            if error.is_empty() { "检查失败".into() } else { error },
                        )));
                    }
                }
                None => status.set(Some((false, "更新接口不可用".into()))),
            }
            busy.set(false);
        });
    };

    let apply = move |_| {
        let Some(api) = api() else { return };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        status.set(None);
        let api = api.clone();
        spawn_local(async move {
            let result = match call(&api, "updaterApplyApp", &[]) {
                Some(promise) => JsFuture::from(promise).await.ok(),
                None => None,
            };
            match result {
                Some(value) if field_bool(&value, "ok") => {
                    let version = field(&value, "version");
                    status.set(Some((true, format!("已更新到 {version}，重启后生效"))));
                }
                Some(value) => {
                    let error = field(&value, "error");
                    status.set(Some((
                        false,
                        if error.is_empty() { "更新失败".into() } else { error },
                    )));
                }
                None => status.set(Some((false, "更新接口不可用".into()))),
            }
            busy.set(false);
        });
    };

    let relaunch = move |_| {
        if let Some(api) = api() {
            let _ = call(&api, "updaterRelaunch", &[]);
        }
    };

    view! {
        <section class="nm-card p-6">
            <h2 class="nm-section-title flex items-center gap-2">"⭱ 远程更新"</h2>
            <p class="mb-5 text-sm" style="color: hsl(var(--ink-light) / 0.65)">
                "配置更新源后在线更新应用本体与插件（仅桌面端）"
            </p>

            <Show
                when=move || available
                fallback=|| view! {
                    <div
                        class="rounded-md p-3 text-sm"
                        style="background: rgb(var(--glass-tint) / 0.4); color: hsl(var(--ink-light))"
                    >
                        "远程更新仅桌面端可用（当前为浏览器模式）。桌面端在「设置 → 更新」中配置更新源后即可在线更新应用与插件。"
                    </div>
                }
            >
                <div class="space-y-3">
                    <div class="flex flex-wrap items-center gap-2 text-sm">
                        <span class="text-muted-foreground">"当前版本"</span>
                        <span>{move || state.get().map(|s| s.app_version).unwrap_or_else(|| "—".into())}</span>
                    </div>

                    <label class="block">
                        <span class="mb-1 block text-xs text-muted-foreground">"更新源（manifest.json 所在目录）"</span>
                        <input
                            class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                            placeholder="https://example.com/releases/"
                            prop:value=move || base_url.get()
                            on:input=move |ev| set_base_url.set(event_target_value(&ev))
                        />
                    </label>

                    <div class="flex flex-wrap gap-2">
                        <button
                            class="rounded-md bg-primary px-3 py-1.5 text-sm text-primary-foreground disabled:opacity-50"
                            disabled=move || busy.get()
                            on:click=check
                        >
                            {move || if busy.get() { "检查中…" } else { "检查更新" }}
                        </button>
                        <button
                            class="rounded-md border border-border px-3 py-1.5 text-sm disabled:opacity-50"
                            disabled=move || busy.get()
                            on:click=apply
                        >
                            "下载并安装"
                        </button>
                        <button
                            class="rounded-md border border-border px-3 py-1.5 text-sm"
                            on:click=relaunch
                        >
                            "重启应用"
                        </button>
                    </div>

                    <Show when=move || state.get().map(|s| s.phase != "idle").unwrap_or(false)>
                        <div class="text-xs text-muted-foreground">
                            {move || state.get().map(|s| {
                                format!("{} · {:.0}% · {}", s.phase, s.percent, s.message)
                            }).unwrap_or_default()}
                        </div>
                    </Show>

                    <Show when=move || status.get().is_some()>
                        <div
                            class=move || {
                                let ok = status.get().map(|(ok, _)| ok).unwrap_or(false);
                                if ok {
                                    "rounded-md border border-emerald-500/40 bg-emerald-50 px-3 py-2 text-sm text-emerald-900"
                                } else {
                                    "rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm text-destructive"
                                }
                            }
                        >
                            {move || status.get().map(|(_, m)| m).unwrap_or_default()}
                        </div>
                    </Show>
                </div>
            </Show>
        </section>
    }
}

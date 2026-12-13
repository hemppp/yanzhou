//! 动态第三方插件兼容层（**不是**内置迁移）。
//!
//! # 为什么需要它
//!
//! 运行时第三方插件是 React/TS/任意前端代码，无法编译进 WASM。React 版通过
//! `apps/web/src/plugin/host.ts` 直接 `apply(ctx)` 注册扩展点；Rust 版保留一个
//! **隔离的 iframe 宿主**，用 postMessage 实现等价能力：
//!
//! - `hello`：双向握手（宿主在挂载时发 hello，插件可回 hello，宿主再回 hello-ack）；
//! - `register-panel`：插件把远端面板描述注册到 Rust [`PluginRegistry`]；
//! - `open-panel`：插件请求宿主打开面板；宿主也可反向通知插件切换面板；
//! - `api-fetch`：插件请求宿主代发带鉴权的同源请求，宿主回 `api-fetch-result`。
//!
//! # 边界
//!
//! Rust 侧**只负责**：创建 iframe、监听/转发消息、把远端面板描述写进注册表。
//! React 组件、插件业务 UI、TS 侧协议实现都不在本模块。插件页面由第三方自行
//! 提供（通常是打包好的 `index.html`），通过 [`IframePluginHost::mount`] 的
//! `entry_url` 指定。
//!
//! # 安全提示
//!
//! 当前 `postMessage` 的 targetOrigin 用 `"*"`（骨架阶段），并校验 `event.source`
//! 必须是本宿主创建的 iframe window。正式接线时应改为插件清单声明的 origin，
//! 并在 iframe `sandbox` 中去掉 `allow-same-origin`（或使用独立域）。

use std::collections::HashMap;

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use super::registry::{PluginRegistry, Unregister};
use super::types::{PanelBody, PanelDef, PanelKind, PanelScope, PluginMode};

/// 兼容层协议版本。插件与宿主不一致时宿主只警告，不阻断（方便渐进升级）。
pub const PROTOCOL_VERSION: u32 = 1;

// ----------------------------------------------------------------------------
// 协议（插件 → 宿主）
// ----------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum IncomingMessage {
    /// 插件握手（可选；宿主挂载时也会主动发 hello）。
    Hello {
        #[serde(default)]
        protocol: Option<u32>,
        #[serde(default)]
        plugin_id: Option<String>,
    },
    /// 注册远端面板。
    RegisterPanel { panel: RemotePanel },
    /// 请求宿主打开指定面板。
    OpenPanel { key: String },
    /// 请求宿主代发带鉴权的同源 API 请求。
    ApiFetch {
        /// 请求 id，原样回传，便于插件匹配。
        id: JsonValue,
        path: String,
        #[serde(default)]
        init: Option<FetchInit>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemotePanel {
    key: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    section: Option<String>,
    #[serde(default)]
    order: Option<i32>,
    /// ["manual"] / ["auto"] / ["shared"]；缺省按 shared（两种模式都适用）。
    #[serde(default)]
    modes: Option<Vec<String>>,
}

impl RemotePanel {
    fn into_panel(self, plugin_id: &str, entry_url: &str) -> PanelDef {
        let modes = self
            .modes
            .unwrap_or_default()
            .into_iter()
            .filter_map(|mode| PluginMode::from_wire(&mode))
            .collect();

        PanelDef {
            key: self.key.clone(),
            label: self.label.unwrap_or_else(|| self.key.clone()),
            icon: self.icon,
            kind: PanelKind::Remote,
            order: self.order.unwrap_or(0),
            width: self.width,
            height: self.height,
            section: self.section,
            group: None,
            scope: PanelScope::Workspace,
            modes,
            plugin_id: Some(plugin_id.to_string()),
            // 远端面板内容仍由插件 iframe 渲染；`#panel=<key>` 供插件页面自行路由。
            body: PanelBody::remote(format!("{entry_url}#panel={}", self.key)),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FetchInit {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
    #[serde(default)]
    body: Option<String>,
}

// ----------------------------------------------------------------------------
// 宿主
// ----------------------------------------------------------------------------

struct HostState {
    registry: PluginRegistry,
    plugin_id: String,
    entry_url: String,
    iframe: web_sys::Element,
    content_window: JsValue,
    listener: Option<Closure<dyn FnMut(web_sys::Event)>>,
    /// 远端面板 key → 撤销句柄。重注册时先撤销旧面板。
    remote_unregisters: HashMap<String, Unregister>,
}

impl Drop for HostState {
    fn drop(&mut self) {
        // 正常路径由 `IframePluginHost::dispose` 显式清理；这里兜底，
        // 避免 owner 被释放时遗留 message 监听器 / iframe。
        self.cleanup();
    }
}

impl HostState {
    fn cleanup(&mut self) {
        if let Some(listener) = self.listener.take() {
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    "message",
                    listener.as_ref().unchecked_ref(),
                );
            }
        }
        for (_, unregister) in self.remote_unregisters.drain() {
            unregister.dispose();
        }
        self.iframe.remove();
    }
}

/// 单个第三方插件的 iframe 宿主。
///
/// 创建后宿主会：
/// 1. 在 `container` 里插入 `<iframe src=entry_url>`；
/// 2. 监听 `message` 事件，只接受该 iframe window 发来的消息；
/// 3. 把 `register-panel` 写入 [`PluginRegistry`]（`PanelKind::Remote`）；
/// 4. 把 `open-panel` 落到注册表的打开状态；
/// 5. 代发 `api-fetch`（同源 fetch，附带插件消息里给的 headers）。
#[derive(Clone, Copy)]
pub struct IframePluginHost {
    state: StoredValue<HostState, LocalStorage>,
}

impl IframePluginHost {
    /// 挂载兼容层 iframe。
    ///
    /// 必须在 Leptos owner 内调用（`StoredValue::new_local`）。
    pub fn mount(
        registry: PluginRegistry,
        plugin_id: impl Into<String>,
        entry_url: impl Into<String>,
        container: &web_sys::Element,
    ) -> Result<Self, JsValue> {
        let plugin_id = plugin_id.into();
        let entry_url = entry_url.into();

        let window = web_sys::window().ok_or_else(|| JsValue::from_str("缺少 window"))?;
        let document = window
            .document()
            .ok_or_else(|| JsValue::from_str("缺少 document"))?;

        let iframe = document.create_element("iframe")?;
        iframe.set_attribute("src", &entry_url)?;
        iframe.set_attribute("title", &format!("插件 {plugin_id}"))?;
        iframe.set_attribute("data-plugin-id", &plugin_id)?;
        iframe.set_attribute("class", "nm-plugin-frame")?;
        iframe.set_attribute("style", "width:100%;height:100%;border:0")?;
        iframe.set_attribute("sandbox", "allow-scripts allow-same-origin allow-forms")?;

        // web-sys 的 `Node` feature 未在 Cargo.toml 开启；用 Reflect 调 appendChild，
        // 避免在本模块要求协调者改依赖（并行开发约定）。
        let append_child = js_sys::Reflect::get(
            container.as_ref(),
            &JsValue::from_str("appendChild"),
        )?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| JsValue::from_str("容器不是可 append 的 DOM 元素"))?;
        append_child.call1(container.as_ref(), iframe.as_ref())?;

        let content_window =
            js_sys::Reflect::get(iframe.as_ref(), &JsValue::from_str("contentWindow"))?;

        let state = StoredValue::new_local(HostState {
            registry,
            plugin_id: plugin_id.clone(),
            entry_url,
            iframe,
            content_window,
            listener: None,
            remote_unregisters: HashMap::new(),
        });

        let listener = Closure::wrap(Box::new(move |event: web_sys::Event| {
            handle_message(state, event);
        }) as Box<dyn FnMut(web_sys::Event)>);

        window.add_event_listener_with_callback("message", listener.as_ref().unchecked_ref())?;
        state.update_value(|state| state.listener = Some(listener));

        let host = Self { state };

        // 主动 hello；插件若在监听前错过，可自行发 hello，宿主会回 hello-ack。
        host.send(&json!({
            "type": "hello",
            "protocol": PROTOCOL_VERSION,
            "pluginId": plugin_id,
        }));

        Ok(host)
    }

    pub fn plugin_id(&self) -> String {
        self.state
            .with_value(|state| state.plugin_id.clone())
    }

    /// 向插件 iframe 发送一条 JSON 消息。
    pub fn send(&self, message: &JsonValue) {
        let target = self
            .state
            .with_value(|state| state.content_window.clone());
        post_json(&target, message);
    }

    /// 请求插件切换 / 打开面板（同时更新 Rust 侧打开状态）。
    pub fn open_panel(&self, key: impl Into<String>) {
        let key = key.into();
        self.state
            .with_value(|state| state.registry)
            .open_panel(key.clone());
        self.send(&json!({ "type": "open-panel", "key": key }));
    }

    /// 卸载：移除 message 监听器、撤销远端面板注册、从 DOM 移除 iframe。
    pub fn dispose(&self) {
        self.state.update_value(|state| state.cleanup());
    }
}

// ----------------------------------------------------------------------------
// 消息处理
// ----------------------------------------------------------------------------

fn handle_message(state: StoredValue<HostState, LocalStorage>, event: web_sys::Event) {
    let source = js_sys::Reflect::get(event.as_ref(), &JsValue::from_str("source"))
        .unwrap_or(JsValue::UNDEFINED);
    let content_window = state.with_value(|state| state.content_window.clone());

    // 只接受本宿主 iframe 发来的消息，忽略页面里其它窗口的 postMessage。
    if !js_sys::Object::is(&source, &content_window) {
        return;
    }

    let data = match js_sys::Reflect::get(event.as_ref(), &JsValue::from_str("data")) {
        Ok(value) => value,
        Err(_) => return,
    };
    let text = match data.as_string() {
        Some(text) => text,
        None => return, // 兼容层只处理 JSON 字符串消息
    };

    let message = match serde_json::from_str::<IncomingMessage>(&text) {
        Ok(message) => message,
        Err(error) => {
            leptos::logging::warn!("[plugin-compat] 无法解析插件消息: {error}; data={text}");
            return;
        }
    };

    match message {
        IncomingMessage::Hello {
            protocol,
            plugin_id,
        } => {
            if let Some(protocol) = protocol {
                if protocol != PROTOCOL_VERSION {
                    leptos::logging::warn!(
                        "[plugin-compat] 协议版本不一致：插件 {protocol}，宿主 {PROTOCOL_VERSION}"
                    );
                }
            }
            let host_plugin_id = state.with_value(|state| state.plugin_id.clone());
            if let Some(plugin_id) = plugin_id {
                if plugin_id != host_plugin_id {
                    leptos::logging::warn!(
                        "[plugin-compat] hello 的 pluginId `{plugin_id}` 与宿主 `{host_plugin_id}` 不一致"
                    );
                }
            }
            send_to_iframe(
                state,
                &json!({
                    "type": "hello-ack",
                    "protocol": PROTOCOL_VERSION,
                    "pluginId": host_plugin_id,
                }),
            );
        }

        IncomingMessage::RegisterPanel { panel } => {
            let (registry, plugin_id, entry_url) = state.with_value(|state| {
                (
                    state.registry,
                    state.plugin_id.clone(),
                    state.entry_url.clone(),
                )
            });
            let panel = panel.into_panel(&plugin_id, &entry_url);
            let key = panel.key.clone();
            let unregister = registry.register_panel(panel);

            state.update_value(|state| {
                if let Some(previous) = state.remote_unregisters.insert(key, unregister) {
                    previous.dispose();
                }
            });
        }

        IncomingMessage::OpenPanel { key } => {
            state
                .with_value(|state| state.registry)
                .open_panel(key.clone());
            send_to_iframe(state, &json!({ "type": "open-panel-ack", "key": key }));
        }

        IncomingMessage::ApiFetch { id, path, init } => {
            let target = content_window.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let result = forward_fetch(&path, init).await;
                let payload = match result {
                    Ok((status, body)) => json!({
                        "type": "api-fetch-result",
                        "id": id,
                        "ok": true,
                        "status": status,
                        "body": body,
                    }),
                    Err(error) => json!({
                        "type": "api-fetch-result",
                        "id": id,
                        "ok": false,
                        "error": error,
                    }),
                };
                post_json(&target, &payload);
            });
        }
    }
}

fn send_to_iframe(state: StoredValue<HostState, LocalStorage>, message: &JsonValue) {
    let target = state.with_value(|state| state.content_window.clone());
    post_json(&target, message);
}

fn post_json(target: &JsValue, message: &JsonValue) {
    let Ok(window) = target.clone().dyn_into::<web_sys::Window>() else {
        return;
    };
    let text = message.to_string();
    if let Err(error) = window.post_message(&JsValue::from_str(&text), "*") {
        leptos::logging::warn!("[plugin-compat] postMessage 失败: {error:?}");
    }
}

// ----------------------------------------------------------------------------
// api-fetch 转发
// ----------------------------------------------------------------------------

/// 同源 fetch 转发。
///
/// TODO(auth)：React 版 `ctx.api` 会自动附加 JWT `Authorization` 与
/// `X-Project-Id`。Rust 当前还没有全局 token store；等 shell 暴露后在这里补上。
/// 插件消息里的 headers 原样透传，因此插件仍可自行带 token（不推荐）。
async fn forward_fetch(path: &str, init: Option<FetchInit>) -> Result<(u16, String), String> {
    let init = init.unwrap_or_default();
    let method = init
        .method
        .as_deref()
        .unwrap_or("GET")
        .parse::<gloo_net::http::Method>()
        .unwrap_or(gloo_net::http::Method::GET);

    let mut builder = gloo_net::http::RequestBuilder::new(path).method(method);
    if let Some(headers) = init.headers {
        for (name, value) in headers {
            builder = builder.header(&name, &value);
        }
    }

    let request = match init.body {
        Some(body) => builder.body(body).map_err(|error| error.to_string())?,
        None => builder.build().map_err(|error| error.to_string())?,
    };

    let response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    let body = response.text().await.map_err(|error| error.to_string())?;
    Ok((status, body))
}


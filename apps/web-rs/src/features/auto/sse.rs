//! 带 `X-Project-Id` 的 SSE POST（Auto 工作台写操作用）。
//!
//! 为什么不直接复用 `services::post_sse`：那个函数只设
//! `Content-Type` / `Accept`，而插件路由 `/api/plugins/autowrite/*`
//! 强制读取 `X-Project-Id` 头 —— 缺了它连流都建不起来（宿主直接 400）。
//! `services/stream.rs` 不在本批次可改范围内，所以这里放一份同构实现，
//! 额外附带项目头；帧切分仍复用 `features::ai::sse`（`post_sse` 同款）。
//!
//! 协议与 `services::post_sse` 一致：`POST <path>`，按 `\n\n` 切帧，
//! 返回中止句柄，`Drop` 时自动 abort。

use std::cell::RefCell;
use std::collections::HashMap;

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    AbortController, Headers, ReadableStreamDefaultReader, Request, RequestInit, Response,
};

use crate::services::ApiError;

thread_local! {
    static ABORTS: RefCell<HashMap<u64, AbortController>> = RefCell::new(HashMap::new());
    static NEXT_TOKEN: RefCell<u64> = const { RefCell::new(1) };
}

/// 流式请求句柄：`abort()` 中止；`Drop` 时自动中止。
pub struct PluginSseHandle {
    token: u64,
}

impl PluginSseHandle {
    pub fn abort(&self) {
        if let Some(controller) = ABORTS.with(|map| map.borrow_mut().remove(&self.token)) {
            controller.abort();
        }
    }
}

impl Drop for PluginSseHandle {
    fn drop(&mut self) {
        self.abort();
    }
}

/// 发起带项目头的 SSE POST。`path` 是 `/plugins/...` 相对路径（内部补 `/api`）。
pub fn post_json<F, E>(
    path: &str,
    project_id: &str,
    body: JsValue,
    on_frame: F,
    on_end: E,
) -> PluginSseHandle
where
    F: Fn(String) + 'static,
    E: FnOnce(Option<ApiError>) + 'static,
{
    let token = NEXT_TOKEN.with(|n| {
        let mut n = n.borrow_mut();
        let value = *n;
        *n += 1;
        value
    });

    let controller = AbortController::new().expect("AbortController");
    ABORTS.with(|map| map.borrow_mut().insert(token, controller.clone()));
    let signal = controller.signal();

    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(&body);
    init.set_signal(Some(&signal));

    let headers = Headers::new().expect("Headers");
    let _ = headers.set("Content-Type", "application/json");
    let _ = headers.set("Accept", "text/event-stream");
    if !project_id.is_empty() {
        // 插件路由的项目隔离就靠这个头；缺了会被宿主判 400。
        let _ = headers.set("X-Project-Id", project_id);
    }
    init.set_headers(&headers);

    let url = format!("/api{path}");
    let request = Request::new_with_str_and_init(&url, &init).expect("Request");

    let on_frame = std::rc::Rc::new(on_frame);
    let on_end = std::rc::Rc::new(RefCell::new(Some(on_end)));

    spawn_local(async move {
        let window = web_sys::window().expect("window");
        let response: Response = match JsFuture::from(window.fetch_with_request(&request)).await {
            Ok(value) => value.unchecked_into(),
            Err(error) => {
                finish(
                    &on_end,
                    Some(ApiError {
                        status: 0,
                        code: "NETWORK_ERROR".into(),
                        message: format!("网络错误：{}", js_message(&error)),
                    }),
                );
                return;
            }
        };

        if !response.ok() {
            let status = response.status();
            let text = match response.text() {
                Ok(promise) => JsFuture::from(promise)
                    .await
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_default(),
                Err(_) => String::new(),
            };
            finish(&on_end, Some(api_error(status, &text)));
            return;
        }

        let Some(stream) = response.body() else {
            finish(
                &on_end,
                Some(ApiError {
                    status: 0,
                    code: "NO_BODY".into(),
                    message: "响应没有可读流".to_string(),
                }),
            );
            return;
        };
        let reader: ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
        let decoder = web_sys::TextDecoder::new().expect("TextDecoder");

        let mut buffer = String::new();
        loop {
            let chunk = match JsFuture::from(reader.read()).await {
                Ok(value) => value,
                Err(error) => {
                    finish(
                        &on_end,
                        Some(ApiError {
                            status: 0,
                            code: "STREAM_ERROR".into(),
                            message: format!("读取流失败：{}", js_message(&error)),
                        }),
                    );
                    return;
                }
            };
            let done = js_sys::Reflect::get(&chunk, &JsValue::from_str("done"))
                .ok()
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            if done {
                break;
            }
            let value = js_sys::Reflect::get(&chunk, &JsValue::from_str("value"))
                .unwrap_or(JsValue::UNDEFINED);
            if !value.is_undefined() && !value.is_null() {
                let bytes: Uint8Array = value.unchecked_into();
                let text = decoder
                    .decode_with_buffer_source_and_options(&bytes, &decode_options())
                    .unwrap_or_default();
                buffer.push_str(&text);
                let (frames, rest) = crate::features::ai::sse::split_frames(&buffer);
                buffer = rest;
                for frame in frames {
                    on_frame(frame);
                }
            }
        }

        finish(&on_end, None);
    });

    PluginSseHandle { token }
}

fn decode_options() -> web_sys::TextDecodeOptions {
    let options = web_sys::TextDecodeOptions::new();
    options.set_stream(true);
    options
}

fn finish<E>(on_end: &std::rc::Rc<RefCell<Option<E>>>, error: Option<ApiError>)
where
    E: FnOnce(Option<ApiError>) + 'static,
{
    if let Some(cb) = on_end.borrow_mut().take() {
        cb(error);
    }
}

/// 把非 2xx 的响应体解析成与 `services::decode` 同款的 `ApiError`。
///
/// 插件路由的错误信封是 `{ "error": { "code", "message" } }`；
/// 非标准响应体保留原文，便于定位。
fn api_error(status: u16, text: &str) -> ApiError {
    if !text.is_empty() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
            if let Some(error) = value.get("error") {
                let code = error
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("HTTP_ERROR")
                    .to_string();
                let message = error
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or(text)
                    .to_string();
                return ApiError { status, code, message };
            }
            if let Some(message) = value.get("message").and_then(|v| v.as_str()) {
                return ApiError {
                    status,
                    code: "HTTP_ERROR".into(),
                    message: message.to_string(),
                };
            }
        }
    }
    ApiError {
        status,
        code: "HTTP_ERROR".into(),
        message: if text.is_empty() {
            format!("HTTP {status}")
        } else {
            text.to_string()
        },
    }
}

fn js_message(value: &JsValue) -> String {
    value
        .as_string()
        .or_else(|| {
            js_sys::Reflect::get(value, &JsValue::from_str("message"))
                .ok()
                .and_then(|message| message.as_string())
        })
        .unwrap_or_else(|| "未知错误".to_string())
}

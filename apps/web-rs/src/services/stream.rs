//! SSE 流式 POST（浏览器 fetch + ReadableStream）。
//!
//! 只做一件事：把 `POST <path>` 的 SSE 响应按 `\n\n` 切帧，逐帧回调；
//! 返回中止句柄。协议解析在调用方（见 `features::ai::sse`）。
//!
//! 为什么不用 gloo-net：它把响应体当 text 一次性读完，拿不到增量。

use std::cell::RefCell;
use std::collections::HashMap;

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{AbortController, ReadableStreamDefaultReader, Request, RequestInit, Response};

thread_local! {
    static ABORTS: RefCell<HashMap<u64, AbortController>> = RefCell::new(HashMap::new());
    static NEXT_TOKEN: RefCell<u64> = const { RefCell::new(1) };
}

/// 流式请求句柄：`abort()` 中止；`Drop` 时自动中止，避免组件卸载后继续写信号。
pub struct SseHandle {
    token: u64,
}

impl SseHandle {
    pub fn abort(&self) {
        if let Some(controller) = ABORTS.with(|map| map.borrow_mut().remove(&self.token)) {
            controller.abort();
        }
    }
}

impl Drop for SseHandle {
    fn drop(&mut self) {
        self.abort();
    }
}

/// 发起 SSE POST。`on_frame` 在主线程被逐帧调用；`on_end` 在流结束/出错时调用一次。
///
/// 返回句柄；调用方丢弃即中止。
pub fn post_sse<F, E>(path: &str, body: JsValue, on_frame: F, on_end: E) -> SseHandle
where
    F: Fn(String) + 'static,
    E: FnOnce(Option<String>) + 'static,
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

    let headers = web_sys::Headers::new().expect("Headers");
    let _ = headers.set("Content-Type", "application/json");
    let _ = headers.set("Accept", "text/event-stream");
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
                finish(&on_end, Some(format!("网络错误：{}", js_message(&error))));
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
            let message = if text.is_empty() {
                format!("HTTP {status}")
            } else {
                text
            };
            finish(&on_end, Some(message));
            return;
        }

        let Some(stream) = response.body() else {
            finish(&on_end, Some("响应没有可读流".to_string()));
            return;
        };
        let reader: ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
        let decoder = web_sys::TextDecoder::new().expect("TextDecoder");

        let mut buffer = String::new();
        loop {
            let chunk = match JsFuture::from(reader.read()).await {
                Ok(value) => value,
                Err(error) => {
                    finish(&on_end, Some(format!("读取流失败：{}", js_message(&error))));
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

    SseHandle { token }
}

fn decode_options() -> web_sys::TextDecodeOptions {
    let options = web_sys::TextDecodeOptions::new();
    options.set_stream(true);
    options
}

fn finish<E>(on_end: &std::rc::Rc<RefCell<Option<E>>>, error: Option<String>)
where
    E: FnOnce(Option<String>) + 'static,
{
    if let Some(cb) = on_end.borrow_mut().take() {
        cb(error);
    }
}

fn js_message(value: &JsValue) -> String {
    value
        .as_string()
        .or_else(|| {
            js_sys::Reflect::get(value, &JsValue::from_str("message"))
                .ok()
                .and_then(|m| m.as_string())
        })
        .unwrap_or_else(|| "未知错误".to_string())
}

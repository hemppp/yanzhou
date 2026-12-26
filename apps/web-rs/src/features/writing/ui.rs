//! writing 面板共用的小工具与提示组件。

use leptos::prelude::*;

/// 毫秒时间戳 → 本地化时间。`0` 视为无值。
#[cfg(target_arch = "wasm32")]
pub fn format_timestamp(ms: i64) -> String {
    if ms <= 0 {
        return "—".to_string();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
    date.to_locale_string("zh-CN", &wasm_bindgen::JsValue::UNDEFINED)
        .into()
}

/// 原生单测（非 wasm）没有 `js_sys::Date`：返回稳定的占位文本，便于断言副标题拼接。
#[cfg(not(target_arch = "wasm32"))]
pub fn format_timestamp(ms: i64) -> String {
    if ms <= 0 {
        "—".to_string()
    } else {
        format!("ts:{ms}")
    }
}

/// 逗号/顿号/空格分隔的标签串 → 去重后的字符串数组。
pub fn parse_tags(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split([',', '，', '、', ';', '；', ' ', '\n', '\t']) {
        let tag = part.trim();
        if !tag.is_empty() && !out.iter().any(|item| item == tag) {
            out.push(tag.to_string());
        }
    }
    out
}

/// 空串视为 `None`，否则保留 trim 后的文本。
pub fn trim_opt(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 空串 → `None`；非法数字也按空处理（输入框场景）。
pub fn parse_opt_i64(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        trimmed.parse::<i64>().ok()
    }
}

/// 输入框里的数字；空或非法时回退到 `fallback`。
pub fn parse_i64_or(raw: &str, fallback: i64) -> i64 {
    parse_opt_i64(raw).unwrap_or(fallback)
}

#[component]
pub fn InlineError(#[prop(into)] message: Signal<Option<String>>) -> impl IntoView {
    view! {
        <Show when=move || message.get().is_some()>
            <div class="m-2 rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                {move || message.get().unwrap_or_default()}
            </div>
        </Show>
    }
}

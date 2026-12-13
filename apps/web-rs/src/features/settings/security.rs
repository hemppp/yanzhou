//! 「安全」分区：本地加密存储（对应 React 版 `SettingsPage` security 分类
//! 与 `services/security/encryptionService.ts`）。
//!
//! Web Crypto 与 IndexedDB 的异步生命周期放在 JS 引擎
//! （`apps/web-rs/js/security.ts`，与编辑器同一产物 `nm-engine.js`），
//! Rust 只做 UI、密码强度校验与调用编排：
//! - AES-256-GCM，PBKDF2-HMAC-SHA256（600k 迭代）；
//! - 密文存 IndexedDB `novelmuse_db/encrypted_data`（与旧版同一库/表）；
//! - 强度校验规则逐条对齐旧版。

use leptos::prelude::*;
use js_sys::Promise;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};

#[component]
pub fn SecurityPanel() -> impl IntoView {
    let (password, set_password) = signal(String::new());
    let (status, set_status) = signal(None::<(bool, String)>);
    let busy = RwSignal::new(false);

    let test = move |_| {
        let pass = password.get_untracked();
        if busy.get_untracked() {
            return;
        }
        if let Err(errors) = validate_password(&pass) {
            set_status.set(Some((false, errors.join("；"))));
            return;
        }
        busy.set(true);
        set_status.set(None);
        spawn_local(async move {
            match call_engine("testEncryption", &pass).await {
                Ok((ok, message)) => set_status.set(Some((ok, message))),
                Err(err) => set_status.set(Some((false, format!("加密测试失败：{err}")))),
            }
            busy.set(false);
        });
    };

    let clear = move |_| {
        spawn_local(async move {
            match call_engine("clearEncryption", "").await {
                Ok((ok, message)) => set_status.set(Some((ok, message))),
                Err(err) => set_status.set(Some((false, format!("清除失败：{err}")))),
            }
        });
    };

    view! {
        <div class="space-y-4">
            <h2 class="text-base font-semibold">"本地加密存储"</h2>
            <p class="text-sm text-muted-foreground">
                "使用 AES-256-GCM 加密存储于 IndexedDB 的本地数据；密码不会离开本机。"
            </p>

            <label class="block max-w-sm">
                <span class="mb-1 block text-sm text-muted-foreground">"加密密码"</span>
                <input
                    type="password"
                    class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                    placeholder="至少 8 位，含大小写字母与数字"
                    prop:value=move || password.get()
                    on:input=move |ev| set_password.set(event_target_value(&ev))
                />
            </label>

            <div class="flex gap-2">
                <button
                    class="rounded-md bg-primary px-4 py-1.5 text-sm text-primary-foreground disabled:opacity-50"
                    disabled=move || busy.get() || password.get().is_empty()
                    on:click=test
                >
                    {move || if busy.get() { "测试中…" } else { "测试加密" }}
                </button>
                <button
                    class="rounded-md border border-destructive/50 px-4 py-1.5 text-sm text-destructive"
                    on:click=clear
                >
                    "清除"
                </button>
            </div>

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
                    {move || status.get().map(|(_, message)| message).unwrap_or_default()}
                </div>
            </Show>

            <p class="text-xs text-muted-foreground">
                "密码仅用于派生密钥；忘记密码无法恢复已加密数据。"
            </p>
        </div>
    }
}

fn validate_password(password: &str) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    if password.chars().count() < 8 {
        errors.push("密码至少需要 8 个字符".to_string());
    }
    if !password.chars().any(|c| c.is_ascii_uppercase()) {
        errors.push("密码必须包含至少一个大写字母".to_string());
    }
    if !password.chars().any(|c| c.is_ascii_lowercase()) {
        errors.push("密码必须包含至少一个小写字母".to_string());
    }
    if !password.chars().any(|c| c.is_ascii_digit()) {
        errors.push("密码必须包含至少一个数字".to_string());
    }
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

/// 调 `window.__nmEngine.<fn>(arg)`，返回 `{ok, message}`。
async fn call_engine(func: &str, arg: &str) -> Result<(bool, String), String> {
    let engine = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("__nmEngine"))
        .map_err(|_| "编辑器引擎未加载".to_string())?;
    if engine.is_undefined() || engine.is_null() {
        return Err("编辑器引擎未加载（/assets/nm-engine.js）".to_string());
    }
    let function = js_sys::Reflect::get(&engine, &JsValue::from_str(func))
        .map_err(|_| format!("引擎缺少 {func}"))?;
    let function = function
        .dyn_ref::<js_sys::Function>()
        .ok_or_else(|| format!("引擎的 {func} 不是函数"))?;
    let result = function
        .call1(&engine, &JsValue::from_str(arg))
        .map_err(|e| format!("{:?}", e))?;
    let promise: Promise = result
        .dyn_into()
        .map_err(|_| "引擎未返回 Promise".to_string())?;
    let value = JsFuture::from(promise)
        .await
        .map_err(|e| format!("{:?}", e))?;
    let ok = js_sys::Reflect::get(&value, &JsValue::from_str("ok"))
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let message = js_sys::Reflect::get(&value, &JsValue::from_str("message"))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    Ok((ok, message))
}

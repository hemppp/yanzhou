//! 全局 Toast 通知（对应 React 版 `ui-kit/ToastProvider`）。
//!
//! 任意模块调用 [`push_toast`] 即可；[`ToastHost`] 挂在 App 根部订阅队列。
//! 自动 4 秒消失，可手动关闭；错误类不自动消失（与 React 版一致）。

use std::sync::atomic::{AtomicU64, Ordering};

use leptos::prelude::*;
use wasm_bindgen::JsCast;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
}

thread_local! {
    static TOASTS: RwSignal<Vec<ToastItem>> = RwSignal::new(Vec::new());
}

fn toasts() -> RwSignal<Vec<ToastItem>> {
    TOASTS.with(|s| *s)
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn push_toast(kind: ToastKind, message: impl Into<String>) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let item = ToastItem { id, kind, message: message.into() };
    toasts().update(|list| list.push(item.clone()));
    if kind != ToastKind::Error {
        schedule_dismiss(id, 4000);
    }
}

pub fn dismiss_toast(id: u64) {
    toasts().update(|list| list.retain(|t| t.id != id));
}

fn schedule_dismiss(id: u64, ms: i32) {
    let Some(window) = web_sys::window() else { return };
    let cb = wasm_bindgen::closure::Closure::once(move || dismiss_toast(id));
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
        cb.as_ref().unchecked_ref(),
        ms,
    );
    cb.forget();
}

#[component]
pub fn ToastHost() -> impl IntoView {
    view! {
        <div class="pointer-events-none fixed bottom-4 right-4 z-[9999] flex w-80 flex-col gap-2">
            {move || {
                toasts()
                    .get()
                    .into_iter()
                    .map(|t| {
                        let tone = match t.kind {
                            ToastKind::Info => "border-border bg-card text-foreground",
                            ToastKind::Success => "border-emerald-500/40 bg-emerald-50 text-emerald-900",
                            ToastKind::Error => "border-destructive/50 bg-destructive/10 text-destructive",
                        };
                        let id = t.id;
                        view! {
                            <div class=format!("pointer-events-auto flex items-start gap-2 rounded-lg border px-3 py-2 text-sm shadow-lg {tone}")>
                                <span class="min-w-0 flex-1 break-words">{t.message}</span>
                                <button
                                    class="shrink-0 rounded px-1 text-xs opacity-60 hover:opacity-100"
                                    aria-label="关闭通知"
                                    on:click=move |_| dismiss_toast(id)
                                >
                                    "✕"
                                </button>
                            </div>
                        }
                    })
                    .collect_view()
            }}
        </div>
    }
}

//! 全局 Toast 通知（对应 React 版 `ui-kit/ToastProvider`）。
//!
//! 任意模块调用 [`push_toast`] 即可；[`ToastHost`] 挂在 App 根部订阅队列。
//! 自动 4 秒消失，可手动关闭；错误类不自动消失（与 React 版一致）。
//!
//! ★ 队列不能放成 `thread_local!` 里的全局 `RwSignal`：它会在第一次读取
//!   （ToastHost 渲染时）绑定到当时那个渲染作用域的 owner 上，该作用域释放后
//!   整个 signal 被销毁，之后任何 `push_toast` 触发 ToastHost 重绘都会读到
//!   已释放的 reactive value，WASM panic，整页停摆（AI 确认提案后 2ms 必现）。
//!   因此全局只存**纯数据队列 + 监听器表**；响应式信号归 ToastHost 组件所有，
//!   挂载时注册监听、卸载时注销（与 chat.rs 的 `REWRITE_LISTENERS` 同一套做法）。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
    /// 可选操作按钮文案（如「查看影响」）；点击后执行对应回调并关闭提示。
    pub action_label: Option<String>,
}

thread_local! {
    /// 全局 toast 队列（纯数据，不持有任何 reactive 节点）。
    static TOAST_QUEUE: RefCell<Vec<ToastItem>> = const { RefCell::new(Vec::new()) };
    /// 带操作按钮的 toast 回调：按 toast id 存放，关闭 / 点击后释放。
    static TOAST_ACTIONS: RefCell<HashMap<u64, Box<dyn Fn()>>> = RefCell::new(HashMap::new());
    /// 已挂载 ToastHost 的监听器（cleanup 时按 id 注销并释放）。
    static TOAST_LISTENERS: RefCell<HashMap<u64, wasm_bindgen::closure::Closure<dyn FnMut()>>> =
        RefCell::new(HashMap::new());
    static NEXT_LISTENER: Cell<u64> = const { Cell::new(1) };
}

fn snapshot() -> Vec<ToastItem> {
    TOAST_QUEUE.with(|queue| queue.borrow().clone())
}

/// 通知所有已挂载的 ToastHost 刷新（没有宿主时只入队，下次挂载时可见）。
fn notify_hosts() {
    TOAST_LISTENERS.with(|listeners| {
        for handler in listeners.borrow().values() {
            let f: &js_sys::Function = handler.as_ref().unchecked_ref();
            let _ = f.call0(&wasm_bindgen::JsValue::NULL);
        }
    });
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn push_toast(kind: ToastKind, message: impl Into<String>) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let item = ToastItem { id, kind, message: message.into(), action_label: None };
    TOAST_QUEUE.with(|queue| queue.borrow_mut().push(item));
    notify_hosts();
    if kind != ToastKind::Error {
        schedule_dismiss(id, 4000);
    }
}

/// 带操作按钮的 toast（例如「已移入回收站」+「查看影响」）。
pub fn push_toast_with_action(
    kind: ToastKind,
    message: impl Into<String>,
    action_label: impl Into<String>,
    action: impl Fn() + 'static,
) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let item = ToastItem {
        id,
        kind,
        message: message.into(),
        action_label: Some(action_label.into()),
    };
    TOAST_ACTIONS.with(|actions| actions.borrow_mut().insert(id, Box::new(action)));
    TOAST_QUEUE.with(|queue| queue.borrow_mut().push(item));
    notify_hosts();
    if kind != ToastKind::Error {
        schedule_dismiss(id, 4000);
    }
}

pub fn dismiss_toast(id: u64) {
    TOAST_ACTIONS.with(|actions| actions.borrow_mut().remove(&id));
    TOAST_QUEUE.with(|queue| queue.borrow_mut().retain(|t| t.id != id));
    notify_hosts();
}

fn run_toast_action(id: u64) {
    let action = TOAST_ACTIONS.with(|actions| actions.borrow_mut().remove(&id));
    if let Some(action) = action {
        action();
    }
    dismiss_toast(id);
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
    // 响应式信号归本组件所有：随 ToastHost 存活与释放。
    let toasts = RwSignal::new(snapshot());
    let listener_id = TOAST_LISTENERS.with(|listeners| {
        let id = NEXT_LISTENER.with(|cell| {
            let id = cell.get();
            cell.set(id.wrapping_add(1));
            id
        });
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            // 宿主卸载瞬间仍有事件在途时 try_set 静默返回，不 panic。
            let _ = toasts.try_set(snapshot());
        });
        listeners.borrow_mut().insert(id, handler);
        id
    });
    on_cleanup(move || {
        TOAST_LISTENERS.with(|listeners| {
            listeners.borrow_mut().remove(&listener_id);
        });
    });

    view! {
        <div class="nm-toast-host pointer-events-none fixed bottom-4 right-4 flex w-80 flex-col gap-2">
            {move || {
                toasts
                    .get()
                    .into_iter()
                    .map(|t| {
                        let tone = match t.kind {
                            ToastKind::Info => "border-border bg-card text-foreground",
                            ToastKind::Success => "border-emerald-500/40 bg-emerald-50 text-emerald-900",
                            ToastKind::Error => "border-destructive/50 bg-destructive/10 text-destructive",
                        };
                        let id = t.id;
                        let action_label = t.action_label;
                        view! {
                            <div class=format!("pointer-events-auto flex items-start gap-2 rounded-lg border px-3 py-2 text-sm shadow-lg {tone}")>
                                <span class="min-w-0 flex-1 break-words">{t.message}</span>
                                {action_label.map(|label| view! {
                                    <button
                                        type="button"
                                        class="shrink-0 rounded px-1.5 py-0.5 text-xs font-medium underline underline-offset-2 opacity-80 hover:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                        on:click=move |_| run_toast_action(id)
                                    >
                                        {label}
                                    </button>
                                })}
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

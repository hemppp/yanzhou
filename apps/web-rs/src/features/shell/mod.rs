//! 壳层基础件：可拖拽分栏（对应 React 版 dockview 的最小可用替代）。
//!
//! 完整 dockview（标签堆叠/悬浮/分屏拖出）需要 JS 引擎桥接，见
//! `docs/architecture/frontend-editor-dock-bridge.md`；本模块先提供
//! **左右可拖拽分栏**，满足创作台「章节栏 | 正文 | AI 对话」的实际使用。
//!
//! 宽度持久化到 localStorage，键与 React 版不冲突（`nm:web-rs:shell:*`）。

pub mod activity_bar;
pub mod bottom_panel;
pub mod dock;
pub mod status_bar;

pub use activity_bar::{ActivityBar, ActivityItem};
pub use bottom_panel::BottomPanel;
pub use dock::{close_panel, open_panel, set_panel_title, DockHost, PanelSpec};
pub use status_bar::StatusBar;

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use leptos::prelude::*;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

thread_local! {
    /// 拖拽监听闭包表（id → (mousemove, mouseup)）。闭包不能跨线程，不能塞进
    /// `on_cleanup`（Leptos 要求 Send + Sync），故放 thread_local，清理时按 id 摘。
    static DRAG_LISTENERS: RefCell<Vec<(u64, Closure<dyn FnMut(web_sys::MouseEvent)>, Closure<dyn FnMut(web_sys::MouseEvent)>)>> =
        const { RefCell::new(Vec::new()) };
}
static NEXT_DRAG_ID: AtomicU64 = AtomicU64::new(1);

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn load_width(key: &str, fallback: f64, min: f64, max: f64) -> f64 {
    storage()
        .and_then(|s| s.get_item(key).ok().flatten())
        .and_then(|v| v.parse::<f64>().ok())
        .map(|v| v.clamp(min, max))
        .unwrap_or(fallback)
}

fn save_width(key: &str, value: f64) {
    if let Some(s) = storage() {
        let _ = s.set_item(key, &value.round().to_string());
    }
}


/// 拖拽热区：在 window 上监听 mousemove / mouseup（离开侧栏、滑出窗口都不掉线），
/// 组件卸载时摘掉监听。`from_right` 为真表示分隔条在右栏左缘（宽度 = 视口宽 - 指针）。
fn install_window_drag(
    dragging: StoredValue<bool>,
    width: RwSignal<f64>,
    key: StoredValue<String>,
    min_width: f64,
    max_width: f64,
    from_right: bool,
) {
    let Some(window) = web_sys::window() else { return };
    let on_move = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |ev: web_sys::MouseEvent| {
        if !dragging.get_value() {
            return;
        }
        let next = if from_right {
            let viewport = web_sys::window()
                .and_then(|w| w.inner_width().ok())
                .and_then(|v| v.as_f64())
                .unwrap_or(1200.0);
            viewport - ev.client_x() as f64
        } else {
            ev.client_x() as f64
        };
        width.set(next.clamp(min_width, max_width));
    });
    let on_up = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |_| {
        if dragging.get_value() {
            dragging.set_value(false);
            save_width(&key.get_value(), width.get_untracked());
        }
    });
    let id = NEXT_DRAG_ID.fetch_add(1, Ordering::Relaxed);
    let _ = window.add_event_listener_with_callback("mousemove", on_move.as_ref().unchecked_ref());
    let _ = window.add_event_listener_with_callback("mouseup", on_up.as_ref().unchecked_ref());
    DRAG_LISTENERS.with(|list| list.borrow_mut().push((id, on_move, on_up)));
    on_cleanup(move || {
        DRAG_LISTENERS.with(|list| {
            let pos = list.borrow().iter().position(|(item_id, _, _)| *item_id == id);
            if let Some(pos) = pos {
                let (_, on_move, on_up) = list.borrow_mut().remove(pos);
                if let Some(window) = web_sys::window() {
                    let _ = window.remove_event_listener_with_callback("mousemove", on_move.as_ref().unchecked_ref());
                    let _ = window.remove_event_listener_with_callback("mouseup", on_up.as_ref().unchecked_ref());
                }
            }
        });
    });
}

/// 左侧栏：可拖拽宽度，`side="left"` 时分隔条在右边缘。
#[component]
pub fn ResizableSidebar(
    /// localStorage 键（区分不同页面/位置）。
    storage_key: String,
    #[prop(default = 260.0)] default_width: f64,
    #[prop(default = 180.0)] min_width: f64,
    #[prop(default = 480.0)] max_width: f64,
    children: Children,
) -> impl IntoView {
    let width = RwSignal::new(load_width(&storage_key, default_width, min_width, max_width));
    let dragging = StoredValue::new(false);
    let key = StoredValue::new(storage_key);

    install_window_drag(dragging, width, key, min_width, max_width, false);
    let on_down = move |ev: web_sys::MouseEvent| {
        ev.prevent_default();
        dragging.set_value(true);
    };
    let nudge = move |delta: f64| {
        let next = (width.get_untracked() + delta).clamp(min_width, max_width);
        width.set(next);
        save_width(&key.get_value(), next);
    };

    view! {
        <div
            class="relative flex shrink-0 flex-col overflow-hidden border-r border-border"
            style=move || format!("width: {}px", width.get())
        >
            <div class="min-h-0 flex-1 overflow-y-auto">{children()}</div>
            <div
                class="shell-resize-handle shell-resize-handle--right"
                role="separator"
                aria-orientation="vertical"
                aria-label="调整侧栏宽度"
                tabindex="0"
                on:mousedown=on_down
                on:keydown=move |ev| {
                    match ev.key().as_str() {
                        "ArrowLeft" => { ev.prevent_default(); nudge(-16.0); }
                        "ArrowRight" => { ev.prevent_default(); nudge(16.0); }
                        _ => {}
                    }
                }
            ></div>
        </div>
    }
}

/// 右侧停靠栏：可拖拽宽度，分隔条在左边缘；`open` 为 false 时不渲染。
#[component]
pub fn ResizableDock(
    storage_key: String,
    open: ReadSignal<bool>,
    #[prop(default = 360.0)] default_width: f64,
    #[prop(default = 260.0)] min_width: f64,
    #[prop(default = 720.0)] max_width: f64,
    children: Children,
) -> impl IntoView {
    let width = RwSignal::new(load_width(&storage_key, default_width, min_width, max_width));
    let dragging = StoredValue::new(false);
    let key = StoredValue::new(storage_key);

    install_window_drag(dragging, width, key, min_width, max_width, true);
    let on_down = move |ev: web_sys::MouseEvent| {
        ev.prevent_default();
        dragging.set_value(true);
    };
    // 右栏的分隔条在左缘：向左拖 = 变宽。
    let nudge = move |delta: f64| {
        let next = (width.get_untracked() + delta).clamp(min_width, max_width);
        width.set(next);
        save_width(&key.get_value(), next);
    };

    // 不用 <Show>：children 是一次性 FnOnce，且关闭时保持挂载能保留面板内部状态
    // （例如 AI 对话草稿）。关闭只隐藏，不卸载。
    let content = children();
    view! {
        <div
            class="relative flex shrink-0 flex-col overflow-hidden border-l border-border"
            style=move || {
                if open.get() {
                    format!("width: {}px", width.get())
                } else {
                    "display: none".to_string()
                }
            }
        >
            <div
                class="shell-resize-handle shell-resize-handle--left"
                role="separator"
                aria-orientation="vertical"
                aria-label="调整右侧面板宽度"
                tabindex="0"
                on:mousedown=on_down
                on:keydown=move |ev| {
                    match ev.key().as_str() {
                        "ArrowLeft" => { ev.prevent_default(); nudge(16.0); }
                        "ArrowRight" => { ev.prevent_default(); nudge(-16.0); }
                        _ => {}
                    }
                }
            ></div>
            <div class="min-h-0 flex-1 overflow-hidden">{content}</div>
        </div>
    }
}

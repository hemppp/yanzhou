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
pub use dock::{open_panel, set_panel_title, DockHost, PanelSpec};
pub use status_bar::StatusBar;

use leptos::prelude::*;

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

    let on_down = move |ev: web_sys::MouseEvent| {
        ev.prevent_default();
        dragging.set_value(true);
    };
    let on_move = move |ev: web_sys::MouseEvent| {
        if !dragging.get_value() {
            return;
        }
        // 侧栏从视口左边开始，clientX 即目标宽度。
        let next = (ev.client_x() as f64).clamp(min_width, max_width);
        width.set(next);
    };
    let on_up = move |_| {
        if dragging.get_value() {
            dragging.set_value(false);
            save_width(&key.get_value(), width.get_untracked());
        }
    };

    view! {
        <div
            class="relative flex shrink-0 flex-col overflow-hidden border-r border-border"
            style=move || format!("width: {}px", width.get())
            on:mousemove=on_move
            on:mouseup=on_up
            on:mouseleave=on_up
        >
            <div class="min-h-0 flex-1 overflow-y-auto">{children()}</div>
            <div
                class="absolute right-0 top-0 z-10 h-full w-1 cursor-col-resize hover:bg-primary/40"
                on:mousedown=on_down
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

    let on_down = move |ev: web_sys::MouseEvent| {
        ev.prevent_default();
        dragging.set_value(true);
    };
    let on_move = move |ev: web_sys::MouseEvent| {
        if !dragging.get_value() {
            return;
        }
        let Some(window) = web_sys::window() else { return };
        let viewport = window.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1200.0);
        // 右栏宽度 = 视口宽 - 指针位置。
        let next = (viewport - ev.client_x() as f64).clamp(min_width, max_width);
        width.set(next);
    };
    let on_up = move |_| {
        if dragging.get_value() {
            dragging.set_value(false);
            save_width(&key.get_value(), width.get_untracked());
        }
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
            on:mousemove=on_move
            on:mouseup=on_up
            on:mouseleave=on_up
        >
            <div
                class="absolute left-0 top-0 z-10 h-full w-1 cursor-col-resize hover:bg-primary/40"
                on:mousedown=on_down
            ></div>
            <div class="min-h-0 flex-1 overflow-hidden">{content}</div>
        </div>
    }
}

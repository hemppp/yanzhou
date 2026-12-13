//! 共享 UI 组件。
//!
//! 分批迁移期间只收口跨页面复用的小组件；页面私有结构留在各自模块。

pub mod command_palette;
pub mod icon;
pub mod icons;
pub mod toast;

pub use command_palette::CommandPalette;
pub use icon::{icon_static, Icon};
pub use toast::{push_toast, ToastHost, ToastKind};

use leptos::prelude::*;

use crate::services::ApiError;

#[component]
pub fn Spinner() -> impl IntoView {
    view! {
        <div class="flex items-center justify-center py-12 text-muted-foreground">
            <span class="inline-block h-5 w-5 animate-spin rounded-full border-2 border-current border-t-transparent"></span>
            <span class="ml-3 text-sm">"加载中…"</span>
        </div>
    }
}

#[component]
pub fn ErrorBanner(error: ApiError) -> impl IntoView {
    view! {
        <div class="rounded-lg border border-destructive/40 bg-destructive/10 px-4 py-3 text-sm text-destructive">
            <div class="font-medium">{error.code.clone()}</div>
            <div class="mt-1 opacity-80">{error.message.clone()}</div>
        </div>
    }
}

#[component]
pub fn EmptyState(title: String, hint: String) -> impl IntoView {
    view! {
        <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-border px-6 py-16 text-center">
            <div class="text-base font-medium text-foreground">{title}</div>
            <div class="mt-2 text-sm text-muted-foreground">{hint}</div>
        </div>
    }
}

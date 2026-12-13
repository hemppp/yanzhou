//! 顶层路由与全局壳。
//!
//! 路由与 React 版保持一致：
//! - `/` 落地页
//! - `/bookshelf` 书架
//! - `/project/:projectId/:sessionId` 创作台
//! - `/settings` 设置
//!
//! 插件路由后续由注册表追加（见 docs/architecture/frontend-rust-rewrite.md）。

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

use crate::components::{CommandPalette, ToastHost};
use crate::features::tour::TourHost;
use crate::pages;

#[component]
pub fn App() -> impl IntoView {
    // 插件注册表必须挂在**应用根 owner** 上。
    //
    // 注册项（面板 / 命令 / 设置区块）里的回调是 `UnsyncCallback`，内部持有创建
    // 时所在 owner 的存储；若在页面组件里首次调用 `register_builtin`，注册项就
    // 绑到了页面 owner 上 —— 离开页面后回调失效，第二次回到设置页渲染这些区块时
    // 会读到已释放的 reactive value 直接 panic（表现为设置页打不开）。
    let registry = crate::features::plugins::use_plugin_registry();
    if !registry.is_initialized() {
        crate::features::plugins::register_builtin(&registry);
    }
    view! {
        <Router>
            <Routes fallback=|| view! { <pages::NotFound/> }>
                <Route path=path!("/") view=pages::Landing/>
                <Route path=path!("/bookshelf") view=pages::Bookshelf/>
                <Route path=path!("/settings") view=pages::Settings/>
                <Route path=path!("/project/:book_id") view=pages::Project/>
                <Route path=path!("/project/:book_id/:chapter_id") view=pages::Project/>
            </Routes>
            <CommandPalette/>
            <ToastHost/>
            <TourHost/>
        </Router>
    }
}

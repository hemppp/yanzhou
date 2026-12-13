//! 砚舟前端 Rust/WASM 入口（Leptos CSR）。
//!
//! 与 `apps/web`（React）并行开发；构建产物由 Rust server 的 `WEB_DIST_PATH` 托管。
//! 页面、数据层与组件按 `docs/architecture/frontend-rust-rewrite.md` 的分批约定推进。

mod app;
mod components;
mod features;
mod models;
mod pages;
mod services;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    let _ = wasm_logger::init(wasm_logger::Config::default());

    // 挂载到 #root（而非 append 到 body），并清掉 index.html 的加载占位。
    // 应用已保存的字体排版偏好（面板未打开过也要生效）。
    crate::features::plugin_panels::typography::apply_saved_typography();
    // 自定义背景图（本机偏好，与字体同口径）。
    crate::features::appearance::apply_saved_wallpaper();

    let root = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("root"))
        .expect("缺少 #root 挂载点");
    root.set_inner_html("");
    let doc = web_sys::window().unwrap().document().unwrap();
    if let Some(html) = doc.document_element() {
        let _ = html.set_attribute("data-wasm-started", "1");
    }
    // UnmountHandle 的 Drop 会卸载视图，根应用必须 forget。
    leptos::mount::mount_to(root.unchecked_into::<web_sys::HtmlElement>(), app::App).forget();
    if let Some(html) = doc.document_element() {
        let _ = html.set_attribute("data-wasm-mounted", "1");
    }
}

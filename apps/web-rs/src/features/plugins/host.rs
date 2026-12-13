//! 插件面板宿主（**内置迁移**）。
//!
//! [`PluginPanelHost`] 是 F8 提供给后续 shell 接线的 Leptos 组件：
//! - 从 [`PluginRegistry`] 读取面板候选池并按项目模式过滤；
//! - 默认只渲染「已打开」的面板（`open_panel` / `toggle_panel` 写入的状态）；
//! - 占位面板显示迁移提示，远端面板渲染 iframe（兼容层描述）。
//!
//! 本组件不修改 `app.rs`，由协调者后续接进 ProjectLayout 等价壳层。

use leptos::prelude::*;

use super::registry::{use_plugin_registry, PluginRegistry};
use super::types::{PanelBody, PanelDef, ProjectMode};

/// 插件面板宿主。
///
/// 用法（后续 shell 接线）：
///
/// ```ignore
/// let mode = Signal::derive(move || ProjectMode::from_optional(project.get().as_ref().map(|p| p.mode.as_str())));
/// view! { <PluginPanelHost mode=mode/> }
/// ```
///
/// - `mode`：当前项目创作模式（`into` 支持直接传 `ProjectMode`）；
/// - `registry`：缺省从 context 取（`use_plugin_registry()`）；
/// - `only_open`：默认 true。设为 false 时宿主会列出该模式下所有候选面板，
///   便于调试 / 面板目录页。
#[component]
pub fn PluginPanelHost(
    #[prop(into)] mode: Signal<ProjectMode>,
    #[prop(optional)] registry: Option<PluginRegistry>,
    #[prop(default = true)] only_open: bool,
) -> impl IntoView {
    let registry = registry.unwrap_or_else(use_plugin_registry);

    let visible_panels = move || {
        let project_mode = mode.get();
        let mut panels = registry.panels_for(project_mode);
        if only_open {
            let open_keys = registry.open_panel_keys();
            panels.retain(|panel| open_keys.iter().any(|key| key == &panel.key));
        }
        panels
    };

    view! {
        <section class="flex h-full min-h-0 flex-col gap-2 overflow-auto p-2">
            {move || {
                let panels = visible_panels();
                if panels.is_empty() {
                    view! {
                        <div class="flex h-full items-center justify-center rounded-xl border border-dashed border-border px-6 py-12 text-center text-sm text-muted-foreground">
                            "当前模式没有打开的插件面板"
                        </div>
                    }
                    .into_any()
                } else {
                    panels
                        .into_iter()
                        .map(render_panel)
                        .collect_view()
                        .into_any()
                }
            }}
        </section>
    }
}

fn render_panel(panel: PanelDef) -> AnyView {
    let PanelDef {
        key,
        label,
        body,
        plugin_id,
        ..
    } = panel;

    let body_view = render_body(&label, body);

    view! {
        <article
            class="flex min-h-[240px] flex-col overflow-hidden rounded-xl border border-border bg-card shadow-sm"
            id=format!("plugin-panel-{key}")
        >
            <header class="flex items-center gap-2 border-b border-border px-3 py-2">
                <span class="text-sm font-medium text-foreground">{label}</span>
                <span class="ml-auto text-xs text-muted-foreground">
                    {plugin_id.unwrap_or_default()}
                </span>
            </header>
            <div class="min-h-0 flex-1 overflow-auto">{body_view}</div>
        </article>
    }
    .into_any()
}

fn render_body(label: &str, body: PanelBody) -> AnyView {
    match body {
        PanelBody::Empty => view! {
            <div class="p-4 text-sm text-muted-foreground">"空面板"</div>
        }
        .into_any(),

        // 内置迁移占位：等对应插件用 Leptos 重写后替换成 PanelBody::Custom。
        PanelBody::Placeholder {
            plugin_id,
            title,
            hint,
        } => view! {
            <div class="flex h-full flex-col gap-2 p-4 text-sm">
                <div class="font-medium text-foreground">{title}</div>
                <p class="text-muted-foreground">{hint}</p>
                <p class="mt-auto text-xs text-muted-foreground">
                    "内置插件迁移占位：" {plugin_id}
                </p>
            </div>
        }
        .into_any(),

        // 兼容层：远端第三方面板。真实插件页面由 iframe 自行渲染，
        // 与本仓 WASM 隔离；postMessage 协议见 compat.rs。
        PanelBody::Remote { iframe_url } => view! {
            <iframe
                class="h-full min-h-[320px] w-full border-0 bg-background"
                src=iframe_url
                title=label.to_string()
                sandbox="allow-scripts allow-same-origin allow-forms"
            ></iframe>
        }
        .into_any(),

        // 已迁移的内置插件 UI（当前骨架尚未产生这种面板）。
        PanelBody::Custom(render) => render.try_run(()).unwrap_or_else(|| {
            view! {
                <div class="p-4 text-sm text-muted-foreground">
                    "面板组件已卸载或尚未挂载"
                </div>
            }
            .into_any()
        }),
    }
}

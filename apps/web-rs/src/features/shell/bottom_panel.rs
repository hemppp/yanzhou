//! 底部面板细条 + 展开区，对应 React 版 `DockShell` 的 `dock-bottom-*`。
//!
//! 细条常驻（28px）：左侧「底部面板」开合按钮，右侧「快捷短语 N」。
//! 展开后显示问题清单/快捷短语占位区（后续接入真实数据）。
//!
//! 样式复用 `dock-bottom-*` 类（`dist/assets/project.css` 已包含）。

use leptos::prelude::*;

use crate::components::Icon;

#[component]
pub fn BottomPanel(
    /// 快捷短语条数（0 时右侧显示「0」）。
    #[prop(into, default = Signal::derive(|| 0usize))] quick_phrase_count: Signal<usize>,
    /// 展开区内容（目前是快捷短语栏）；缺省显示空态。
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    // children 是一次性 FnOnce，而 <Show> 的分支要求 Fn —— 先求值成 AnyView。
    let expanded = children.map(|children| children().into_any());

    view! {
        <div class="dock-bottom-area">
            <div class="dock-bottom-bar">
                <button
                    type="button"
                    class="dock-bottom-toggle"
                    aria-expanded=move || open.get()
                    on:click=move |_| open.update(|v| *v = !*v)
                >
                    <span class="dock-bottom-title">"底部面板"</span>
                </button>
                <div class="dock-bottom-right">
                    <span>"快捷短语 " {move || quick_phrase_count.get()}</span>
                </div>
            </div>

            // 不用 <Show>：children 是一次性 FnOnce，Show 的分支要求 Fn。
            // 关闭时只隐藏不卸载（与 ResizableDock 同一策略，保留展开区状态）。
            <div
                class="dock-bottom-body"
                style=move || if open.get() { "" } else { "display: none" }
            >
                {match expanded {
                    Some(content) => content,
                    None => view! {
                        <section class="dock-bottom-section dock-bottom-section--main">
                            <div class="dock-bottom-section-title">"问题"</div>
                            <div class="dock-bottom-section-body">
                                <div class="p-3 text-xs text-muted-foreground">"暂无问题"</div>
                            </div>
                        </section>
                    }
                    .into_any(),
                }}
            </div>
        </div>
    }
}

/// 底部细条上的「快捷短语」入口（React 版在细条右侧显示计数）。
#[component]
pub fn QuickPhraseBadge(count: usize) -> impl IntoView {
    view! {
        <span class="dock-bottom-right">
            <Icon name="zap" size=12/>
            <span>"快捷短语 " {count}</span>
        </span>
    }
}

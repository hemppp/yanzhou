//! 底部细条 + 展开区（快捷短语）。
//!
//! 原 React 版是「底部面板 / 问题清单」的 VS Code 式空栏；这里收成一条有实际
//! 内容的「快捷短语」条：左侧是开合按钮（带计数），右侧是一句操作提示，
//! 展开后直接是快捷短语区（点击插入光标处 / 添加自定义短语）。
//!
//! 样式复用 `dock-bottom-*` 类（`dist/assets/project.css` 已包含）。

use leptos::prelude::*;

use crate::components::Icon;

#[component]
pub fn BottomPanel(
    /// 快捷短语条数（0 时提示「展开添加」）。
    #[prop(into, default = Signal::derive(|| 0usize))] quick_phrase_count: Signal<usize>,
    /// 展开状态；外部（如状态栏「快捷短语」入口）可共享同一信号强制展开。
    #[prop(optional)] open: Option<RwSignal<bool>>,
    /// 展开区内容（目前是快捷短语栏）；缺省显示空态。
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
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
                    <Icon name="zap" size=12/>
                    <span class="dock-bottom-title">"快捷短语"</span>
                    <span class="dock-bottom-count">{move || quick_phrase_count.get()}</span>
                </button>
                <div class="dock-bottom-right">
                    {move || {
                        if open.get() {
                            "点击短语插入到光标处"
                        } else if quick_phrase_count.get() == 0 {
                            "暂无短语 · 展开添加"
                        } else {
                            "展开查看"
                        }
                    }}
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
                            <div class="dock-bottom-section-title">"快捷短语"</div>
                            <div class="dock-bottom-section-body">
                                <div class="p-3 text-xs text-muted-foreground">"暂无短语"</div>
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

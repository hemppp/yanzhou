//! 「左关右开」技能开关。
//!
//! 对应 React 版 `workbench/web/skills/SkillSwitch.tsx`：不用 checkbox，两个状态都写出来，
//! 窄栏里也不用靠颜色猜。真按钮 + `role="switch"` + `aria-checked`，键盘可操作。
//!
//! `busy` 时只禁用按钮、**不回退视觉状态**（否则会有「点完弹回去」的错觉）。

use leptos::prelude::*;

#[component]
pub fn SkillSwitch(
    enabled: bool,
    #[prop(default = false)] busy: bool,
    /// 无障碍名（如「世界观顾问 技能开关」）。
    label: String,
    on_change: Callback<bool>,
) -> impl IntoView {
    let style = if enabled {
        "position:relative;width:62px;height:26px;flex-shrink:0;padding:0;border-radius:9999px;\
         border:1px solid hsl(var(--state-done, 142 71% 45%));\
         background:linear-gradient(135deg, hsl(var(--state-done, 142 71% 45%) / 0.20), \
         hsl(var(--state-done, 142 71% 45%) / 0.10));"
    } else {
        "position:relative;width:62px;height:26px;flex-shrink:0;padding:0;border-radius:9999px;\
         border:1px solid hsl(var(--border));background:hsl(var(--muted) / 0.6);"
    };
    let knob_style = if enabled {
        "position:absolute;top:1px;left:36px;width:22px;height:22px;border-radius:9999px;\
         background:hsl(var(--background));box-shadow:0 1px 3px hsl(var(--ink-deep, 220 20% 10%) / 0.25);\
         transition:left 160ms cubic-bezier(0.4, 0, 0.2, 1);"
    } else {
        "position:absolute;top:1px;left:1px;width:22px;height:22px;border-radius:9999px;\
         background:hsl(var(--background));box-shadow:0 1px 3px hsl(var(--ink-deep, 220 20% 10%) / 0.25);\
         transition:left 160ms cubic-bezier(0.4, 0, 0.2, 1);"
    };
    let off_style = if enabled {
        "position:absolute;left:10px;top:0;height:24px;line-height:24px;font-size:12px;\
         font-weight:600;color:hsl(var(--muted-foreground) / 0.7);"
    } else {
        "position:absolute;left:10px;top:0;height:24px;line-height:24px;font-size:12px;\
         font-weight:600;color:hsl(var(--foreground));"
    };
    let on_style = if enabled {
        "position:absolute;right:10px;top:0;height:24px;line-height:24px;font-size:12px;\
         font-weight:600;color:hsl(var(--foreground));"
    } else {
        "position:absolute;right:10px;top:0;height:24px;line-height:24px;font-size:12px;\
         font-weight:600;color:hsl(var(--muted-foreground) / 0.7);"
    };
    let checked = if enabled { "true" } else { "false" };
    let title = if enabled { "点击关闭" } else { "点击开启" };

    view! {
        <button
            type="button"
            role="switch"
            aria-checked=checked
            aria-label=label
            title=title
            disabled=busy
            style=style
            on:click=move |_| on_change.run(!enabled)
        >
            <span style=off_style aria-hidden="true">"关"</span>
            <span style=on_style aria-hidden="true">"开"</span>
            <span style=knob_style aria-hidden="true"></span>
        </button>
    }
}

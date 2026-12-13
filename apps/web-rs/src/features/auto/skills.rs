//! 技能库槽位（占位）。
//!
//! ★ 技能库的 Rust 实现由另一个批次在 `features/skills` 提供，本目录**不重复实现**
//!   （两套技能面板必然漂移，且会争同一份数据）。这里只留一个明确的占位，
//!   等 `features/skills` 落地后由 `auto_panel` 的调用方直接替换。

use leptos::prelude::*;

/// 技能库占位：说明由谁负责，避免被当成「功能坏了」。
#[component]
pub fn SkillsSlot() -> impl IntoView {
    view! {
        <div class="flex h-full items-center justify-center bg-background p-6 text-center">
            <div>
                <div class="text-base font-medium text-foreground">"技能库"</div>
                <p class="mt-2 text-sm text-muted-foreground">
                    "技能库面板由「技能」功能域提供，本工作台只保留入口槽位。"
                </p>
                <p class="mt-1 text-xs text-muted-foreground">
                    "接入后此面板会替换为完整的技能列表与开关。"
                </p>
            </div>
        </div>
    }
}

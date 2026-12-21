//! 设置 → 通用：每日目标、自动保存间隔、快捷键说明。

use leptos::prelude::*;

use crate::components::Icon;
use crate::features::editor::inline_ai::{self, GhostLength};
use crate::features::settings::storage;

const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+K", "打开命令面板"),
    ("Ctrl+S", "保存"),
    ("Tab", "切换到 AI 设置"),
    ("Esc", "关闭"),
    ("Alt+1~6", "切换侧栏"),
    ("Alt+0", "隐藏面板"),
    ("Tab", "采纳 Ghost 预判（光标处出现灰色建议时）"),
    ("Alt+]", "换一条 Ghost 建议"),
    ("Esc", "忽略 Ghost 预判"),
];

#[component]
pub fn GeneralPanel() -> impl IntoView {
    let daily_goal = RwSignal::new(storage::load_daily_goal());
    let auto_save = RwSignal::new(storage::load_auto_save_secs());
    let ghost_enabled = RwSignal::new(inline_ai::ghost_enabled());
    let ghost_length = RwSignal::new(inline_ai::ghost_length().key().to_string());

    view! {
        <section class="nm-card p-6">
            <h2 class="nm-section-title">"写作目标"</h2>
            <div class="space-y-5">
                <div>
                    <label class="nm-label">"每日目标"</label>
                    <div class="mt-1.5 flex items-center gap-2">
                        <NumberField
                            value=daily_goal
                            min=0
                            max=i64::MAX
                            width_class="w-32"
                            unit="字"
                            on_commit=move |value| storage::save_daily_goal(value)
                        />
                    </div>
                </div>
                <div>
                    <label class="nm-label">"自动保存间隔"</label>
                    <div class="mt-1.5 flex items-center gap-2">
                        <NumberField
                            value=auto_save
                            min=10
                            max=300
                            width_class="w-24"
                            unit="秒"
                            on_commit=move |value| storage::save_auto_save_secs(value)
                        />
                    </div>
                    <p class="mt-2 text-xs" style="color: hsl(var(--muted-foreground))">
                        "每日目标与今日字数同存于 novelmuse:stats；自动保存间隔存于 novelmuse:autoSaveInterval。"
                    </p>
                </div>
            </div>
        </section>

        <section class="nm-card p-6">
            <h2 class="nm-section-title flex items-center gap-2">
                <Icon name="sparkles" size=16/>
                "写作辅助"
            </h2>
            <div class="space-y-5">
                <label class="flex items-center gap-2.5 text-sm cursor-pointer">
                    <input
                        type="checkbox"
                        prop:checked=move || ghost_enabled.get()
                        on:change=move |event| {
                            let checked = event_target_checked(&event);
                            ghost_enabled.set(checked);
                            inline_ai::set_ghost_enabled(checked);
                        }
                    />
                    <span>"AI 续写预判（Ghost）"</span>
                    <span class="text-xs" style="color: hsl(var(--muted-foreground))">
                        "停笔 1.2 秒后光标处出现灰色建议；Tab 采纳、Alt+] 换一条、Esc 忽略"
                    </span>
                </label>
                <div>
                    <label class="nm-label">"预判长度"</label>
                    <select
                        class="mt-1.5 nm-input-sm px-3 py-1.5 text-sm"
                        prop:value=move || ghost_length.get()
                        on:change=move |event| {
                            let value = event_target_value(&event);
                            let length = GhostLength::from_key(&value);
                            ghost_length.set(length.key().to_string());
                            inline_ai::set_ghost_length(length);
                        }
                    >
                        {GhostLength::ALL
                            .into_iter()
                            .map(|length| {
                                view! {
                                    <option value=length.key()>{length.label()}</option>
                                }
                            })
                            .collect_view()}
                    </select>
                    <p class="mt-2 text-xs" style="color: hsl(var(--muted-foreground))">
                        "存于 nm:web-rs:ghost-enabled / nm:web-rs:ghost-length。"
                    </p>
                </div>
            </div>
        </section>

        <section class="nm-card p-6">
            <h2 class="nm-section-title flex items-center gap-2">
                <Icon name="compass" size=16/>
                "新手引导"
            </h2>
            <p class="mb-4 text-sm" style="color: hsl(var(--ink-light) / 0.7)">
                "首次进入创作台时会自动播放一次写作功能引导，跳过或看完都算完成。这里可以随时重看，也可以单独看书架或首页的流程导览。"
            </p>
            <div class="flex flex-wrap gap-2">
                <button
                    type="button"
                    class="nm-btn-apple nm-btn-apple-primary text-xs px-4 py-1.5"
                    on:click=move |_| {
                        let _ = crate::features::tour::start_tour(crate::features::tour::TourId::Home);
                    }
                >
                    "首页导览"
                </button>
                <button
                    type="button"
                    class="nm-btn-apple text-xs px-4 py-1.5"
                    on:click=move |_| {
                        let _ = crate::features::tour::start_tour(crate::features::tour::TourId::Bookshelf);
                    }
                >
                    "书架导览"
                </button>
                <button
                    type="button"
                    class="nm-btn-apple text-xs px-4 py-1.5"
                    on:click=move |_| {
                        // 创作台导览的锚点只在项目页存在：不在项目页时明确提示。
                        if !crate::features::tour::start_tour(crate::features::tour::TourId::Project) {
                            crate::components::push_toast(
                                crate::components::ToastKind::Info,
                                "请先打开一本书，再观看创作台导览",
                            );
                        }
                    }
                >
                    "创作台导览"
                </button>
            </div>
        </section>

        <section class="nm-card p-6">
            <h2 class="nm-section-title flex items-center gap-2">
                <Icon name="keyboard" size=16/>
                "快捷键"
            </h2>
            <div class="grid gap-3 text-sm sm:grid-cols-2">
                {SHORTCUTS
                    .iter()
                    .map(|(key, desc)| {
                        view! {
                            <div class="flex items-center gap-2.5 py-1.5">
                                <kbd
                                    class="rounded px-2 py-0.5 font-mono text-xs"
                                    style="background: rgb(var(--glass-tint) / 0.5); border: 0.5px solid hsl(var(--border) / 0.6); color: hsl(var(--ink-light))"
                                >
                                    {*key}
                                </kbd>
                                <span style="color: hsl(var(--ink-light) / 0.7)">{*desc}</span>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </section>
    }
}

fn event_target_checked(event: &web_sys::Event) -> bool {
    use wasm_bindgen::JsCast;
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.checked())
        .unwrap_or(false)
}

/// 受控数字输入：输入过程中允许暂时为空/非法，失焦时回落到当前有效值。
#[component]
fn NumberField<F>(
    value: RwSignal<i64>,
    min: i64,
    max: i64,
    width_class: &'static str,
    unit: &'static str,
    on_commit: F,
) -> impl IntoView
where
    F: Fn(i64) + Copy + 'static,
{
    let text = RwSignal::new(value.get_untracked().to_string());

    let commit = move || {
        let parsed = text.get_untracked().trim().parse::<i64>();
        match parsed {
            Ok(raw) => {
                let clamped = raw.clamp(min, max);
                value.set(clamped);
                text.set(clamped.to_string());
                on_commit(clamped);
            }
            Err(_) => text.set(value.get_untracked().to_string()),
        }
    };

    view! {
        <input
            type="number"
            min=min.to_string()
            max=max.to_string()
            class=format!("nm-input-sm {width_class} px-3 py-1.5 text-sm")
            prop:value=move || text.get()
            on:input=move |ev| text.set(event_target_value(&ev))
            on:change=move |_| commit()
            on:blur=move |_| commit()
        />
        <span class="text-sm" style="color: hsl(var(--ink-light) / 0.6)">{unit}</span>
    }
}

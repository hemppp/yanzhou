//! 设置 → 外观：主题（色彩性格）× 明暗 × 字体覆盖。
//!
//! 换肤只改 `<html>` 上的 CSS 变量层：`data-theme` 选主题档、
//! `.dark` + `color-scheme` 选明暗、行内 `--yz-font-*` 覆盖字体。
//! 状态源与 React 版 `ui-kit/themeStore.ts` 保持一致。

use leptos::prelude::*;

use crate::features::settings::storage::{self, ColorMode, FontKind, FontPrefs};

struct ThemeMeta {
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    swatch: [&'static str; 3],
}

const THEMES: &[ThemeMeta] = &[
    ThemeMeta {
        id: "vscode-dark-modern",
        name: "VS Code Modern",
        desc: "亮 / 暗双档：白底极简与编辑器深灰底共用一套 token，由「夜间」或设置页切换",
        swatch: ["#ffffff", "#0078d4", "#1f1f1f"],
    },
    ThemeMeta {
        id: "xuanzhi",
        name: "宣纸",
        desc: "暖白纸底 · 深褐墨 · 靛青结构色；正文与标题走楷体，书卷气",
        swatch: ["#f8f6f1", "#32417b", "#372c21"],
    },
    ThemeMeta {
        id: "qingci",
        name: "青瓷",
        desc: "青瓷釉冷底 · 铁灰墨 · 青碧结构色；清冷安静，久看不累",
        swatch: ["#edf2f1", "#2e666b", "#31373a"],
    },
    ThemeMeta {
        id: "sujian",
        name: "素笺",
        desc: "冷白高对比 · 正文改无衬线（标题仍用宋体）；版面像一张干净的白纸",
        swatch: ["#fcfcfd", "#2c5896", "#181e25"],
    },
    ThemeMeta {
        id: "yehang",
        name: "夜航",
        desc: "深蓝黑 · 暖白字 · 琥珀强调；深夜写作专用，自带固定暗色",
        swatch: ["#11151d", "#efac39", "#f1ede4"],
    },
];

const MODES: &[(ColorMode, &str, &str)] = &[
    (ColorMode::Light, "亮色", "☀"),
    (ColorMode::Dark, "暗色", "☾"),
];

const PILL_CLASS: &str = "inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[12px] transition-colors";

fn pill_style(active: bool) -> &'static str {
    if active {
        "background: rgb(var(--glass-tint) / 0.6); border: 1px solid hsl(var(--ring) / 0.7); color: hsl(var(--ink)); cursor: pointer;"
    } else {
        "background: transparent; border: 0.5px solid hsl(var(--border) / 0.7); color: hsl(var(--ink)); cursor: pointer;"
    }
}

fn theme_card_style(active: bool) -> &'static str {
    if active {
        "background: rgb(var(--glass-tint) / 0.6); border: 1px solid hsl(var(--ring) / 0.8); cursor: pointer;"
    } else {
        "background: rgb(var(--glass-tint) / 0.3); border: 0.5px solid hsl(var(--border) / 0.7); cursor: pointer;"
    }
}

fn mode_disabled_style() -> &'static str {
    "background: transparent; border: 0.5px solid hsl(var(--border) / 0.7); color: hsl(var(--ink)); cursor: default; opacity: 0.35;"
}

#[component]
pub fn AppearancePanel() -> impl IntoView {
    let (initial_theme, initial_mode) = storage::read_theme();
    let initial_fonts = storage::read_fonts();
    let (theme, set_theme) = signal(initial_theme);
    let (mode, set_mode) = signal(initial_mode);
    let (fonts, set_fonts) = signal(initial_fonts);

    // 进入页面时同步应用存储值，避免首屏与已保存选择不一致。
    storage::apply_theme(&theme.get_untracked(), mode.get_untracked());
    storage::apply_fonts(&fonts.get_untracked());

    let choose_theme = move |id: &'static str| {
        let next_mode = if storage::theme_locked_dark(id) {
            ColorMode::Dark
        } else {
            mode.get_untracked()
        };
        set_theme.set(id.to_string());
        set_mode.set(next_mode);
        storage::apply_theme(id, next_mode);
        storage::write_theme(id, next_mode);
    };

    let choose_mode = move |next: ColorMode| {
        let current_theme = theme.get_untracked();
        if storage::theme_locked_dark(&current_theme) {
            return;
        }
        set_mode.set(next);
        storage::apply_theme(&current_theme, next);
        storage::write_theme(&current_theme, next);
    };

    let set_font = move |kind: FontKind, id: Option<&'static str>| {
        let mut next: FontPrefs = fonts.get_untracked();
        next.set(kind, id.map(str::to_string));
        set_fonts.set(next.clone());
        storage::apply_fonts(&next);
        storage::write_fonts(&next);
    };

    view! {
        <section class="nm-card p-6">
            <h2 class="nm-section-title">"主题"</h2>
            <p class="mb-4 text-[11px] leading-relaxed" style="color: hsl(var(--muted-foreground))">
                "换肤只改颜色与形态的变量层，组件代码不动 —— 所以所有页面与插件面板会一起换。"
            </p>

            <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {THEMES
                    .iter()
                    .map(|item| {
                        let id = item.id;
                        view! {
                            <button
                                type="button"
                                class="rounded-xl p-3 text-left transition-colors"
                                style=move || theme_card_style(theme.get() == id)
                                on:click=move |_| choose_theme(id)
                            >
                                <div class="mb-2.5 flex items-center gap-1.5">
                                    {item
                                        .swatch
                                        .iter()
                                        .map(|color| {
                                            view! {
                                                <span
                                                    class="rounded-md"
                                                    style=format!(
                                                        "width:26px;height:26px;background:{};border:0.5px solid hsl(var(--border) / 0.5)",
                                                        color,
                                                    )
                                                ></span>
                                            }
                                        })
                                        .collect_view()}
                                    {move || {
                                        (theme.get() == id)
                                            .then(|| {
                                                view! {
                                                    <span
                                                        class="ml-auto"
                                                        style="color: hsl(var(--primary))"
                                                    >
                                                        "✓"
                                                    </span>
                                                }
                                            })
                                    }}
                                </div>
                                <div
                                    class="mb-0.5 text-[12px] font-medium"
                                    style="color: hsl(var(--ink))"
                                >
                                    {item.name}
                                </div>
                                <div
                                    class="text-[10px] leading-snug"
                                    style="color: hsl(var(--muted-foreground))"
                                >
                                    {item.desc}
                                </div>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        </section>

        <section class="nm-card mt-6 p-6">
            <h2 class="nm-section-title">"明暗"</h2>
            <div class="flex items-center gap-2">
                {MODES
                    .iter()
                    .map(|(key, label, icon)| {
                        let key = *key;
                        view! {
                            <button
                                type="button"
                                class=PILL_CLASS
                                style=move || {
                                    let locked = storage::theme_locked_dark(&theme.get());
                                    if locked && mode.get() != key {
                                        mode_disabled_style()
                                    } else {
                                        pill_style(mode.get() == key)
                                    }
                                }
                                disabled=move || {
                                    storage::theme_locked_dark(&theme.get()) && mode.get() != key
                                }
                                on:click=move |_| choose_mode(key)
                            >
                                <span>{*icon}</span>
                                {*label}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <Show when=move || storage::theme_locked_dark(&theme.get())>
                <p class="mt-3 text-[10px]" style="color: hsl(var(--muted-foreground))">
                    "「夜航」自带固定明暗，切换明暗对它无效。"
                </p>
            </Show>
        </section>

        <section class="nm-card mt-6 p-6">
            <h2 class="nm-section-title">"字体"</h2>
            <p class="mb-4 text-[11px] leading-relaxed" style="color: hsl(var(--muted-foreground))">
                "每套主题自带一组字体搭配。留「跟随主题」即用该主题的搭配；单独指定则覆盖它，存本地、刷新不丢。"
            </p>

            <div class="space-y-4">
                {FontKind::ALL
                    .iter()
                    .map(|kind| {
                        let kind = *kind;
                        view! {
                            <div>
                                <div class="mb-1.5 flex items-baseline gap-2">
                                    <span
                                        class="text-[12px] font-medium"
                                        style="color: hsl(var(--ink))"
                                    >
                                        {kind.label()}
                                    </span>
                                    <span
                                        class="text-[10px]"
                                        style="color: hsl(var(--muted-foreground))"
                                    >
                                        {kind.hint()}
                                    </span>
                                </div>
                                <div class="flex flex-wrap items-center gap-2">
                                    <button
                                        type="button"
                                        class=PILL_CLASS
                                        style=move || pill_style(fonts.get().get(kind).is_none())
                                        on:click=move |_| set_font(kind, None)
                                    >
                                        "跟随主题"
                                    </button>
                                    {storage::fonts_for(kind)
                                        .map(|option| {
                                            let option_id = option.id;
                                            let stack = option.stack;
                                            view! {
                                                <button
                                                    type="button"
                                                    class=PILL_CLASS
                                                    style=move || {
                                                        format!(
                                                            "{}font-family: {}; padding: 6px 12px; border-radius: var(--r-sm); font-size: 12px;",
                                                            pill_style(
                                                                fonts
                                                                    .get()
                                                                    .get(kind)
                                                                    .map(|id| id.as_str() == option_id)
                                                                    .unwrap_or(false),
                                                            ),
                                                            stack,
                                                        )
                                                    }
                                                    on:click=move |_| set_font(kind, Some(option_id))
                                                >
                                                    {option.label}
                                                </button>
                                            }
                                        })
                                        .collect_view()}
                                </div>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>

             <p class="mt-4 text-[10px] leading-snug" style="color: hsl(var(--muted-foreground))">
                "字体取自系统已装字体，不加载任何网络字体（离线可用）。若字形缺失，会沿字体栈自动回退。"
            </p>
        </section>

        <crate::features::appearance::WallpaperSection/>
        <crate::features::appearance::SoundSection/>
    }
}
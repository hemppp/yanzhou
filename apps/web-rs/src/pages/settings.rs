//! 设置页（对应 `apps/web/src/pages/SettingsPage.tsx`）。
//!
//! 分区：通用 / 外观 / AI 设置 / 插件 / 更新。
//! 各分区实现拆在 `crate::features::settings::*`：
//! - `general.rs`    每日目标、自动保存间隔、快捷键
//! - `appearance.rs` 主题 / 明暗 / 字体
//! - `ai.rs`         `/ai/config` 与 `/ai/config/test`
//! - `plugins.rs`    `/plugin-manager`（sidecar 代理，503 可见）
//! - `update.rs`     桌面更新能力探测（浏览器模式提示）
//!
//! 桌面端布局保持左侧栏目导航 + 右侧内容；窄屏（< md）改上下堆叠。

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use leptos_router::NavigateOptions;

use crate::components::Icon;
use crate::features::settings::ai::AiSettingsPanel;
use crate::features::settings::appearance::AppearancePanel;
use crate::features::settings::general::GeneralPanel;
use crate::features::settings::plugins::PluginsPanel;
use crate::features::settings::security::SecurityPanel;
use crate::features::settings::update::UpdatePanel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    General,
    Appearance,
    Ai,
    Security,
    Plugins,
    Update,
}

const NAV: &[(Section, &str, &str)] = &[
    (Section::General, "通用", "目标 · 自动保存 · 快捷键"),
    (Section::Appearance, "外观", "主题 · 明暗 · 字体"),
    (Section::Ai, "AI 设置", "模型与写作助手参数"),
    (Section::Security, "安全", "本地加密存储"),
    (Section::Plugins, "插件", "列表 · 开关 · 依赖"),
    (Section::Update, "更新", "应用与插件更新"),
];

#[component]
pub fn Settings() -> impl IntoView {
    // 插件注册表由应用根统一创建并登记（见 `app::App`），这里不再重复注册：
    // 在页面 owner 里注册的回调会随页面卸载而失效。
    let (section, set_section) = signal(Section::General);
    // 设置页首屏是「通用」（纯本地项、不拉接口），AI / 插件两个分区
    // 切过去才发请求。挂载后立刻预取这两条，切换分区不再出现 Spinner。
    crate::services::cache::prefetch_settings();

    // 返回上一页（对齐旧版 SettingsPage.handleBack：优先浏览器历史后退，
    // 但 SPA 内部跳转不会留下 referrer，所以先读进入设置页时记录下来的来源路径）。
    let navigate = use_navigate();
    let on_back = move |_| {
        if let Some(path) = crate::features::settings::take_settings_return_path() {
            navigate(&path, NavigateOptions::default());
            return;
        }
        if let Some(path) = crate::features::settings::same_origin_referrer_path() {
            navigate(&path, NavigateOptions::default());
            return;
        }
        if let Some(window) = web_sys::window() {
            if let Ok(history) = window.history() {
                if history.length().unwrap_or(0) > 2 {
                    let _ = history.back();
                    return;
                }
            }
        }
        navigate("/bookshelf", NavigateOptions::default());
    };

    view! {
        <div class="settings-page h-full overflow-y-auto">
            <div class="mx-auto max-w-5xl px-4 py-8 sm:px-8">
                <div class="mb-6 flex items-center gap-3">
                    <button
                        type="button"
                        class="nm-btn-apple-icon-sm"
                        title="返回"
                        aria-label="返回"
                        on:click=on_back
                    >
                        "←"
                    </button>
                    <h1
                        class="font-serif"
                        style="font-size: 1.375rem; font-weight: 600; color: hsl(var(--foreground)); letter-spacing: 0.06em"
                    >
                        "设置"
                    </h1>
                </div>

                <div class="flex flex-col gap-6 md:flex-row">
                    <nav class="w-full shrink-0 space-y-1 md:w-44">
                        {NAV
                            .iter()
                            .map(|(id, label, desc)| {
                                view! {
                                    <NavButton
                                        section=*id
                                        label=*label
                                        desc=*desc
                                        current=section
                                        set=set_section
                                    />
                                }
                            })
                            .collect_view()}
                    </nav>

                    <div class="min-w-0 flex-1 space-y-6">
                        {move || match section.get() {
                            Section::General => view! {
                                <div class="space-y-6">
                                    <GeneralPanel/>
                                    <PluginSettingsSections category="general"/>
                                </div>
                            }.into_any(),
                            Section::Appearance => view! {
                                <div class="space-y-6">
                                    <AppearancePanel/>
                                    <PluginSettingsSections category="appearance"/>
                                </div>
                            }.into_any(),
                            Section::Ai => view! {
                                <div class="space-y-6">
                                    <AiSettingsPanel/>
                                    <PluginSettingsSections category="ai"/>
                                </div>
                            }.into_any(),
                            Section::Security => view! { <SecurityPanel/> }.into_any(),
                            Section::Plugins => {
                                view! {
                                    <section class="nm-card p-6">
                                        <h2 class="nm-section-title flex items-center gap-2">
                                            <Icon name="plug" size=16/>
                                            "插件管理"
                                        </h2>
                                        <p
                                            class="mb-5 text-sm"
                                            style="color: hsl(var(--ink-light) / 0.65)"
                                        >
                                            "查看已挂载插件、运行时开关（禁用状态持久化）、检查全局互相依赖。插件主功能界面在工作台面板栏打开。"
                                        </p>
                                        <PluginsPanel/>
                                    </section>
                                }
                                    .into_any()
                            }
                            Section::Update => view! { <UpdatePanel/> }.into_any(),
                        }}
                    </div>
                </div>
            </div>
        </div>
    }
}

#[component]
fn NavButton(
    section: Section,
    label: &'static str,
    desc: &'static str,
    current: ReadSignal<Section>,
    set: WriteSignal<Section>,
) -> impl IntoView {
    view! {
        <button
            class=move || {
                if current.get() == section {
                    "sx-nav-item is-active w-full px-3 py-2.5 text-left transition-colors"
                } else {
                    "sx-nav-item w-full px-3 py-2.5 text-left transition-colors"
                }
            }
            on:click=move |_| set.set(section)
        >
            <div
                class="flex items-center gap-2 text-sm font-medium"
                style=move || {
                    if current.get() == section {
                        "color: hsl(var(--foreground))"
                    } else {
                        "color: hsl(var(--muted-foreground))"
                    }
                }
            >
                {label}
            </div>
            <div
                class="mt-0.5 truncate pl-[23px] text-xs"
                title=desc
                style="color: hsl(var(--muted-foreground) / 0.8)"
            >
                {desc}
            </div>
        </button>
    }
}

/// 插件注册的设置区块（对应 React 版 `PluginSettingsSections`）。
///
/// 按 `category` 过滤，与内置面板放在同一分区；没有注册区块时什么都不渲染。
#[component]
fn PluginSettingsSections(category: &'static str) -> impl IntoView {
    let registry = crate::features::plugins::use_plugin_registry();
    let sections = registry.settings_sections();
    let filtered: Vec<_> = sections
        .into_iter()
        .filter(|section| section.category.as_deref() == Some(category))
        .collect();

    view! {
        {filtered
            .into_iter()
            .map(|section| {
                let render = section.render.clone();
                view! {
                    <section class="nm-card p-6">
                        <h2 class="nm-section-title flex items-center gap-2">{section.title}</h2>
                        {section.description.map(|desc| view! {
                            <p class="mb-4 text-sm" style="color: hsl(var(--ink-light) / 0.65)">{desc}</p>
                        })}
                        {render.run(())}
                    </section>
                }
            })
            .collect_view()}
    }
}

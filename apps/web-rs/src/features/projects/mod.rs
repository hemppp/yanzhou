//! 书架页（对应 `apps/web/src/pages/BookshelfPage.tsx`）。
//!
//! 迁移范围：项目列表、搜索、排序、程序化封面、章节计数、新建/编辑/删除、
//! 加载/空态/错误与操作进行中状态。
//!
//! 样式说明：`bs-*` / `nm-book-grid` 等 class 在 React 版里是页面内联
//! `<style>`（不是 Tailwind 编译产物），因此这里原样带上同一段样式；
//! 其余 Tailwind class 都是旧源码用过的，`dist/assets/app.css` 已有对应规则。

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use leptos_router::NavigateOptions;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::components::{ErrorBanner, Icon};
use crate::models::Project;
use crate::services::{set_current_project_id, ApiError};

use self::api::{create_project, delete_project, load_shelf, update_project, ProjectInput, ShelfData};

pub mod api;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortBy {
    UpdatedAt,
    CreatedAt,
    Name,
    WordCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    fn toggled(self) -> Self {
        match self {
            SortOrder::Asc => SortOrder::Desc,
            SortOrder::Desc => SortOrder::Asc,
        }
    }
}

const SORT_OPTIONS: [(SortBy, &str); 4] = [
    (SortBy::UpdatedAt, "最近更新"),
    (SortBy::CreatedAt, "创建时间"),
    (SortBy::Name, "名称"),
    (SortBy::WordCount, "字数"),
];

#[component]
pub fn ProjectsPage() -> impl IntoView {
    let navigate = use_navigate();

    // 从设置 / 命令面板点「书架导览」跳过来时，落地后再播放（不在本页时不处理）。
    {
        let start = wasm_bindgen::closure::Closure::once(|| {
            crate::features::tour::resume_pending();
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                start.as_ref().unchecked_ref(),
                400,
            );
        }
        start.forget();
    }

    // 刷新计数器：增删改后 +1，列表随之重新拉取。
    let refresh = RwSignal::new(0u32);
    let data = LocalResource::new(move || {
        let _ = refresh.get();
        async move { load_shelf().await }
    });

    // 书库切换（手写台 / AI 自动写作），与 React 版同名 localStorage 键。
    let library = RwSignal::new(read_stored_library());
    let search = RwSignal::new(String::new());
    // 窄屏折叠态：搜索框收成一个放大镜按钮，点开才展开输入框。
    // 宽屏（>720px）由 CSS 强制显示输入框，这个状态不起作用。
    let search_open = RwSignal::new(false);
    let search_input = NodeRef::<leptos::html::Input>::new();
    // 展开后自动聚焦，省掉用户再点一次。
    Effect::new(move |_| {
        if search_open.get() {
            if let Some(input) = search_input.get() {
                let _ = input.focus();
            }
        }
    });
    let sort_by = RwSignal::new(SortBy::UpdatedAt);
    let sort_order = RwSignal::new(SortOrder::Desc);

    // 新建/编辑弹窗。
    let modal_open = RwSignal::new(false);
    let editing_id = RwSignal::new(None::<String>);
    let f_name = RwSignal::new(String::new());
    let f_pen = RwSignal::new(String::new());
    let f_desc = RwSignal::new(String::new());
    let f_genre = RwSignal::new(String::new());
    let f_target = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let form_error = RwSignal::new(None::<String>);

    // 删除进行中 / 列表级错误。
    let deleting = RwSignal::new(None::<String>);
    let page_error = RwSignal::new(None::<String>);

    let open_create = move |_: web_sys::MouseEvent| {
        editing_id.set(None);
        f_name.set(String::new());
        f_pen.set(String::new());
        f_desc.set(String::new());
        f_genre.set(String::new());
        f_target.set(String::new());
        form_error.set(None);
        modal_open.set(true);
    };

    view! {
        <div class="relative min-h-screen overflow-x-hidden bg-background text-foreground">
            <div class="relative z-10 flex flex-col min-h-screen">
                <header class="sticky top-0 z-20 bs-topbar">
                    <div class="bs-topbar-inner">
                        <div class="bs-brand">
                            <h1
                                class="select-none"
                                style="font-family:var(--yz-font-display);font-size:clamp(20px,2.4vw,26px);font-weight:700;color:hsl(var(--foreground));letter-spacing:0.12em;line-height:1;margin:0;"
                            >
                                <span style="opacity:0.9">"砚"</span>
                                <span style="color:hsl(var(--primary))">"舟"</span>
                            </h1>
                            <span class="bs-brand-tag">"墨香书阁"</span>
                        </div>

                        // 书库切换：顶栏三列网格的中间列（视觉居中，不再绝对定位）。
                        // 窄屏展开搜索框时临时隐藏，避免浮层压住切换控件。
                        <div
                            class=move || {
                                if search_open.get() {
                                    "bs-library is-search-open"
                                } else {
                                    "bs-library"
                                }
                            }
                            role="group"
                            aria-label="书库切换"
                        >
                            {[("manual", "手写台"), ("auto", "AI 自动写作")]
                                .into_iter()
                                .map(|(value, label)| {
                                    view! {
                                        <button
                                            type="button"
                                            aria-pressed=move || (library.get() == value).to_string()
                                            class=move || {
                                                if library.get() == value {
                                                    "bs-library-btn is-active"
                                                } else {
                                                    "bs-library-btn"
                                                }
                                            }
                                            on:click=move |_| {
                                                library.set(value);
                                                write_stored_library(value);
                                            }
                                        >
                                            {label}
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>

                        <div class="bs-topbar-actions">
                            // 窄屏折叠态按钮：点开后展开搜索框（宽屏由 CSS 隐藏）。
                            <button
                                type="button"
                                class="bs-icon-btn bs-search-toggle"
                                aria-label="搜索作品"
                                title="搜索作品"
                                aria-controls="bs-search-input"
                                aria-expanded=move || search_open.get().to_string()
                                on:click=move |_| search_open.set(true)
                            >
                                <svg
                                    width="14"
                                    height="14"
                                    viewBox="0 0 24 24"
                                    fill="none"
                                    stroke="currentColor"
                                    stroke-width="2"
                                >
                                    <circle cx="11" cy="11" r="7"></circle>
                                    <path d="m20 20-3.5-3.5"></path>
                                </svg>
                            </button>

                            <div
                                id="bs-search"
                                class=move || {
                                    if search_open.get() {
                                        "bs-search is-open"
                                    } else {
                                        "bs-search"
                                    }
                                }
                            >
                                <svg
                                    width="14"
                                    height="14"
                                    viewBox="0 0 24 24"
                                    fill="none"
                                    stroke="currentColor"
                                    stroke-width="2"
                                    style="color:hsl(var(--muted-foreground));flex-shrink:0;"
                                >
                                    <circle cx="11" cy="11" r="7"></circle>
                                    <path d="m20 20-3.5-3.5"></path>
                                </svg>
                                <input
                                    type="text"
                                    id="bs-search-input"
                                    placeholder="搜索作品…"
                                    class="bs-search-input"
                                    aria-label="搜索作品"
                                    node_ref=search_input
                                    prop:value=move || search.get()
                                    on:input=move |ev| search.set(event_target_value(&ev))
                                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                                        if ev.key() == "Escape" {
                                            ev.prevent_default();
                                            search_open.set(false);
                                        }
                                    }
                                    on:focusout=move |_| {
                                        // 失焦且没输入内容 → 收回到图标态。
                                        if search.get_untracked().is_empty() {
                                            search_open.set(false);
                                        }
                                    }
                                />
                                <Show when=move || !search.get().is_empty()>
                                    <button
                                        type="button"
                                        class="bs-search-clear"
                                        aria-label="清除搜索"
                                        on:click=move |_| search.set(String::new())
                                    >
                                        "×"
                                    </button>
                                </Show>
                            </div>

                            <a
                                class="bs-icon-btn"
                                href="https://github.com/hemppp/yanzhou"
                                target="_blank"
                                rel="noopener noreferrer"
                                aria-label="GitHub 仓库"
                                title="GitHub 仓库"
                                style="text-decoration:none;"
                            >
                                <Icon name="github" size=16/>
                            </a>
                            <a
                                class="bs-icon-btn"
                                href="/settings"
                                aria-label="设置"
                                title="设置"
                                style="text-decoration:none;"
                                on:mouseenter=move |_| crate::services::cache::prefetch_settings()
                                on:pointerdown=move |_| crate::services::cache::prefetch_settings()
                                on:click=move |_| crate::features::settings::remember_settings_return_path()
                            >
                                <Icon name="settings" size=16/>
                            </a>
                            <button
                                type="button"
                                class="nm-btn-apple-primary"
                                style="height:34px;white-space:nowrap;flex-shrink:0;"
                                on:click=open_create
                            >
                                "＋ 新建"
                            </button>
                        </div>
                    </div>
                </header>

                <main class="bs-main">
                    // AI 自动写作库：与 React 版一致，整块未上线（不给列表/新建）。
                    <Show when=move || library.get() == "auto">
                        <div class="bs-empty bs-unavailable" role="status" aria-label="模块还未上线">
                            <div class="bs-empty-icon">
                                <Icon name="construction" size=26/>
                            </div>
                            <h2 class="bs-empty-title">"模块还未上线"</h2>
                            <p class="bs-empty-desc">
                                "AI 自动写作还在做，上线后这里会出现它自己的书库。"
                            </p>
                        </div>
                    </Show>
                    <Show when=move || page_error.get().is_some()>
                        <div
                            class="rounded-lg border border-destructive/40 bg-destructive/10 px-4 py-3 text-sm text-destructive"
                            style="margin-bottom:var(--space-5);"
                        >
                            {move || page_error.get().unwrap_or_default()}
                        </div>
                    </Show>

                    <div
                        style=move || if library.get() == "auto" { "display:none" } else { "" }
                    >
                    <ShelfOverview shelf=data/>
                    <div class="bs-toolbar">
                        <span class="bs-count">
                            {move || match data.get() {
                                None => "正在整理书架…".to_string(),
                                Some(Err(_)) => "书架加载失败".to_string(),
                                Some(Ok(shelf)) => format!(
                                    "共 {} 部作品",
                                    filtered_projects(
                                        &shelf,
                                        &search.get(),
                                        sort_by.get(),
                                        sort_order.get(),
                                        library.get(),
                                    )
                                    .len(),
                                ),
                            }}
                        </span>

                        <div class="bs-sort" role="group" aria-label="排序方式">
                            {SORT_OPTIONS
                                .into_iter()
                                .map(|(value, label)| {
                                    view! {
                                        <button
                                            type="button"
                                            class=move || {
                                                if sort_by.get() == value {
                                                    "bs-sort-btn is-active"
                                                } else {
                                                    "bs-sort-btn"
                                                }
                                            }
                                            aria-pressed=move || sort_by.get() == value
                                            on:click=move |_| sort_by.set(value)
                                        >
                                            {label}
                                        </button>
                                    }
                                })
                                .collect_view()}
                            <span class="bs-sort-sep" aria-hidden="true"></span>
                            <button
                                type="button"
                                class="bs-sort-btn bs-sort-order"
                                on:click=move |_| sort_order.update(|order| *order = order.toggled())
                                aria-label=move || {
                                    if sort_order.get() == SortOrder::Desc {
                                        "当前降序，点击切换为升序"
                                    } else {
                                        "当前升序，点击切换为降序"
                                    }
                                }
                                title=move || {
                                    if sort_order.get() == SortOrder::Desc { "降序" } else { "升序" }
                                }
                            >
                                {move || {
                                    if sort_order.get() == SortOrder::Desc { "↓" } else { "↑" }
                                }}
                            </button>
                        </div>
                    </div>

                    {move || match data.get() {
                        None => {
                            view! {
                                <div class="nm-book-grid" aria-hidden="true">
                                    {(0..5)
                                        .map(|_| view! { <div class="bs-skeleton"></div> })
                                        .collect_view()}
                                </div>
                            }
                                .into_any()
                        }
                        Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                        Some(Ok(shelf)) => {
                            let list = filtered_projects(
                                &shelf,
                                &search.get(),
                                sort_by.get(),
                                sort_order.get(),
                                library.get(),
                            );
                            if list.is_empty() {
                                let has_search = !search.get().trim().is_empty();
                                let search_text = search.get().trim().to_string();
                                let title = if has_search { "没有找到作品" } else { "书架还是空的" };
                                let desc = if has_search {
                                    format!("没有名称、笔名或流派匹配「{search_text}」的作品")
                                } else {
                                    "新建一部作品，开始你的第一段故事".to_string()
                                };
                                // 装饰环只给「真空书架」用：搜索无结果时保持克制。
                                let empty_class = if has_search {
                                    "bs-empty"
                                } else {
                                    "bs-empty bs-empty-rich"
                                };
                                view! {
                                    <div class=empty_class>
                                        {(!has_search).then(|| view! {
                                            // 淡墨晕开的装饰环：让空书架也有「纸面」的观感。
                                            <div class="bs-empty-ink" aria-hidden="true">
                                                <span class="bs-empty-ink-ring"></span>
                                                <span class="bs-empty-ink-ring bs-empty-ink-ring-2"></span>
                                            </div>
                                        })}
                                        <div class="bs-empty-icon">
                                            <svg
                                                width="26"
                                                height="26"
                                                viewBox="0 0 24 24"
                                                fill="none"
                                                stroke="currentColor"
                                                stroke-width="1.5"
                                                stroke-linecap="round"
                                                stroke-linejoin="round"
                                            >
                                                <path d="M2 4h6a4 4 0 0 1 4 4v12a3 3 0 0 0-3-3H2z"></path>
                                                <path d="M22 4h-6a4 4 0 0 0-4 4v12a3 3 0 0 1 3-3h7z"></path>
                                            </svg>
                                        </div>
                                        <h2 class="bs-empty-title">{title}</h2>
                                        <p class="bs-empty-desc">{desc}</p>
                                        <Show when=move || !has_search>
                                            <div class="bs-empty-actions">
                                                <button
                                                    type="button"
                                                    class="nm-btn-apple-primary"
                                                    style="height:36px;"
                                                    on:click=open_create
                                                >
                                                    "＋ 新建作品"
                                                </button>
                                            </div>
                                            // 三步上手提示：不占空间，但让新用户知道从哪儿开始。
                                            <ol class="bs-empty-steps">
                                                <li><b>"1"</b>" 新建作品，填书名与目标字数"</li>
                                                <li><b>"2"</b>" 进创作台，左侧「章节」新建第一章"</li>
                                                <li><b>"3"</b>" 选中文字可加粗、高亮、写批注；右上「专注」进入沉浸写作"</li>
                                            </ol>
                                        </Show>
                                    </div>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <div class="nm-book-grid">
                                        {list
                                            .into_iter()
                                            .map(|project| {
                                                let chapter_count = shelf
                                                    .chapter_counts
                                                    .get(&project.id)
                                                    .copied()
                                                    .unwrap_or(0);
                                                book_card(
                                                    project,
                                                    chapter_count,
                                                    navigate.clone(),
                                                    modal_open,
                                                    editing_id,
                                                    f_name,
                                                    f_pen,
                                                    f_desc,
                                                    f_genre,
                                                    f_target,
                                                    form_error,
                                                    deleting,
                                                    refresh,
                                                    page_error,
                                                )
                                            })
                                            .collect_view()}
                                    </div>
                                }
                                    .into_any()
                            }
                        }
                    }}
                    </div>
                </main>

                <footer class="bs-footer">
                    <span>"© 2026 砚舟"</span>
                </footer>
            </div>

            <Show when=move || modal_open.get()>
                {book_modal(
                    modal_open,
                    editing_id,
                    f_name,
                    f_pen,
                    f_desc,
                    f_genre,
                    f_target,
                    saving,
                    form_error,
                    refresh,
                )}
            </Show>

            <style>{BOOKSHELF_CSS}</style>
        </div>
    }
}

// ---------------------------------------------------------------------------
// 全库概览条：作品数 / 总字数 / 今日字数 / 连续写作 + 最近 7 天迷你柱状图
// ---------------------------------------------------------------------------

/// 书架顶部的数据概览。全部来自已有数据源：
/// 作品数与总字数取自 `ShelfData`；今日字数与历史取自本地 `novelmuse:stats`
/// （自动保存时按增量累加）；连续天数按项目 `updatedAt` 去重后向前数。
#[component]
fn ShelfOverview(shelf: LocalResource<Result<ShelfData, ApiError>>) -> impl IntoView {
    // 概览数据在书架挂载时读一次即可：今日字数在编辑器里累加，回到书架时
    // 组件重新挂载、自然读到最新值。不做 window 监听 —— 每次挂载注册一个
    // 只能 forget 的闭包会泄漏，而跨页同步本来就不需要它。
    let stats = Signal::derive(move || {
        let Some(Ok(data)) = shelf.get() else {
            return None;
        };
        let manual: Vec<&Project> = data
            .projects
            .iter()
            .filter(|p| (p.mode.as_deref().unwrap_or("manual")) == "manual")
            .collect();
        let books = manual.len();
        let total_words: i64 = manual.iter().map(|p| p.current_word_count).sum();
        let chapters: u32 = manual
            .iter()
            .map(|p| data.chapter_counts.get(&p.id).copied().unwrap_or(0))
            .sum();
        let today = crate::features::settings::storage::load_today_words();
        let goal = crate::features::settings::storage::load_daily_goal();
        let streak = streak_days(&manual);
        let week = crate::features::settings::storage::recent_daily_words(7);
        Some((books, total_words, chapters, today, goal, streak, week))
    });

    view! {
        <Show when=move || stats.get().is_some()>
            {move || {
                let (books, total_words, chapters, today, goal, streak, week) =
                    stats.get().unwrap_or_default();
                let progress = if goal > 0 {
                    ((today as f64 / goal as f64) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                let week_max = week.iter().map(|(_, w)| *w).max().unwrap_or(0).max(1);
                view! {
                    <section class="bs-overview" aria-label="全库概览">
                        <div class="bs-ov-stat">
                            <span class="bs-ov-value">{books}</span>
                            <span class="bs-ov-label">"部作品"</span>
                        </div>
                        <div class="bs-ov-stat">
                            <span class="bs-ov-value">{format_overview_words(total_words)}</span>
                            <span class="bs-ov-label">"总字数"</span>
                        </div>
                        <div class="bs-ov-stat">
                            <span class="bs-ov-value">{chapters}</span>
                            <span class="bs-ov-label">"章"</span>
                        </div>
                        <div class="bs-ov-stat">
                            <span class="bs-ov-value">{streak}</span>
                            <span class="bs-ov-label">"天连续"</span>
                        </div>

                        // 今日目标：环形进度 + 数字（圆环按真实周长 2πr≈94.25 计算）。
                        <div class="bs-ov-goal">
                            <svg class="bs-ov-ring" viewBox="0 0 36 36" aria-hidden="true">
                                <circle class="bs-ov-ring-bg" cx="18" cy="18" r="15"></circle>
                                <circle
                                    class="bs-ov-ring-fg"
                                    cx="18"
                                    cy="18"
                                    r="15"
                                    stroke-dasharray=format!("{:.2} 94.25", progress / 100.0 * 94.25)
                                    style={if progress > 0.0 { "" } else { "opacity:0" }}
                                ></circle>
                            </svg>
                            <div class="bs-ov-goal-text">
                                <span class="bs-ov-goal-now">
                                    {format!("{today} / {goal} 字")}
                                </span>
                                <span class="bs-ov-label">
                                    {if goal > 0 {
                                        format!("今日目标 · {}%", progress.round() as i64)
                                    } else {
                                        "今日目标".to_string()
                                    }}
                                </span>
                            </div>
                        </div>

                        // 最近 7 天迷你柱状图（今天在右侧，高亮显示并标注星期）。
                        <div class="bs-ov-week" role="img" aria-label="最近 7 天每日字数">
                            <span class="bs-ov-week-title">"近 7 天"</span>
                            {week
                                .iter()
                                .enumerate()
                                .map(|(index, (date, words))| {
                                    let height = (*words as f64 / week_max as f64 * 100.0).max(4.0);
                                    let is_today = index + 1 == week.len();
                                    let label = weekday_label(date);
                                    let title = if is_today {
                                        format!("{date}（今天）：{words} 字")
                                    } else {
                                        format!("{date}：{words} 字")
                                    };
                                    view! {
                                        <div
                                            class=if is_today {
                                                "bs-ov-bar-wrap is-today"
                                            } else {
                                                "bs-ov-bar-wrap"
                                            }
                                            title=title
                                        >
                                            <div
                                                class="bs-ov-bar"
                                                style=format!("height:{height:.0}%")
                                            ></div>
                                            <span class="bs-ov-bar-label">{label}</span>
                                        </div>
                                    }
                                })
                                .collect_view()}
                        </div>
                    </section>
                }
            }}
        </Show>
    }
}

/// 连续写作天数：按项目 `updatedAt` 的日期去重，从今天或昨天起向前连续计数。
/// 与 `features::stats::achievements::consecutive_days` 同口径，只是数据源换成项目。
fn streak_days(projects: &[&Project]) -> i64 {
    let mut dates: Vec<String> = projects
        .iter()
        .filter(|p| p.updated_at > 0)
        .map(|p| {
            js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(p.updated_at as f64))
                .to_iso_string()
                .as_string()
                .and_then(|s| s.split('T').next().map(str::to_string))
                .unwrap_or_default()
        })
        .filter(|d| !d.is_empty())
        .collect();
    dates.sort();
    dates.dedup();
    dates.reverse();
    let Some(latest) = dates.first() else {
        return 0;
    };

    let iso = |d: &js_sys::Date| {
        d.to_iso_string()
            .as_string()
            .and_then(|s| s.split('T').next().map(str::to_string))
            .unwrap_or_default()
    };
    let today = js_sys::Date::new_0();
    let yesterday = js_sys::Date::new_0();
    yesterday.set_date(yesterday.get_date() - 1);
    if latest != &iso(&today) && latest != &iso(&yesterday) {
        return 0;
    }
    let mut streak = 0i64;
    // JS Date 的方法走 &self（内部可变），不需要 `mut`。
    let cursor = today;
    for date in &dates {
        if &iso(&cursor) == date {
            streak += 1;
            cursor.set_date(cursor.get_date() - 1);
        } else {
            break;
        }
    }
    streak
}

/// 概览里的字数：万以上用「x.x 万」，否则原样。
/// `YYYY-MM-DD` → 星期单字（日 / 一 … 六）。用纯日期算法，避免时区把日期挪一天。
fn weekday_label(date: &str) -> &'static str {
    let mut parts = date.split('-');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return "";
    };
    let (Ok(y), Ok(m), Ok(d)) = (y.parse::<i64>(), m.parse::<i64>(), d.parse::<i64>()) else {
        return "";
    };
    // Howard Hinnant 的 days_from_civil：1970-01-01 是星期四（周日=0 时索引 4）。
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let weekday = (days + 4).rem_euclid(7) as usize;
    ["日", "一", "二", "三", "四", "五", "六"][weekday]
}

fn format_overview_words(count: i64) -> String {
    if count >= 10_000 {
        format!("{:.1}万", count as f64 / 10_000.0)
    } else {
        count.to_string()
    }
}

/// 过滤 + 排序。返回克隆后的项目，供视图直接消费。
fn filtered_projects(
    shelf: &ShelfData,
    search: &str,
    sort_by: SortBy,
    sort_order: SortOrder,
    library: &str,
) -> Vec<Project> {
    let needle = search.trim().to_lowercase();
    let mut list: Vec<Project> = shelf
        .projects
        .iter()
        // 与 React 版一致：先按书库（project.mode）过滤，再做搜索。
        .filter(|project| (project.mode.as_deref().unwrap_or("manual")) == library)
        .filter(|project| {
            if needle.is_empty() {
                return true;
            }
            project.name.to_lowercase().contains(&needle)
                || project
                    .pen_name
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&needle)
                || project
                    .genre
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&needle)
        })
        .cloned()
        .collect();

    match sort_by {
        // 与 React `a.name.localeCompare(b.name)` 一致：走浏览器默认 locale。
        SortBy::Name => list.sort_by(|a, b| {
            let name = js_sys::JsString::from(a.name.as_str());
            name.locale_compare(&b.name, &js_sys::Array::new(), &js_sys::Object::new())
                .cmp(&0)
        }),
        SortBy::CreatedAt => list.sort_by_key(|project| project.created_at),
        SortBy::WordCount => list.sort_by_key(|project| project.current_word_count),
        SortBy::UpdatedAt => list.sort_by_key(|project| project.updated_at),
    }
    if sort_order == SortOrder::Desc {
        list.reverse();
    }
    list
}

fn start_delete(
    project: Project,
    deleting: RwSignal<Option<String>>,
    refresh: RwSignal<u32>,
    page_error: RwSignal<Option<String>>,
) {
    let message = format!(
        "确定要删除「{}」吗？所有章节数据将永久丢失。",
        project.name
    );
    let confirmed = web_sys::window()
        .and_then(|window| window.confirm_with_message(&message).ok())
        .unwrap_or(false);
    if !confirmed {
        return;
    }

    let id = project.id.clone();
    deleting.set(Some(id.clone()));
    page_error.set(None);
    spawn_local(async move {
        match delete_project(&id).await {
            Ok(()) => refresh.update(|count| *count += 1),
            // 404：项目后端已不存在，视为删除成功（与 React 版一致）。
            Err(err) if err.status == 404 => refresh.update(|count| *count += 1),
            Err(err) => page_error.set(Some(format!("删除失败，请稍后重试：{}", err.message))),
        }
        deleting.set(None);
    });
}

// ---------------------------------------------------------------------------
// 新建 / 编辑弹窗
// ---------------------------------------------------------------------------

fn book_modal(
    modal_open: RwSignal<bool>,
    editing_id: RwSignal<Option<String>>,
    f_name: RwSignal<String>,
    f_pen: RwSignal<String>,
    f_desc: RwSignal<String>,
    f_genre: RwSignal<String>,
    f_target: RwSignal<String>,
    saving: RwSignal<bool>,
    form_error: RwSignal<Option<String>>,
    refresh: RwSignal<u32>,
) -> impl IntoView {
    let close = move || {
        if saving.get_untracked() {
            return;
        }
        modal_open.set(false);
        editing_id.set(None);
        form_error.set(None);
    };

    let submit = move |_| {
        if saving.get_untracked() {
            return;
        }
        let name = f_name.get_untracked().trim().to_string();
        if name.is_empty() {
            form_error.set(Some("请输入书名".to_string()));
            return;
        }
        let pen_name = f_pen.get_untracked().trim().to_string();
        let description = f_desc.get_untracked().trim().to_string();
        let genre = f_genre.get_untracked().trim().to_string();
        let target_word_count = f_target.get_untracked().trim().parse::<i64>().ok();
        let editing = editing_id.get_untracked();
        let is_edit = editing.is_some();

        saving.set(true);
        form_error.set(None);

        spawn_local(async move {
            let input = ProjectInput {
                name,
                pen_name: Some(pen_name),
                description: Some(description),
                genre: if genre.is_empty() { None } else { Some(genre) },
                target_word_count,
            };
            let result = match editing {
                Some(id) => update_project(&id, &input).await,
                None => create_project(&input).await,
            };
            match result {
                Ok(_) => {
                    modal_open.set(false);
                    editing_id.set(None);
                    refresh.update(|count| *count += 1);
                }
                Err(err) => form_error.set(Some(format!(
                    "{}失败，请稍后重试：{}",
                    if is_edit { "保存" } else { "创建" },
                    err.message,
                ))),
            }
            saving.set(false);
        });
    };

    view! {
        <div
            style="position:fixed;inset:0;z-index:50;display:flex;align-items:center;justify-content:center;background:hsl(var(--glass-shadow) / 0.32);backdrop-filter:blur(16px) saturate(120%);-webkit-backdrop-filter:blur(16px) saturate(120%);"
            on:click=move |ev| {
                // 与 React 版一致：点背景（而不是卡片本身）才关闭。
                let target = ev.target().map(wasm_bindgen::JsValue::from);
                let current = ev.current_target().map(wasm_bindgen::JsValue::from);
                if let (Some(target), Some(current)) = (target, current) {
                    if js_sys::Object::is(&target, &current) {
                        close();
                    }
                }
            }
        >
            <div
                class="glass-modal"
                style="width:100%;max-width:440px;max-height:min(88vh,780px);display:flex;flex-direction:column;border-radius:var(--r-lg);font-family:var(--yz-font-ui);overflow:hidden;background:rgb(var(--glass-tint) / var(--glass-modal-bg, 0.92));border:0.5px solid rgb(var(--glass-highlight) / 0.3);box-shadow:0 24px 64px hsl(var(--glass-shadow) / 0.18),0 8px 24px hsl(var(--glass-shadow) / 0.08),inset 0 1px 0 rgb(var(--glass-highlight) / 0.8);"
            >
                <div style="flex-shrink:0;display:flex;align-items:center;justify-content:space-between;padding:var(--space-7) var(--space-8) 0 var(--space-8);">
                    <h2 style="font-size:14px;font-weight:600;color:hsl(var(--foreground));margin:0;">
                        {move || {
                            if editing_id.get().is_some() { "编辑书籍" } else { "新建书籍" }
                        }}
                    </h2>
                    <button
                        type="button"
                        aria-label="关闭"
                        disabled=move || saving.get()
                        on:click=move |_| close()
                        style="display:flex;align-items:center;justify-content:center;width:28px;height:28px;border-radius:var(--r-pill);border:none;background:transparent;color:hsl(var(--muted-foreground));cursor:pointer;font-size:16px;line-height:1;"
                    >
                        "×"
                    </button>
                </div>

                <div style="flex:1;min-height:0;overflow-y:auto;display:flex;flex-direction:column;gap:var(--space-6);padding:var(--space-7) var(--space-8) var(--space-8);">
                    <label style=LABEL_STYLE>
                        <span>
                            "书名 "
                            <span style="color:hsl(var(--destructive));">"*"</span>
                        </span>
                        <input
                            type="text"
                            placeholder="输入书名"
                            style=INPUT_STYLE
                            autofocus=true
                            prop:value=move || f_name.get()
                            on:input=move |ev| {
                                f_name.set(event_target_value(&ev));
                                form_error.set(None);
                            }
                        />
                    </label>

                    <label style=LABEL_STYLE>
                        <span>"作者"</span>
                        <input
                            type="text"
                            placeholder="输入作者名"
                            style=INPUT_STYLE
                            prop:value=move || f_pen.get()
                            on:input=move |ev| f_pen.set(event_target_value(&ev))
                        />
                    </label>

                    <label style=LABEL_STYLE>
                        <span>"简介"</span>
                        <textarea
                            rows="3"
                            placeholder="简要描述..."
                            style="width:100%;padding:var(--space-4) var(--space-5);border:0.5px solid hsl(var(--border) / 0.6);border-radius:var(--r-xs);font-size:13px;color:hsl(var(--foreground));background:rgb(var(--glass-tint) / 0.4);backdrop-filter:blur(8px);-webkit-backdrop-filter:blur(8px);outline:none;box-sizing:border-box;resize:vertical;min-height:72px;font-family:inherit;"
                            prop:value=move || f_desc.get()
                            on:input=move |ev| f_desc.set(event_target_value(&ev))
                        ></textarea>
                    </label>

                    <div style="display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:var(--space-5);">
                        <label style=LABEL_STYLE>
                            <span>"流派"</span>
                            <input
                                type="text"
                                placeholder="玄幻 / 都市 / 悬疑"
                                style=INPUT_STYLE
                                prop:value=move || f_genre.get()
                                on:input=move |ev| f_genre.set(event_target_value(&ev))
                            />
                        </label>

                        <label style=LABEL_STYLE>
                            <span>"目标字数"</span>
                            <input
                                type="number"
                                placeholder="例如：100000"
                                style=INPUT_STYLE
                                prop:value=move || f_target.get()
                                on:input=move |ev| f_target.set(event_target_value(&ev))
                            />
                        </label>
                    </div>
                </div>

                <Show when=move || form_error.get().is_some()>
                    <div style="padding:0 var(--space-8) var(--space-3);font-size:12px;color:hsl(var(--destructive));">
                        {move || form_error.get().unwrap_or_default()}
                    </div>
                </Show>

                <div style="flex-shrink:0;display:flex;align-items:center;justify-content:flex-end;gap:var(--space-4);padding:0 var(--space-8) var(--space-8);">
                    <button
                        type="button"
                        disabled=move || saving.get()
                        on:click=move |_| close()
                        style="padding:var(--space-3) var(--space-6);border-radius:var(--r-pill);border:0.5px solid hsl(var(--border) / 0.6);background:rgb(var(--glass-tint) / 0.5);color:hsl(var(--foreground));font-size:12px;font-weight:500;cursor:pointer;font-family:inherit;"
                    >
                        "取消"
                    </button>
                    <button
                        type="button"
                        class="nm-btn-apple-primary"
                        style="width:80px;height:34px;padding:0;font-size:12px;"
                        disabled=move || saving.get() || f_name.get().trim().is_empty()
                        on:click=submit
                    >
                        {move || {
                            let is_edit = editing_id.get().is_some();
                            if saving.get() {
                                if is_edit { "保存中…" } else { "创建中…" }
                            } else if is_edit {
                                "保存"
                            } else {
                                "创建"
                            }
                        }}
                    </button>
                </div>
            </div>
        </div>
    }
}

// ---------------------------------------------------------------------------
// 书卡 + 程序化封面
// ---------------------------------------------------------------------------

/// 进创作台要用的数据：项目元信息、章节列表，以及**进入后立刻挂载的面板**
/// 会拉的那几条（章节回收站、AI 对话的参考书、批注层、快捷短语的角色/地点/物品）。
///
/// 不预取全部面板：打开其它标签时各自再拉，那属于用户主动操作，
/// 预取太多反而把首屏带宽抢走。
///
/// 缓存键带项目前缀，所以直接把项目 id 传给预取，不去动全局的当前项目
/// （那会影响书架上仍在进行的其它请求）。
fn prefetch_project(project_id: &str) {
    let paths = [
        format!("/projects/{project_id}"),
        format!("/chapters/projects/{project_id}"),
        format!("/chapters/projects/{project_id}/trash"),
        format!("/references/projects/{project_id}"),
        format!("/annotations/projects/{project_id}"),
        format!("/characters/projects/{project_id}"),
        format!("/locations/projects/{project_id}"),
        format!("/items/projects/{project_id}"),
    ];
    for path in &paths {
        crate::services::cache::prefetch(Some(project_id), path);
    }
}

#[allow(clippy::too_many_arguments)]
fn book_card<N>(
    project: Project,
    chapter_count: u32,
    navigate: N,
    modal_open: RwSignal<bool>,
    editing_id: RwSignal<Option<String>>,
    f_name: RwSignal<String>,
    f_pen: RwSignal<String>,
    f_desc: RwSignal<String>,
    f_genre: RwSignal<String>,
    f_target: RwSignal<String>,
    form_error: RwSignal<Option<String>>,
    deleting: RwSignal<Option<String>>,
    refresh: RwSignal<u32>,
    page_error: RwSignal<Option<String>>,
) -> impl IntoView
where
    N: Fn(&str, NavigateOptions) + Clone + 'static,
{
    let template = cover_template(&project.id);
    let cover_style = cover_panel_style(template);
    let art = cover_art_svg(template.kind, template.line_alpha, template.soft_alpha);
    let ink = tint("--cover-line", template.line_alpha);

    let first_char = project
        .name
        .trim()
        .chars()
        .next()
        .map(|ch| ch.to_string())
        .unwrap_or_else(|| "·".to_string());
    let display_name = project.name.clone();
    let genre = project.genre.clone().unwrap_or_else(|| "未分类".to_string());
    let pen_name = project.pen_name.clone().unwrap_or_default();
    let has_pen_name = !pen_name.is_empty();
    let word_count = format_word_count(project.current_word_count);
    let mode_label = match project.mode.as_deref() {
        Some("auto") => "AI 自动",
        _ => "手写",
    };
    let chapter_label = format!("{chapter_count} 章");
    // 目标进度：只在设了目标字数时显示一条细进度线。
    let target_words = project.target_word_count.unwrap_or(0);
    let goal_progress: Option<f64> = if target_words > 0 {
        Some((project.current_word_count as f64 / target_words as f64 * 100.0).clamp(0.0, 100.0))
    } else {
        None
    };
    let target_title = format!(
        "目标 {} 字 · 完成 {:.0}%",
        target_words,
        goal_progress.unwrap_or(0.0)
    );

    let id_for_open = project.id.clone();
    let project_for_edit = StoredValue::new(project.clone());
    let project_for_delete = StoredValue::new(project.clone());
    let id_for_busy = StoredValue::new(project.id.clone());

    let top_meta_style = format!(
        "position:absolute;top:8px;left:10px;right:10px;display:flex;align-items:center;justify-content:space-between;color:{ink};opacity:0.75;"
    );
    let big_char_style = format!(
        "font-family:var(--yz-font-display);font-size:min(38%,92px);font-weight:500;color:{ink};opacity:0.42;writing-mode:vertical-rl;text-orientation:upright;line-height:1;letter-spacing:0.05em;user-select:none;"
    );

    // 卡片右上角「⋯」菜单开合状态；点页面其它地方关闭。
    let menu_open = RwSignal::new(false);
    let close_menu_listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
        "click",
        move |_| {
            if menu_open.get_untracked() {
                menu_open.set(false);
            }
        },
    );
    on_cleanup(move || close_menu_listener.remove());

    // 预取用的项目 id（悬停 / 按下时提前拉数据）。
    let id_for_prefetch = project.id.clone();

    view! {
        <div
            class="book-card-item glass-ripple glass-pressable"
            style=CARD_STYLE
            // 悬停或按下就预取：用户「有意图但还没点」，此时发请求，
            // 等真正点击时缓存已就绪，项目页直接同步渲染，不出现加载态。
            on:mouseenter={
                let id = id_for_prefetch.clone();
                move |_| prefetch_project(&id)
            }
            on:pointerdown={
                let id = id_for_prefetch.clone();
                move |_| prefetch_project(&id)
            }
            on:click=move |_| {
                // 与 React 版一致：先记录当前项目，再进项目页。
                set_current_project_id(Some(id_for_open.clone()));
                navigate(&format!("/project/{id_for_open}"), Default::default());
            }
        >
            <div
                class="book-cover-art"
                style=cover_style
                aria-label=format!("{}封面", template.label)
            >
                <div style="position:absolute;inset:0;" inner_html=art></div>
                <div style=top_meta_style>
                    <span style="font-family:var(--yz-font-display);font-size:12px;letter-spacing:0.4em;writing-mode:vertical-rl;text-orientation:upright;">
                        {template.label}
                    </span>
                    <span style="display:inline-block;padding:var(--space-0) var(--space-2);background:var(--cover-seal);color:rgba(245,245,245,0.95);font-family:var(--yz-font-display);font-size:12px;letter-spacing:0.1em;border-radius:var(--r-3xs);box-shadow:0 0 0 1px rgba(28,28,28,0.06);">
                        "卷"
                    </span>
                </div>
                <div style="position:absolute;inset:0;display:flex;align-items:center;justify-content:center;pointer-events:none;">
                    <span style=big_char_style>{first_char}</span>
                </div>
            </div>

            <div style=TOP_SCRIM_STYLE></div>
            <div style=BOTTOM_SCRIM_STYLE></div>

            <div style="position:absolute;top:12px;left:12px;right:12px;z-index:3;display:flex;align-items:center;justify-content:space-between;gap:var(--space-3);">
                <span style=chip_style()>{genre}</span>
                <div class="book-card-actions" style="display:flex;align-items:center;gap:var(--space-2);flex-shrink:0;">
                    <button
                        type="button"
                        class="book-card-more"
                        aria-label="更多操作"
                        title="更多操作"
                        aria-haspopup="menu"
                        aria-expanded=move || if menu_open.get() { "true" } else { "false" }
                        style=action_button_style("")
                        on:click=move |ev| {
                            ev.stop_propagation();
                            menu_open.update(|open| *open = !*open);
                        }
                    >
                        <Icon name="ellipsis" size=14/>
                    </button>
                    <Show when=move || menu_open.get()>
                        <div
                            class="book-card-menu"
                            role="menu"
                            aria-label="书籍操作"
                            on:click=|ev| ev.stop_propagation()
                        >
                            <button
                                type="button"
                                role="menuitem"
                                class="book-card-menu-item"
                                on:click=move |_| {
                                    menu_open.set(false);
                                    project_for_edit.with_value(|p| {
                                        editing_id.set(Some(p.id.clone()));
                                        f_name.set(p.name.clone());
                                        f_pen.set(p.pen_name.clone().unwrap_or_default());
                                        f_desc.set(p.description.clone().unwrap_or_default());
                                        f_genre.set(p.genre.clone().unwrap_or_default());
                                        f_target.set(
                                            p.target_word_count
                                                .map(|count| count.to_string())
                                                .unwrap_or_default(),
                                        );
                                    });
                                    form_error.set(None);
                                    modal_open.set(true);
                                }
                            >
                                <Icon name="pen-line" size=13/>
                                "编辑"
                            </button>
                            <button
                                type="button"
                                role="menuitem"
                                class="book-card-menu-item is-danger"
                                disabled=move || deleting.get().is_some()
                                on:click=move |_| {
                                    menu_open.set(false);
                                    project_for_delete.with_value(|p| {
                                        start_delete(p.clone(), deleting, refresh, page_error);
                                    });
                                }
                            >
                                <Icon name="trash-2" size=13/>
                                {move || {
                                    let busy = id_for_busy.with_value(|id| {
                                        deleting.get().as_deref() == Some(id.as_str())
                                    });
                                    if busy {
                                        "删除中…"
                                    } else {
                                        "删除"
                                    }
                                }}
                            </button>
                        </div>
                    </Show>
                </div>
            </div>

            <div style="position:absolute;bottom:0;left:0;right:0;z-index:3;padding:var(--space-4);">
                <h3 style=title_style()>{display_name.clone()}</h3>
                <Show when=move || has_pen_name>
                    <p style=author_style()>{pen_name.clone()}</p>
                </Show>
                <div style=stats_style()>
                    <span style="display:flex;align-items:center;gap:var(--space-1);white-space:nowrap;">
                        {word_count.clone()}
                    </span>
                    <span style="opacity:0.4;">"·"</span>
                    <span style="display:flex;align-items:center;gap:var(--space-1);white-space:nowrap;">
                        {chapter_label.clone()}
                    </span>
                    <span style="flex:1;"></span>
                    <span style="display:flex;align-items:center;gap:var(--space-1);white-space:nowrap;opacity:0.8;">
                        {mode_label}
                    </span>
                </div>
            </div>

            // 目标进度：贴在卡片最底部的一条细线，只在设了目标字数时出现。
            {goal_progress.map(|percent| view! {
                <div class="book-card-progress" title=target_title.clone()>
                    <span style=format!("width:{percent:.1}%")></span>
                </div>
            })}
        </div>
    }
}

const CARD_STYLE: &str =
    "position:relative;cursor:pointer;border-radius:var(--r-lg);overflow:hidden;aspect-ratio:3/4;";

const TOP_SCRIM_STYLE: &str =
    "position:absolute;top:0;left:0;right:0;height:80px;background:var(--cover-scrim-strong, linear-gradient(180deg, rgba(14,20,26,0.38) 0%, rgba(14,20,26,0) 100%));pointer-events:none;z-index:1;";

const BOTTOM_SCRIM_STYLE: &str =
    "position:absolute;bottom:0;left:0;right:0;height:55%;background:var(--cover-scrim, linear-gradient(180deg, rgba(0,0,0,0) 0%, rgba(0,0,0,0.35) 50%, rgba(0,0,0,0.75) 100%));pointer-events:none;z-index:1;opacity:var(--cover-scrim-opacity,0.92);";

const INPUT_STYLE: &str = "width:100%;padding:var(--space-4) var(--space-5);border:0.5px solid hsl(var(--border) / 0.6);border-radius:var(--r-xs);font-size:13px;color:hsl(var(--foreground));background:rgb(var(--glass-tint) / 0.4);backdrop-filter:blur(8px);-webkit-backdrop-filter:blur(8px);outline:none;box-sizing:border-box;font-family:inherit;";

const LABEL_STYLE: &str = "display:flex;flex-direction:column;gap:var(--space-2);font-size:12px;font-weight:500;color:hsl(var(--secondary-foreground));";

fn chip_style() -> String {
    format!(
        "display:inline-block;padding:var(--space-1) var(--space-4);border-radius:var(--r-pill);background:{};backdrop-filter:blur(12px) saturate(180%);-webkit-backdrop-filter:blur(12px) saturate(180%);border:0.5px solid {};font-size:12px;font-weight:500;color:{};font-family:var(--yz-font-display);max-width:70%;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;letter-spacing:0.04em;",
        cover_fg("--cover-chip-bg-alpha"),
        cover_fg("--cover-chip-border-alpha"),
        cover_fg("--cover-chip-fg-alpha"),
    )
}

fn action_button_style(color: &str) -> String {
    format!(
        "display:inline-flex;align-items:center;justify-content:center;padding:var(--space-1) var(--space-3);border-radius:var(--r-pill);border:0.5px solid {};background:rgba(0,0,0,0.28);backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);color:{};font-size:12px;font-family:var(--yz-font-display);cursor:pointer;white-space:nowrap;",
        cover_fg("--cover-chip-border-alpha"),
        if color.is_empty() {
            cover_fg("--cover-chip-fg-alpha")
        } else {
            color.to_string()
        },
    )
}

fn title_style() -> String {
    format!(
        "font-size:13px;font-weight:600;color:{};margin:0;line-height:1.3;font-family:var(--yz-font-display);display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;text-shadow:var(--cover-title-shadow,0 1px 2px rgba(0,0,0,0.3));letter-spacing:0.02em;",
        cover_fg("--cover-title-alpha")
    )
}

fn author_style() -> String {
    format!(
        "font-size:12px;color:{};margin:var(--space-1) 0 0 0;font-family:var(--yz-font-display);letter-spacing:0.06em;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;",
        cover_fg("--cover-meta-alpha")
    )
}

fn stats_style() -> String {
    format!(
        "display:flex;align-items:center;gap:var(--space-2);margin-top:var(--space-2);padding:var(--space-1) var(--space-3);border-radius:var(--r-pill);background:{};backdrop-filter:blur(14px) saturate(180%);-webkit-backdrop-filter:blur(14px) saturate(180%);border:0.5px solid {};font-size:11px;color:{};font-family:var(--yz-font-display);white-space:nowrap;overflow:hidden;",
        cover_fg("--cover-stats-bg-alpha"),
        cover_fg("--cover-stats-border-alpha"),
        cover_fg("--cover-stats-fg-alpha"),
    )
}

fn cover_fg(alpha_var: &str) -> String {
    format!("color-mix(in srgb, var(--cover-fg) var({alpha_var}), transparent)")
}

fn tint(var_name: &str, alpha: u32) -> String {
    format!("color-mix(in srgb, var({var_name}) {alpha}%, transparent)")
}

fn tint_decor(alpha: u32) -> String {
    format!("color-mix(in srgb, var(--cover-decor) calc({alpha}% * var(--cover-decor-alpha, 1)), transparent)")
}

fn format_word_count(word_count: i64) -> String {
    if word_count >= 10_000 {
        format!("{:.1}万字", word_count as f64 / 10_000.0)
    } else {
        format!("{} 字", group_digits(word_count))
    }
}

fn group_digits(value: i64) -> String {
    let digits = value.abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if value < 0 {
        format!("-{out}")
    } else {
        out
    }
}

// ---------------------------------------------------------------------------
// 程序化封面（确定性：同 id 永远同一套模板）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoverKind {
    Mountains,
    Bamboo,
    Clouds,
    Moon,
    Pagoda,
    Rain,
    Waves,
    Plum,
}

#[derive(Debug, Clone, Copy)]
struct CoverTemplate {
    kind: CoverKind,
    label: &'static str,
    wash: [u32; 3],
    line_alpha: u32,
    soft_alpha: u32,
}

const COVER_TEMPLATES: [CoverTemplate; 8] = [
    CoverTemplate { kind: CoverKind::Mountains, label: "远山", wash: [32, 64, 92], line_alpha: 78, soft_alpha: 32 },
    CoverTemplate { kind: CoverKind::Bamboo, label: "竹影", wash: [20, 40, 68], line_alpha: 82, soft_alpha: 30 },
    CoverTemplate { kind: CoverKind::Clouds, label: "云海", wash: [16, 34, 60], line_alpha: 72, soft_alpha: 28 },
    CoverTemplate { kind: CoverKind::Moon, label: "秋月", wash: [40, 76, 96], line_alpha: 82, soft_alpha: 32 },
    CoverTemplate { kind: CoverKind::Pagoda, label: "古寺", wash: [36, 70, 94], line_alpha: 82, soft_alpha: 32 },
    CoverTemplate { kind: CoverKind::Rain, label: "听雨", wash: [10, 22, 46], line_alpha: 80, soft_alpha: 30 },
    CoverTemplate { kind: CoverKind::Waves, label: "碧波", wash: [24, 52, 80], line_alpha: 82, soft_alpha: 30 },
    CoverTemplate { kind: CoverKind::Plum, label: "寒梅", wash: [26, 54, 84], line_alpha: 80, soft_alpha: 30 },
];

fn cover_template(id: &str) -> CoverTemplate {
    if id.is_empty() {
        return COVER_TEMPLATES[0];
    }
    COVER_TEMPLATES[hash_code(id) % COVER_TEMPLATES.len()]
}

fn hash_code(input: &str) -> usize {
    let mut hash: i32 = 0;
    for unit in input.encode_utf16() {
        hash = hash
            .wrapping_shl(5)
            .wrapping_sub(hash)
            .wrapping_add(unit as i32);
    }
    hash.unsigned_abs() as usize
}

fn cover_hue(kind: CoverKind) -> u32 {
    match kind {
        CoverKind::Mountains => 238,
        CoverKind::Bamboo => 140,
        CoverKind::Clouds => 196,
        CoverKind::Moon => 42,
        CoverKind::Pagoda => 18,
        CoverKind::Rain => 222,
        CoverKind::Waves => 170,
        CoverKind::Plum => 352,
    }
}

fn cover_wash(percent: u32) -> String {
    format!(
        "color-mix(in srgb, var(--cover-ink) calc({percent} * var(--cover-wash-scale, 1) * 1%), var(--cover-paper))"
    )
}

fn cover_panel_style(template: CoverTemplate) -> String {
    let hue = cover_hue(template.kind);
    // 与 React 版一致：听雨是唯一的低饱和「雾灰」封面。
    let saturation = if template.kind == CoverKind::Rain { 12 } else { 58 };
    let paper_saturation = saturation * 59 / 100;
    let line_saturation = saturation * 107 / 100;
    let decor_saturation = saturation * 97 / 100;
    format!(
        "position:absolute;inset:0;overflow:hidden;--cover-ink:hsl({hue} {saturation}% 11%);--cover-paper:hsl({hue} {paper_saturation}% 96%);--cover-line:hsl({hue} {line_saturation}% 13%);--cover-decor:hsl({hue} {decor_saturation}% 17%);--cover-seal:hsl({hue} {saturation}% 26%);background:linear-gradient(180deg,{} 0%,{} 50%,{} 100%);",
        cover_wash(template.wash[0]),
        cover_wash(template.wash[1]),
        cover_wash(template.wash[2]),
    )
}

fn cover_art_svg(kind: CoverKind, line_alpha: u32, soft_alpha: u32) -> String {
    let ink = tint_decor(line_alpha);
    let soft = tint_decor(soft_alpha);
    let seal = "var(--cover-seal)";

    match kind {
        CoverKind::Mountains => format!(
            r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%"><path d="M0 78 L24 64 L46 76 L72 58 L96 72 L120 50 L150 70 L178 56 L200 72 L200 100 L0 100 Z" fill="{soft}"/><path d="M0 90 L30 80 L56 88 L82 76 L108 86 L138 72 L168 84 L200 78 L200 100 L0 100 Z" fill="{ink}" opacity="0.65"/><circle cx="160" cy="22" r="9" fill="{soft}"/></svg>"#
        ),
        CoverKind::Bamboo => {
            let mut svg = String::from(
                r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%">"#,
            );
            for (index, x) in [20, 55, 100, 145, 180].into_iter().enumerate() {
                let y1 = if index % 2 == 0 { 20 } else { 30 };
                svg.push_str(&format!(
                    r#"<g opacity="0.6"><line x1="{x}" y1="{y1}" x2="{x}" y2="92" stroke="{ink}" stroke-width="2.4" stroke-linecap="round"/>"#
                ));
                for y in [36, 56, 78] {
                    svg.push_str(&format!(
                        r#"<line x1="{}" y1="{y}" x2="{}" y2="{y}" stroke="{ink}" stroke-width="1.2"/>"#,
                        x - 4,
                        x + 4
                    ));
                }
                svg.push_str(&format!(
                    r#"<path d="M{} 28 Q{} {} {} 28" stroke="{soft}" stroke-width="1.4" fill="none"/>"#,
                    x + 1,
                    x + 18,
                    28 + (index as i32 % 2) * 2,
                    x + 26
                ));
                svg.push_str(&format!(
                    r#"<path d="M{} 50 Q{} 54 {} 50" stroke="{soft}" stroke-width="1.4" fill="none"/>"#,
                    x - 1,
                    x - 18,
                    x - 24
                ));
                svg.push_str("</g>");
            }
            svg.push_str("</svg>");
            svg
        }
        CoverKind::Clouds => format!(
            r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%"><path d="M-10 38 Q20 30 50 38 T110 38 T170 38 T220 38 L220 50 Q190 58 150 50 T90 50 T30 50 T-10 50 Z" fill="{soft}" opacity="0.85"/><path d="M-10 64 Q30 56 70 64 T130 64 T200 64 T240 64 L240 76 Q200 84 160 76 T100 76 T40 76 T-10 76 Z" fill="{ink}" opacity="0.55"/><path d="M-10 86 Q40 78 80 86 T160 86 T240 86 L240 100 L-10 100 Z" fill="{ink}" opacity="0.85"/></svg>"#
        ),
        CoverKind::Moon => format!(
            r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%"><circle cx="148" cy="28" r="18" fill="{soft}"/><circle cx="148" cy="28" r="18" fill="none" stroke="{ink}" stroke-width="0.6" opacity="0.5"/><path d="M0 88 Q30 78 60 84 T120 82 T200 86 L200 100 L0 100 Z" fill="{ink}" opacity="0.5"/><path d="M0 94 Q40 88 80 92 T160 92 T200 94 L200 100 L0 100 Z" fill="{ink}" opacity="0.8"/><circle cx="28" cy="18" r="0.8" fill="{ink}" opacity="0.7"/><circle cx="56" cy="30" r="0.8" fill="{ink}" opacity="0.7"/><circle cx="80" cy="14" r="0.8" fill="{ink}" opacity="0.7"/><circle cx="110" cy="26" r="0.8" fill="{ink}" opacity="0.7"/><circle cx="30" cy="50" r="0.8" fill="{ink}" opacity="0.7"/><circle cx="70" cy="46" r="0.8" fill="{ink}" opacity="0.7"/></svg>"#
        ),
        CoverKind::Pagoda => format!(
            r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%"><path d="M0 80 Q40 70 80 76 T160 74 T200 80 L200 100 L0 100 Z" fill="{ink}" opacity="0.5"/><path d="M0 90 Q50 84 100 88 T200 90 L200 100 L0 100 Z" fill="{ink}" opacity="0.85"/><g transform="translate(100 28)"><rect x="-3" y="36" width="6" height="22" fill="{ink}"/><path d="M-7 36 L7 36 L5 32 L-5 32 Z" fill="{ink}"/><rect x="-4" y="22" width="8" height="10" fill="{ink}"/><path d="M-8 22 L8 22 L6 18 L-6 18 Z" fill="{ink}"/><rect x="-3" y="12" width="6" height="6" fill="{ink}"/><path d="M-6 12 L6 12 L4 9 L-4 9 Z" fill="{ink}"/><line x1="0" y1="0" x2="0" y2="9" stroke="{ink}" stroke-width="1.2"/><circle cx="0" cy="0" r="1.2" fill="{ink}"/></g></svg>"#
        ),
        CoverKind::Rain => {
            let mut svg = String::from(
                r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%">"#,
            );
            for index in 0..26 {
                let x = (index * 13 + 7) % 200;
                let y = (index * 17 + 4) % 100;
                svg.push_str(&format!(
                    r#"<line x1="{x}" y1="{y}" x2="{}" y2="{}" stroke="{ink}" stroke-width="0.6" opacity="0.55"/>"#,
                    x - 2,
                    y + 8
                ));
            }
            svg.push_str(&format!(
                r#"<path d="M0 86 Q40 78 80 84 T160 82 T200 86 L200 100 L0 100 Z" fill="{soft}" opacity="0.55"/><path d="M0 92 Q50 88 100 92 T200 94 L200 100 L0 100 Z" fill="{ink}" opacity="0.7"/></svg>"#
            ));
            svg
        }
        CoverKind::Waves => format!(
            r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%"><path d="M-10 50 Q20 44 50 50 T110 50 T170 50 T220 50" stroke="{soft}" stroke-width="0.7" fill="none" opacity="0.6"/><path d="M-10 60 Q30 54 70 60 T130 60 T200 60 T240 60" stroke="{ink}" stroke-width="0.8" fill="none" opacity="0.65"/><path d="M-10 72 Q40 66 80 72 T160 72 T240 72" stroke="{ink}" stroke-width="0.9" fill="none" opacity="0.8"/><path d="M-10 86 Q50 80 100 86 T200 86 T240 86 L240 100 L-10 100 Z" fill="{ink}" opacity="0.85"/></svg>"#
        ),
        CoverKind::Plum => {
            let mut svg = String::from(
                r#"<svg viewBox="0 0 200 100" preserveAspectRatio="none" style="position:absolute;inset:0;width:100%;height:100%">"#,
            );
            svg.push_str(&format!(
                r#"<path d="M-10 92 Q60 84 120 90 T240 92 L240 100 L-10 100 Z" fill="{ink}" opacity="0.5"/><path d="M20 30 Q60 50 110 60 Q150 66 180 76" stroke="{ink}" stroke-width="2" fill="none" stroke-linecap="round"/><path d="M20 30 Q60 50 110 60 Q150 66 180 76" stroke="{soft}" stroke-width="0.6" fill="none" stroke-linecap="round" opacity="0.7"/><path d="M40 38 Q56 44 76 56" stroke="{ink}" stroke-width="1.2" fill="none"/><path d="M90 50 Q104 58 124 64" stroke="{ink}" stroke-width="1.2" fill="none"/>"#
            ));
            for (x, y) in [(28, 28), (58, 42), (80, 54), (110, 60), (140, 66), (172, 74)] {
                svg.push_str(&format!(r#"<g transform="translate({x} {y})">"#));
                for rotation in [0, 72, 144, 216, 288] {
                    svg.push_str(&format!(
                        r#"<ellipse cx="0" cy="-3" rx="2.2" ry="3.4" fill="{seal}" opacity="0.78" transform="rotate({rotation})"/>"#
                    ));
                }
                svg.push_str(&format!(
                    r#"<circle cx="0" cy="0" r="0.9" fill="{ink}"/></g>"#
                ));
            }
            svg.push_str("</svg>");
            svg
        }
    }
}

// ---------------------------------------------------------------------------
// 页面样式：原样搬自 React 版 BookshelfPage 的 <style>，另加书卡 hover。
// ---------------------------------------------------------------------------

const BOOKSHELF_CSS: &str = r#"
        /* ---- 顶栏：通栏一条，带下边发丝线与半透明底 ---- */
        .bs-topbar {
          background: rgb(var(--glass-tint) / 0.82);
          backdrop-filter: blur(12px) saturate(150%);
          -webkit-backdrop-filter: blur(12px) saturate(150%);
          border-bottom: 1px solid hsl(var(--border) / 0.6);
        }
        /* 三列网格：品牌 / 书库切换（居中）/ 右侧操作。
           `1fr auto 1fr` 让中间列严格居中，同时两侧各占一半剩余空间 ——
           书库切换因此只会被「挤开」，不会像绝对定位那样盖住搜索框。 */
        .bs-topbar-inner {
          display: grid;
          grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
          align-items: center;
          gap: var(--space-4);
          width: 100%; max-width: 1440px;
          margin: 0 auto;
          padding: var(--space-5) var(--space-8);
        }
        .bs-brand { display: flex; align-items: baseline; gap: var(--space-5); min-width: 0; }
        .bs-brand-tag {
          font-family: var(--yz-font-display);
          font-size:12px; letter-spacing: 0.16em;
          color: hsl(var(--muted-foreground));
          white-space: nowrap;
        }
        .bs-topbar-actions {
          display: flex; align-items: center; gap: var(--space-2);
          justify-self: end;
          min-width: 0;
          /* 折叠态搜索框用绝对定位浮在图标上方，需要定位上下文。 */
          position: relative;
        }

        /* ---- 搜索框：描边输入框（不是玻璃胶囊） ---- */
        .bs-search {
          display: flex; align-items: center; gap: var(--space-2);
          height: 34px;
          padding: 0 var(--space-2) 0 var(--space-5);
          border: 1px solid hsl(var(--border));
          border-radius: var(--r-sm);
          background: hsl(var(--card));
          transition: border-color 0.15s ease, box-shadow 0.15s ease;
          /* 可伸缩：顶栏被压缩时先缩搜索框，不去挤书库切换。 */
          flex: 0 1 auto;
          min-width: 0;
          max-width: 220px;
        }
        /* 折叠态按钮：窄屏才出现（见 720px 断点）。
           用双类名提高特异性，压过同文件的 `.bs-icon-btn { display:flex }`。 */
        .bs-icon-btn.bs-search-toggle { display: none; }
        .bs-search:focus-within {
          border-color: hsl(var(--ring));
          box-shadow: 0 0 0 3px hsl(var(--ring) / 0.15);
        }
        .bs-search-input {
          min-width: 0; width: 100%;
          border: 0; outline: 0; background: transparent;
          font-family: inherit; font-size:13px;
          color: hsl(var(--foreground));
        }
        .bs-search-input::placeholder { color: hsl(var(--muted-foreground)); }
        .bs-search-clear {
          display: flex; align-items: center; justify-content: center;
          width: 20px; height: 20px; border: 0; border-radius: var(--r-pill);
          background: hsl(var(--muted)); color: hsl(var(--muted-foreground));
          cursor: pointer;
        }
        .bs-search-clear:hover { color: hsl(var(--foreground)); }

        /* ---- 图标按钮：与输入框同高、同圆角、同描边 ---- */
        .bs-icon-btn {
          display: flex; align-items: center; justify-content: center;
          width: 34px; height: 34px;
          border: 1px solid hsl(var(--border));
          border-radius: var(--r-sm);
          background: hsl(var(--card));
          color: hsl(var(--muted-foreground));
          cursor: pointer;
          transition: color 0.15s ease, border-color 0.15s ease, background-color 0.15s ease;
        }
        .bs-icon-btn:hover {
          color: hsl(var(--foreground));
          border-color: hsl(var(--foreground) / 0.25);
          background: hsl(var(--muted));
        }
        .bs-icon-btn:focus-visible { outline: 2px solid hsl(var(--ring)); outline-offset: 2px; }

        /* ---- 版心：与顶栏内层同宽同内边距，四条水平带对齐 ---- */
        .bs-main {
          flex: 1;
          width: 100%; max-width: 1440px;
          margin: 0 auto;
          padding: var(--space-6) var(--space-8) var(--space-9);
        }

        /* ---- 全库概览条：作品 / 字数 / 章节 / 连续 / 今日目标 / 近 7 天 ---- */
        .bs-overview {
          display: flex; align-items: center; gap: var(--space-7);
          flex-wrap: wrap;
          padding: var(--space-5) var(--space-6);
          margin-bottom: var(--space-6);
          border: 1px solid hsl(var(--border) / 0.7);
          border-radius: var(--r-lg, 14px);
          background: hsl(var(--card) / 0.72);
          backdrop-filter: blur(10px);
          -webkit-backdrop-filter: blur(10px);
          animation: nm-fade-up 220ms var(--nm-ease-out-strong, ease-out) both;
        }
        .bs-ov-stat { display: flex; flex-direction: column; gap: 2px; min-width: 64px; }
        .bs-ov-value {
          font-family: var(--yz-font-display);
          font-size: 20px; font-weight: 600; line-height: 1.1;
          color: hsl(var(--foreground));
          font-variant-numeric: tabular-nums;
        }
        .bs-ov-label {
          font-size:12px; letter-spacing: 0.08em;
          color: hsl(var(--muted-foreground));
        }
        .bs-ov-goal {
          display: flex; align-items: center; gap: var(--space-3);
          padding-left: var(--space-6);
          border-left: 1px solid hsl(var(--border) / 0.6);
        }
        .bs-ov-ring { width: 36px; height: 36px; transform: rotate(-90deg); flex-shrink: 0; }
        .bs-ov-ring-bg { fill: none; stroke: hsl(var(--muted)); stroke-width: 3.5; }
        .bs-ov-ring-fg {
          fill: none; stroke: hsl(var(--primary)); stroke-width: 3.5;
          stroke-linecap: round;
          transition: stroke-dasharray 0.4s var(--nm-ease-out-strong, ease-out);
        }
        .bs-ov-goal-text { display: flex; flex-direction: column; gap: 2px; }
        .bs-ov-goal-now {
          font-size: 13px; font-weight: 600;
          color: hsl(var(--foreground));
          font-variant-numeric: tabular-nums;
        }
        .bs-ov-week {
          display: flex; align-items: flex-end; gap: 5px;
          height: 40px;
          margin-left: auto;
        }
        .bs-ov-week-title {
          align-self: center;
          margin-right: var(--space-2);
          font-size: 12px;
          letter-spacing: 0.08em;
          color: hsl(var(--muted-foreground));
          white-space: nowrap;
        }
        .bs-ov-bar-wrap {
          display: flex; flex-direction: column; align-items: center; justify-content: flex-end;
          gap: 3px; width: 18px; height: 100%;
        }
        .bs-ov-bar {
          width: 8px; min-height: 2px;
          border-radius: var(--r-pill, 999px);
          background: hsl(var(--primary) / 0.45);
          transition: height 0.35s var(--nm-ease-out-strong, ease-out);
        }
        .bs-ov-bar-wrap.is-today .bs-ov-bar { background: hsl(var(--primary)); }
        .bs-ov-bar-label {
          font-size:12px; color: hsl(var(--muted-foreground));
          font-variant-numeric: tabular-nums;
        }
        .bs-ov-bar-wrap.is-today .bs-ov-bar-label {
          color: hsl(var(--foreground));
          font-weight: 600;
        }
        @media (max-width: 900px) {
          .bs-overview { gap: var(--space-5); padding: var(--space-4) var(--space-5); }
          .bs-ov-goal { padding-left: var(--space-5); }
        }
        @media (max-width: 640px) {
          .bs-ov-week { display: none; }
          .bs-overview { gap: var(--space-4); }
          .bs-ov-value { font-size:16px; }
        }

        /* ---- 书卡目标进度（有目标字数时显示） ---- */
        .book-card-progress {
          position: absolute; left: 0; right: 0; bottom: 0; z-index: 4;
          height: 3px; background: rgba(255, 255, 255, 0.18);
        }
        .book-card-progress > span {
          display: block; height: 100%;
          background: var(--cover-progress, hsl(var(--primary)));
          transition: width 0.4s var(--nm-ease-out-strong, ease-out);
        }

        /* ---- 工具条 ---- */
        .bs-toolbar {
          display: flex; align-items: center; justify-content: space-between;
          gap: var(--space-4);
          padding-bottom: var(--space-5);
          margin-bottom: var(--space-6);
          border-bottom: 1px solid hsl(var(--border) / 0.55);
        }
        .bs-count {
          font-size: 12px;
          color: hsl(var(--muted-foreground));
        }
        .bs-sort {
          display: flex; align-items: center; gap: var(--space-0);
          padding: 2px;
          border: 1px solid hsl(var(--border));
          border-radius: var(--r-sm);
          background: hsl(var(--muted) / 0.6);
        }
        .bs-sort-btn {
          height: 26px;
          padding: 0 var(--space-4);
          border: 0; border-radius: var(--r-xs);
          background: transparent;
          color: hsl(var(--muted-foreground));
          font-family: inherit; font-size: 12px;
          cursor: pointer;
          transition: background-color 0.15s ease, color 0.15s ease;
        }
        .bs-sort-btn:hover { color: hsl(var(--foreground)); }
        .bs-sort-btn.is-active {
          background: hsl(var(--card));
          color: hsl(var(--foreground));
          font-weight: 600;
          box-shadow: 0 1px 2px hsl(var(--glass-shadow) / 0.10);
        }
        .bs-sort-btn.is-active:hover { color: hsl(var(--foreground)); }
        .bs-sort-btn:focus-visible { outline: 2px solid hsl(var(--ring)); outline-offset: 1px; }
        .bs-sort-sep { width: 1px; height: 16px; background: hsl(var(--border)); }
        .bs-sort-order { display: flex; align-items: center; justify-content: center; width: 30px; padding: 0; }

        /* ---- 骨架屏 ---- */
        .bs-skeleton {
          aspect-ratio: 3 / 4;
          border-radius: var(--r-lg);
          background: hsl(var(--muted));
          animation: bs-pulse 1.4s ease-in-out infinite;
        }
        @keyframes bs-pulse {
          0%, 100% { opacity: 1; }
          50% { opacity: 0.55; }
        }
        @media (prefers-reduced-motion: reduce) {
          .bs-skeleton { animation: none; }
        }

        /* ---- 空态 ---- */
        .bs-empty {
          display: flex; flex-direction: column; align-items: center;
          gap: var(--space-3);
          padding: var(--space-10) var(--space-6);
          text-align: center;
        }
        /* 空态（无作品）：加淡墨装饰环与三步提示，让空书架也饱满一些。 */
        .bs-empty-rich { position: relative; padding-top: calc(var(--space-10) + 40px); }
        .bs-empty-ink {
          position: absolute; top: 0; left: 50%; transform: translateX(-50%);
          width: 320px; height: 320px; pointer-events: none;
          display: flex; align-items: center; justify-content: center;
        }
        .bs-empty-ink-ring {
          position: absolute; inset: 0; border-radius: 50%;
          border: 1px solid hsl(var(--border) / 0.5);
          background: radial-gradient(circle at 50% 45%, hsl(var(--muted) / 0.55), transparent 62%);
          animation: bs-ink-breathe 7s ease-in-out infinite;
        }
        .bs-empty-ink-ring-2 {
          inset: 42px; opacity: 0.55;
          animation-delay: -3.5s;
        }
        @keyframes bs-ink-breathe {
          0%, 100% { transform: scale(1); opacity: 0.85; }
          50% { transform: scale(1.06); opacity: 0.55; }
        }
        .bs-empty-actions { margin-top: var(--space-3); }
        .bs-empty-steps {
          margin: var(--space-6) 0 0; padding: 0;
          list-style: none; display: flex; flex-direction: column; gap: var(--space-2);
          text-align: left;
          font-size: 12px; line-height: 1.7;
          color: hsl(var(--muted-foreground));
          max-width: 380px;
        }
        .bs-empty-steps li { display: flex; align-items: baseline; gap: var(--space-2); }
        .bs-empty-steps b {
          flex-shrink: 0;
          display: inline-flex; align-items: center; justify-content: center;
          width: 18px; height: 18px; border-radius: 50%;
          background: hsl(var(--primary) / 0.12);
          color: hsl(var(--primary));
          font-size:12px; font-weight: 600;
        }
        @media (prefers-reduced-motion: reduce) {
          .bs-empty-ink-ring { animation: none; }
        }
        .bs-empty-icon {
          display: flex; align-items: center; justify-content: center;
          width: 56px; height: 56px;
          margin-bottom: var(--space-2);
          border: 1px solid hsl(var(--border));
          border-radius: var(--r-pill);
          background: hsl(var(--card));
          color: hsl(var(--muted-foreground));
        }
        .bs-empty-title {
          margin: 0;
          font-family: var(--yz-font-display);
          font-size:16px; font-weight: 600;
          letter-spacing: 0.04em;
          color: hsl(var(--foreground));
        }
        .bs-empty-desc {
          margin: 0 0 var(--space-3);
          max-width: 34em;
          font-size:13px;
          color: hsl(var(--muted-foreground));
        }

        /* ---- 页脚 ---- */
        .bs-footer {
          display: flex; align-items: center; justify-content: space-between;
          width: 100%; max-width: 1440px;
          margin: 0 auto;
          padding: var(--space-5) var(--space-8) var(--space-7);
          border-top: 1px solid hsl(var(--border) / 0.55);
          font-size:12px;
          color: hsl(var(--muted-foreground));
        }

        /* ---- 书架网格 ----
           自适应列数 + 上限 240px + 靠左上对齐：书少时从左上角开始排，
           多排时每行最多 5 列（1440 视口），窄屏自动收成 2 / 1 列。 */
        .nm-book-grid {
          display: grid;
          grid-template-columns: repeat(auto-fit, minmax(180px, 240px));
          justify-content: start;
          gap: var(--space-5);
        }

        /* ---- 书卡：hover 上浮 + 封面对齐 ---- */
        .book-card-item {
          transition: transform 0.4s cubic-bezier(0.16, 1, 0.3, 1), box-shadow 0.4s cubic-bezier(0.16, 1, 0.3, 1);
          box-shadow: var(--card-shadow, 0 6px 20px hsl(var(--glass-shadow) / 0.18), 0 2px 6px hsl(var(--glass-shadow) / 0.10));
        }
        .book-card-item:hover {
          transform: translateY(-6px) scale(1.02);
          box-shadow: var(--card-shadow-hover, 0 20px 50px hsl(var(--glass-shadow) / 0.35), 0 6px 16px hsl(var(--glass-shadow) / 0.20));
        }
        .book-cover-art {
          transition: transform 0.6s cubic-bezier(0.16, 1, 0.3, 1), filter 0.3s ease;
        }
        .book-card-item:hover .book-cover-art { transform: scale(1.08); }
        /* 暗色档压暗程序化封面，避免夜间模式下整页发亮。 */
        .dark .book-cover-art { filter: brightness(0.72) saturate(0.86); }
        /* 操作收进常驻「⋯」菜单：不再只在悬停时才出现。 */
        .book-card-actions { opacity: 1; position: relative; }
        .book-card-more {
          width: 26px; height: 26px;
          padding: 0 !important;
        }
        .book-card-actions button:hover { background: rgba(0, 0, 0, 0.46) !important; }
        .book-card-actions button:disabled { opacity: 0.5; cursor: default; }
        .book-card-menu {
          position: absolute;
          top: calc(100% + 6px);
          right: 0;
          z-index: 6;
          min-width: 108px;
          display: flex;
          flex-direction: column;
          gap: 2px;
          padding: 4px;
          border: 1px solid hsl(var(--border));
          border-radius: var(--r-sm);
          background: hsl(var(--card));
          box-shadow: 0 12px 32px hsl(var(--glass-shadow) / 0.24);
          color: hsl(var(--foreground));
        }
        .book-card-menu-item {
          display: flex;
          align-items: center;
          gap: var(--space-2);
          width: 100%;
          padding: 6px 8px;
          border: 0;
          border-radius: var(--r-xs);
          background: transparent;
          color: inherit;
          font-family: var(--yz-font-ui);
          font-size: 12px;
          text-align: left;
          cursor: pointer;
        }
        .book-card-menu-item:hover { background: hsl(var(--muted)); }
        .book-card-menu-item.is-danger { color: hsl(var(--destructive)); }
        .book-card-menu-item.is-danger:hover { background: hsl(var(--destructive) / 0.1); }
        @media (max-width: 900px) {
          .bs-topbar-inner, .bs-main, .bs-footer { padding-left: var(--space-5); padding-right: var(--space-5); }
          .bs-brand-tag { display: none; }
          /* 900–720 这段最挤：让 GH 图标退场，把宽度让给搜索框。 */
          .bs-icon-btn--gh { display: none; }
        }
        /* ≤720px：搜索框折叠成一个放大镜按钮，点开后在图标位置浮出输入框。
           浮层用绝对定位，不推动顶栏布局，展开/收起不会抖动。 */
        @media (max-width: 720px) {
          .bs-search { display: none; }
          .bs-search.is-open {
            display: flex;
            position: absolute;
            right: 0; top: 50%;
            transform: translateY(-50%);
            width: min(320px, 62vw);
            max-width: none;
            z-index: 5;
            box-shadow: 0 2px 12px hsl(var(--glass-shadow) / 0.14);
          }
          .bs-icon-btn.bs-search-toggle { display: flex; }
          /* 展开搜索时让书库切换让位。用 visibility 而不是 display：
             保留它在网格里的宽度，否则中间列塌陷会让右侧整块左移，
             搜索浮层跟着跳一下。 */
          .bs-library.is-search-open { visibility: hidden; }
        }
        @media (max-width: 640px) {
          .nm-book-grid { gap: var(--space-5); }
        }
        /* ≤560px：右上三个按钮的固定宽度已超过两侧列宽度，再排一行会互相压。
           这时让书库切换独占第二行居中，顶栏变成两行，任何宽度都不重叠。 */
        @media (max-width: 560px) {
          .bs-topbar-inner {
            grid-template-columns: minmax(0, 1fr) auto;
            grid-template-areas: "brand actions" "library library";
            row-gap: var(--space-3);
          }
          .bs-brand { grid-area: brand; }
          .bs-topbar-actions { grid-area: actions; }
          .bs-library { grid-area: library; }
        }

        main::-webkit-scrollbar { width: 8px; }
        main::-webkit-scrollbar-track { background: transparent; }
        main::-webkit-scrollbar-thumb {
          background: hsl(var(--border));
          border-radius: var(--r-pill);
        }
        main::-webkit-scrollbar-thumb:hover { background: hsl(var(--muted-foreground) / 0.5); }
"#;

// ---- 书库切换（手写台 / AI 自动写作） ----

/// 与 React 版同名键；缺省 manual。
const LIBRARY_KEY: &str = "nm:bookshelf-library";

fn read_stored_library() -> &'static str {
    let value = web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(LIBRARY_KEY).ok().flatten());
    match value.as_deref() {
        Some("auto") => "auto",
        _ => "manual",
    }
}

fn write_stored_library(value: &str) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(LIBRARY_KEY, value);
    }
}

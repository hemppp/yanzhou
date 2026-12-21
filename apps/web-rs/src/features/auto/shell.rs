//! Auto 模式专用工作台壳（对应 React 版 `AutoWriteWorkbench.tsx`）。
//!
//! 布局（三栏常驻，左右可拖拽 / 可收起）：
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────┐
//! │ 顶栏：返回书架 · 项目名 · 「AI 写作」徽标 · 对话/正文开合 · 设置 │
//! ├──────────────┬────────────────────────────┬──────────────────┤
//! │ 左：对话流    │ 中：看板                    │ 右：正文          │
//! │ AiChatPanel  │ 气泡/标签行 + auto_panel()  │ 章节选择 + 编辑器 │
//! ├──────────────┴────────────────────────────┴──────────────────┤
//! │ 底：当前阶段 · 当前看板 · 章节数 / 总字数                       │
//! └──────────────────────────────────────────────────────────────┘
//! ```
//!
//! 与 React 版的差异（本批次的边界）：
//! - 中间看板用「一排气泡/标签按钮」直接切换，未做 TabBar 的「单击预览 /
//!   双击固定 / 关闭 / 拖拽重排」——那些属于多标签编辑器组的语义，本批次只要
//!   「点选切换下方内容」，默认停在「流水线」。
//! - 右栏**已接编辑器**：复用 `features::editor::EditorHost` + 章节下拉，
//!   自动保存沿用 `PUT /chapters/:id`（content + wordCount），与手写台同一口径。
//!   若宿主不希望 Auto 模式写入正文，可把 `ChapterEditorPane` 换成
//!   [`super::manuscript::ManuscriptPanel`]（只读）——面板签名相同，见该文件头注释。
//! - 左栏收起时用 `display:none` 隐藏而不是卸载，保留对话草稿与滚动位置
//!   （与 `ResizableDock` 的收起策略一致）。
//!
//! 宽度持久化：左栏用 [`crate::features::shell::ResizableSidebar`]、右栏用
//! [`crate::features::shell::ResizableDock`]，两者都内建 localStorage 记忆。
//! 键前缀 `nm:web-rs:auto:*`，与手写台互不干扰。

// 协调者按 project.mode 接线前，`AutoWorkbench` 尚未被调用；
// 其内部组件与 helper 在可达性分析里都是「未使用」，显式豁免。
#![allow(dead_code)]

use std::collections::HashMap;

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::Icon;
use crate::features::ai::AiChatPanel;
use crate::features::editor::{EditorChange, EditorHost};
use crate::features::shell::{ResizableDock, ResizableSidebar};
use crate::features::writing::api::{update_chapter, UpdateChapterBody};
use crate::features::writing::models::Chapter;
use crate::services::ApiError;

use super::api::{fetch_chapters, fetch_pipeline, stage_label};
use super::ui::fmt_num;
use super::{auto_panel, PANELS};

/// Auto 工作台壳。
///
/// 协调者按 `project.mode == auto` 挂载本组件；`project_name` 为空时回落「砚舟」。
#[component]
pub fn AutoWorkbench(project_id: String, project_name: String) -> impl IntoView {
    let project_name = if project_name.trim().is_empty() {
        "砚舟".to_string()
    } else {
        project_name
    };

    // 左右栏开合。左栏用 RwSignal（自身没有 open 属性，用外层 display 切换）；
    // 右栏直接走 ResizableDock 的 open。
    let left_open = RwSignal::new(true);
    let (right_open, set_right_open) = signal(true);

    // 中间看板：默认「流水线」（与 React 版 AUTO_WORKBENCH_PANELS 第一项一致）。
    let active = RwSignal::new("pipeline".to_string());
    let pid_store = StoredValue::new(project_id.clone());

    let left_storage = format!("nm:web-rs:auto:left:{project_id}");
    let right_storage = format!("nm:web-rs:auto:right:{project_id}");
    let chat_pid = project_id.clone();
    let editor_pid = project_id.clone();
    let footer_pid = project_id.clone();

    view! {
        <div class="shell-root">
            // ── 顶栏 ────────────────────────────────────────────────
            <header class="shell-topbar" role="banner">
                <div class="shell-topbar-left flex min-w-0 items-center gap-2">
                    <a
                        href="/bookshelf"
                        class="nm-btn-apple-icon-sm"
                        title="返回书架"
                        aria-label="返回书架"
                    >
                        <Icon name="arrow-left" size=15/>
                    </a>
                    <span class="shell-topbar-title" title=project_name.clone()>
                        {project_name.clone()}
                    </span>
                    <span
                        class="flex shrink-0 items-center gap-1.5 rounded-full bg-primary/10 px-2 py-0.5 text-xs text-primary"
                        title="当前项目模式：AI 写作"
                    >
                        <span
                            class="inline-block shrink-0 rounded-full bg-primary/80"
                            style="width:5px;height:5px"
                            aria-hidden="true"
                        ></span>
                        "AI 写作"
                    </span>
                </div>

                // `.shell-topbar` 是 1fr auto 1fr 三列网格，中间留空。
                <div></div>

                <div class="shell-topbar-right">
                    <button
                        type="button"
                        class="shell-topbar-text-btn"
                        title=move || {
                            if left_open.get() { "收起对话栏" } else { "展开对话栏" }
                        }
                        aria-label=move || {
                            if left_open.get() { "收起对话栏" } else { "展开对话栏" }
                        }
                        aria-pressed=move || left_open.get()
                        on:click=move |_| left_open.update(|open| *open = !*open)
                    >
                        <Icon name="message-square" size=13/>
                        <span>"对话"</span>
                    </button>
                    <button
                        type="button"
                        class="shell-topbar-text-btn"
                        title=move || {
                            if right_open.get() { "收起正文栏" } else { "展开正文栏" }
                        }
                        aria-label=move || {
                            if right_open.get() { "收起正文栏" } else { "展开正文栏" }
                        }
                        aria-pressed=move || right_open.get()
                        on:click=move |_| set_right_open.update(|open| *open = !*open)
                    >
                        <Icon name="book-open" size=13/>
                        <span>"正文"</span>
                    </button>
                    <span class="shell-topbar-divider" aria-hidden="true"></span>
                    <a
                        href="/settings"
                        class="nm-btn-apple-icon-sm"
                        title="设置"
                        aria-label="设置"
                        on:click=move |_| crate::features::settings::remember_settings_return_path()
                    >
                        <Icon name="settings" size=15/>
                    </a>
                </div>
            </header>

            // ── 三栏主体 ────────────────────────────────────────────
            <main class="shell-main">
                <div class="flex h-full min-h-0 w-full">
                    // 左：自动写作对话流。收起时隐藏不卸载，保留草稿。
                    <div
                        class="flex h-full min-h-0 shrink-0"
                        style=move || if left_open.get() { "" } else { "display: none" }
                    >
                        <ResizableSidebar
                            storage_key=left_storage
                            default_width=300.0
                            min_width=220.0
                            max_width=560.0
                        >
                            <div class="h-full min-h-0">
                                <AiChatPanel project_id=chat_pid/>
                            </div>
                        </ResizableSidebar>
                    </div>

                    // 中：看板。顶部气泡/标签行，下方是当前看板内容。
                    <section
                        class="flex min-w-0 flex-1 flex-col overflow-hidden"
                        aria-label="AI 写作看板"
                    >
                        <div
                            class="flex shrink-0 items-center gap-1.5 overflow-x-auto border-b border-border/60 px-2 py-1.5"
                            role="tablist"
                            aria-label="工作台看板"
                        >
                            {PANELS
                                .iter()
                                .map(|(key, label)| {
                                    let key = key.to_string();
                                    let label = label.to_string();
                                    let key_for_class = key.clone();
                                    let key_for_aria = key.clone();
                                    let key_for_click = key.clone();
                                    view! {
                                        <button
                                            type="button"
                                            role="tab"
                                            class=move || {
                                                if active.get() == key_for_class {
                                                    "shrink-0 whitespace-nowrap rounded-full bg-primary px-3 py-1 text-xs text-primary-foreground"
                                                } else {
                                                    "shrink-0 whitespace-nowrap rounded-full border border-border/60 px-3 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                                                }
                                            }
                                            aria-selected=move || active.get() == key_for_aria
                                            on:click=move |_| active.set(key_for_click.clone())
                                        >
                                            {label}
                                        </button>
                                    }
                                })
                                .collect_view()}
                        </div>

                        <div class="min-h-0 flex-1 overflow-hidden">
                            {move || {
                                let key = active.get();
                                let pid = pid_store.get_value();
                                auto_panel(&key, pid).unwrap_or_else(|| {
                                    view! {
                                        <div class="p-6 text-sm text-muted-foreground">
                                            "这个看板暂不可用。"
                                        </div>
                                    }
                                    .into_any()
                                })
                            }}
                        </div>
                    </section>

                    // 右：正文阅读 / 编辑。收起后仍保持挂载（ResizableDock 只隐藏不卸载），
                    // 避免切回时丢失编辑器状态与滚动位置。
                    <ResizableDock
                        storage_key=right_storage
                        open=right_open
                        default_width=380.0
                        min_width=280.0
                        max_width=820.0
                    >
                        <ChapterEditorPane project_id=editor_pid/>
                    </ResizableDock>
                </div>
            </main>

            // ── 底部细条（28px）─────────────────────────────────────
            <WorkbenchFooter project_id=footer_pid active=active/>
        </div>
    }
}

/// 右栏：章节选择 + 正文编辑器。
///
/// 自动保存口径与手写台（`pages/project.rs`）一致：编辑器防抖回调 →
/// `PUT /chapters/:id`（content + wordCount）。这里不复制章节 CRUD，
/// 新建 / 删除 / 排序仍回手写台或章节面板。
///
/// ★ 切章时必须**重挂** `EditorHost`：引擎的 `chapterId` 在挂载时固定，
///   不重挂会把新章的编辑写回旧章。视图层用 `selected` 作为 key 的等价物
///   （`match selected` 返回不同子树），因此切章会销毁旧引擎再挂新引擎。
#[component]
fn ChapterEditorPane(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);

    let chapters = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move {
            if pid.is_empty() {
                return Ok(Vec::<Chapter>::new());
            }
            let mut list = fetch_chapters(&pid).await?;
            list.sort_by_key(|chapter| chapter.order);
            Ok::<_, ApiError>(list)
        }
    });

    let selected = RwSignal::new(None::<String>);
    let content = RwSignal::new(String::new());
    let loaded = RwSignal::new(None::<String>);
    // 已落库 / 正在编辑的正文缓存：切章回来时优先取它，避免用资源里的旧快照覆盖刚写的字。
    // （资源只在 tick 变化时重取，本地编辑不会自动回写资源。）
    let drafts = StoredValue::new(HashMap::<String, String>::new());
    // 最近一次已落库的 HTML（切章时同步为新章的正文，避免拿上一章的去重基准）。
    let last_saved = RwSignal::new(String::new());

    // 首次加载 / 章被删后回落：默认停在**最后一章**（AI 长跑刚交付的那章）。
    Effect::new(move |_| {
        let Some(Ok(list)) = chapters.get() else { return };
        if list.is_empty() {
            selected.set(None);
            return;
        }
        let still_exists = selected
            .get_untracked()
            .map(|id| list.iter().any(|chapter| chapter.id == id))
            .unwrap_or(false);
        if !still_exists {
            if let Some(last) = list.last() {
                selected.set(Some(last.id.clone()));
            }
        }
    });

    // 选中章 → 灌入编辑器。`drafts` 里的本地编辑优先于服务端快照。
    Effect::new(move |_| {
        let Some(id) = selected.get() else {
            loaded.set(None);
            content.set(String::new());
            return;
        };
        if loaded.get_untracked().as_deref() == Some(id.as_str()) {
            return;
        }
        let Some(Ok(list)) = chapters.get() else { return };
        let Some(chapter) = list.iter().find(|chapter| chapter.id == id) else { return };
        let html = drafts
            .with_value(|map| map.get(&id).cloned())
            .unwrap_or_else(|| chapter.content.clone());
        last_saved.set(html.clone());
        content.set(html);
        loaded.set(Some(id));
    });

    let saving = RwSignal::new(false);
    let save_error = RwSignal::new(None::<String>);

    let on_change = Callback::new(move |change: EditorChange| {
        if change.composing || change.chapter_id.is_empty() {
            return;
        }
        if last_saved.get_untracked() == change.html {
            return;
        }
        let pid = pid.get_value();
        if pid.is_empty() {
            return;
        }
        let chapter_id = change.chapter_id.clone();
        let html = change.html.clone();
        let words = change.text_length as i64;

        // 本地缓存先落，切章不丢字；随后再异步写库。
        drafts.update_value(|map| {
            map.insert(chapter_id.clone(), html.clone());
        });
        last_saved.set(html.clone());
        saving.set(true);
        save_error.set(None);

        spawn_local(async move {
            let body = UpdateChapterBody {
                content: Some(html.clone()),
                word_count: Some(words),
                ..Default::default()
            };
            match update_chapter(&pid, &chapter_id, &body).await {
                Ok(_) => {}
                Err(err) => {
                    // 失败：撤销「已保存」标记，下次输入会重试。
                    if last_saved.get_untracked() == html {
                        last_saved.set(String::new());
                    }
                    save_error.set(Some(format!("{}：{}", err.code, err.message)));
                    crate::components::push_toast(
                        crate::components::ToastKind::Error,
                        format!("正文保存失败：{}", err.message),
                    );
                }
            }
            saving.set(false);
        });
    });

    let loading = Signal::derive(move || chapters.get().is_none());

    view! {
        <div class="flex h-full min-h-0 flex-col bg-background text-foreground">
            // 章节选择条
            <div class="flex h-[34px] shrink-0 items-center gap-2 border-b border-border/60 px-3">
                <span class="shrink-0 text-xs font-semibold text-tone">"正文"</span>
                <select
                    class="min-w-0 flex-1 cursor-pointer truncate border-0 bg-transparent text-xs text-muted-foreground outline-none"
                    title="切换查看 / 编辑已交付的章节"
                    prop:value=move || selected.get().unwrap_or_default()
                    on:change=move |ev| selected.set(Some(event_target_value(&ev)))
                >
                    {move || match chapters.get() {
                        Some(Ok(list)) => list
                            .into_iter()
                            .map(|chapter| {
                                let value = chapter.id.clone();
                                let title = if chapter.title.trim().is_empty() {
                                    "（无标题）".to_string()
                                } else {
                                    chapter.title.clone()
                                };
                                let label = format!(
                                    "第 {} 章 · {} 字 · {}",
                                    chapter.order,
                                    fmt_num(chapter.word_count.max(0)),
                                    title
                                );
                                view! { <option value=value>{label}</option> }
                            })
                            .collect_view()
                            .into_any(),
                        Some(Err(err)) if err.status == 503 => view! {
                            <option value="">"AI 写作服务未启动"</option>
                        }
                        .into_any(),
                        _ => view! { <option value="">"加载章节…"</option> }.into_any(),
                    }}
                </select>
                <button
                    type="button"
                    class="shrink-0 rounded px-1.5 py-0.5 text-xs text-muted-foreground hover:bg-muted"
                    title="刷新章节列表"
                    aria-label="刷新章节列表"
                    on:click=move |_| tick.update(|n| *n += 1)
                >
                    {move || if loading.get() { "刷新中…" } else { "刷新" }}
                </button>
                <span
                    class=move || {
                        if save_error.get().is_some() {
                            "shrink-0 text-xs text-destructive"
                        } else if saving.get() {
                            "shrink-0 text-xs text-muted-foreground"
                        } else {
                            "shrink-0 text-xs text-muted-foreground/70"
                        }
                    }
                    title=move || save_error.get().unwrap_or_else(|| {
                        if saving.get() { "正在保存…".into() } else { "已保存".into() }
                    })
                >
                    {move || {
                        if save_error.get().is_some() {
                            "保存失败".to_string()
                        } else if saving.get() {
                            "保存中…".to_string()
                        } else {
                            "已保存".to_string()
                        }
                    }}
                </span>
            </div>

            <div class="min-h-0 flex-1 overflow-hidden">
                {move || match selected.get() {
                    None => view! {
                        <div class="flex h-full items-center justify-center px-4 text-center">
                            <div>
                                <div class="text-sm font-medium text-foreground">"还没有章节"</div>
                                <p class="mt-2 text-xs leading-relaxed text-muted-foreground">
                                    "在左侧对智能体说明要写什么；流水线交付的章节会出现在这里，可直接阅读或编辑。"
                                </p>
                            </div>
                        </div>
                    }
                    .into_any(),
                    Some(chapter_id) => view! {
                        <div class="h-full min-h-0 px-2 py-2">
                            <EditorHost
                                content=content
                                chapter_id=chapter_id
                                on_change=on_change
                                placeholder="AI 写出的正文会出现在这里，也可以直接编辑…".to_string()
                            />
                        </div>
                    }
                    .into_any(),
                }}
            </div>
        </div>
    }
}

/// 底部 28px 细条：当前阶段 / 当前看板 / 章节数与总字数。
///
/// 数据独立取一份（流水线 + 章节）；右侧「刷新」重新拉取。
/// 没有复用 `BottomPanel`：那是可展开的问题清单/快捷短语区，Auto 工作台
/// 只需要一条只读状态文本，自绘更贴近 React 版的 `footer` 26/28px 条。
#[component]
fn WorkbenchFooter(project_id: String, active: RwSignal<String>) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let tick = RwSignal::new(0u32);

    let status = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move { fetch_pipeline(&pid).await }
    });
    let chapters = LocalResource::new(move || {
        let _ = tick.get();
        let pid = pid.get_value();
        async move { fetch_chapters(&pid).await }
    });

    let stage_text = Signal::derive(move || match status.get() {
        None => "读取中…".to_string(),
        Some(Err(_)) => "服务未启动".to_string(),
        Some(Ok(status)) => status
            .view
            .map(|view| {
                if view.stage_label.trim().is_empty() {
                    stage_label(&view.stage).to_string()
                } else {
                    view.stage_label
                }
            })
            .unwrap_or_else(|| "未开始".to_string()),
    });

    let chapter_summary = Signal::derive(move || match chapters.get() {
        Some(Ok(list)) => {
            let count = list.len();
            let words: i64 = list.iter().map(|chapter| chapter.word_count.max(0)).sum();
            (count, words)
        }
        _ => (0usize, 0i64),
    });

    view! {
        <footer
            class="dock-bottom-bar shrink-0 border-t border-border/60 bg-muted/20"
            role="contentinfo"
            aria-label="工作台状态"
        >
            <span class="flex min-w-0 items-center gap-2">
                <span
                    class="inline-block shrink-0 rounded-full bg-primary/80"
                    style="width:6px;height:6px"
                    aria-hidden="true"
                ></span>
                <span class="truncate">
                    "AI 写作 · 阶段：" {move || stage_text.get()}
                </span>
                <span class="text-muted-foreground/50" aria-hidden="true">"·"</span>
                <span class="truncate">
                    "当前看板：" {move || panel_label(&active.get())}
                </span>
            </span>
            <span class="flex shrink-0 items-center gap-3">
                <span>{move || {
                    let (count, words) = chapter_summary.get();
                    format!("共 {count} 章 · 总 {} 字", fmt_num(words))
                }}</span>
                <button
                    type="button"
                    class="rounded px-1.5 py-0.5 text-xs text-muted-foreground hover:bg-muted hover:text-foreground"
                    title="刷新阶段与章节统计"
                    aria-label="刷新阶段与章节统计"
                    on:click=move |_| tick.update(|n| *n += 1)
                >
                    "刷新"
                </button>
            </span>
        </footer>
    }
}

/// 看板 key → 中文标签（未知 key 原样显示）。
fn panel_label(key: &str) -> String {
    PANELS
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| key.to_string())
}

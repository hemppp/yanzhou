//! 章节栏：列表 / 新建 / 切换 / 重命名 / 软删除 / 回收站还原 / 重排。
//!
//! 章节正文编辑由 editor 模块负责；这里只消费章节元数据。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};
use crate::services::ApiError;

use super::api::{
    create_chapter, delete_chapter, empty_trash, hard_delete_chapter, list_chapters, list_trash,
    reorder_chapters, restore_chapter, update_chapter, CreateChapterBody, UpdateChapterBody,
};
use super::models::Chapter;
use super::ui::{format_timestamp, InlineError};

#[component]
pub fn ChaptersPanel(
    project_id: String,
    /// 与 editor 共享的当前章节；未传入时面板内部维护。
    #[prop(optional)]
    selected: Option<RwSignal<Option<String>>>,
    /// 项目页那份章节列表资源；传入后本面板的增删改重排会作用到同一份数据，
    /// 编辑器才能立刻看到新章节（不传则面板自己拉一份）。
    #[prop(optional)]
    chapters_shared: Option<LocalResource<Result<Vec<Chapter>, ApiError>>>,
) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let selected = selected.unwrap_or_else(|| RwSignal::new(None));
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    // 点章节 = 切到正文：先选中，再把编辑区标签聚焦（关掉了就重新打开）。
    // 只改 `selected` 的话，编辑区标签被关掉或在别的标签后面时，用户点完
    // 看不到任何变化 —— 这是「点章节没跳转」的直接原因。
    let open_chapter = move |id: String| {
        selected.set(Some(id));
        crate::features::shell::open_panel("editor");
    };

    let chapters = chapters_shared.unwrap_or_else(|| {
        LocalResource::new(move || {
            let pid = project_id.get_value();
            async move { list_chapters(&pid).await }
        })
    });

    let (show_trash, set_show_trash) = signal(false);
    let trash = LocalResource::new(move || {
        let open = show_trash.get();
        let pid = project_id.get_value();
        async move {
            if open {
                list_trash(&pid).await
            } else {
                Ok(Vec::new())
            }
        }
    });

    // ---- 新建 ----
    let (creating, set_creating) = signal(false);
    let (new_title, set_new_title) = signal(String::new());
    let submit_create = move |_| {
        let title = new_title.get_untracked().trim().to_string();
        if title.is_empty() {
            error.set(Some("请输入章节名".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let next_order = chapters
            .get_untracked()
            .and_then(|result| result.ok())
            .map(|list| list.iter().map(|c| c.order).max().unwrap_or(0) + 1)
            .unwrap_or(1);
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = CreateChapterBody {
                project_id: pid.clone(),
                title,
                content: Some(String::new()),
                order: next_order,
                word_count: Some(0),
                summary: None,
                status: Some("draft".into()),
                label: None,
                pov: None,
            };
            match create_chapter(&pid, &body).await {
                Ok(chapter) => {
                    set_new_title.set(String::new());
                    set_creating.set(false);
                    chapters.refetch();
                    // 新建后直接切到正文，省得再点一次。
                    open_chapter(chapter.id);
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    // ---- 重命名 ----
    let editing = RwSignal::new(None::<String>);
    let edit_title = RwSignal::new(String::new());
    let on_rename = Callback::new(move |(id, title): (String, String)| {
        let title = title.trim().to_string();
        if title.is_empty() {
            error.set(Some("章节名不能为空".into()));
            return;
        }
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = UpdateChapterBody { title: Some(title), ..Default::default() };
            match update_chapter(&pid, &id, &body).await {
                Ok(_) => {
                    editing.set(None);
                    chapters.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 删除（软删除 → 回收站） ----
    let on_delete = Callback::new(move |id: String| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match delete_chapter(&pid, &id).await {
                Ok(_) => {
                    if selected.get_untracked().as_deref() == Some(id.as_str()) {
                        selected.set(None);
                    }
                    chapters.refetch();
                    trash.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 重排 ----
    let on_move = Callback::new(move |(id, delta): (String, i32)| {
        let Some(Ok(list)) = chapters.get_untracked() else {
            return;
        };
        let mut ids: Vec<String> = list.iter().map(|c| c.id.clone()).collect();
        let Some(index) = ids.iter().position(|item| item == &id) else {
            return;
        };
        let target = index as i32 + delta;
        if target < 0 || target as usize >= ids.len() {
            return;
        }
        ids.swap(index, target as usize);
        let anchor = ids.first().cloned().unwrap_or_default();
        if anchor.is_empty() {
            return;
        }
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match reorder_chapters(&pid, &anchor, ids).await {
                Ok(_) => chapters.refetch(),
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    // ---- 回收站 ----
    let on_restore = Callback::new(move |id: String| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match restore_chapter(&pid, &id).await {
                Ok(_) => {
                    chapters.refetch();
                    trash.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    let on_hard_delete = Callback::new(move |id: String| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match hard_delete_chapter(&pid, &id).await {
                Ok(_) => trash.refetch(),
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    let on_empty = Callback::new(move |_: ()| {
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match empty_trash(&pid).await {
                Ok(_) => trash.refetch(),
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    });

    let toggle_trash = move |_| {
        let open = !show_trash.get_untracked();
        set_show_trash.set(open);
        if open {
            trash.refetch();
        }
    };

    view! {
        <div class="sidebar-chapter-panel h-full flex flex-col font-[Inter,sans-serif]" aria-label="章节侧边栏">
            <div class="flex h-[33px] shrink-0 items-center justify-between px-3">
                <span class="flex items-center gap-1.5 text-[11px] font-semibold text-tone">
                    "章节"
                </span>
                <span class="mc-num rounded-chip px-1.5 py-0.5 text-[10px] text-tone-2">
                    {move || match chapters.get() {
                        Some(Ok(list)) => list.len().to_string(),
                        _ => "—".to_string(),
                    }}
                </span>
            </div>

            <InlineError message=error/>

            <div class="flex-1 overflow-y-auto mc-scrollbar py-3">
                {move || match chapters.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                    Some(Ok(list)) if list.is_empty() => view! {
                        <EmptyState
                            title="尚未创建章节".to_string()
                            hint="点击下方「新建章节」开始第一章".to_string()
                        />
                    }.into_any(),
                    Some(Ok(list)) => view! {
                        <div class="space-y-1 px-2">
                            {list.into_iter().map(|chapter| view! {
                                <ChapterRow
                                    chapter=chapter
                                    selected=selected
                                    editing=editing
                                    edit_title=edit_title
                                    busy=busy
                                    on_rename=on_rename
                                    on_delete=on_delete
                                    on_move=on_move
                                    on_open=Callback::new(move |id: String| open_chapter(id))
                                />
                            }).collect_view()}
                        </div>
                    }.into_any(),
                }}
            </div>

            <div class="shrink-0 border-t px-3 py-2" style="border-color: hsl(var(--paper-line, var(--border)))">
                <Show when=move || creating.get()>
                    <div class="mb-2 space-y-2 animate-slide-up">
                        <input
                            class="w-full rounded-md border border-input bg-background px-2.5 py-1.5 text-[11px] outline-none focus:ring-2 focus:ring-ring"
                            placeholder="章节名"
                            prop:value=move || new_title.get()
                            on:input=move |ev| set_new_title.set(event_target_value(&ev))
                            on:keydown=move |ev| {
                                if ev.key() == "Enter" {
                                    submit_create(());
                                }
                            }
                        />
                        <div class="flex items-center gap-1.5">
                            <button
                                class="nm-btn-apple nm-btn-apple-primary flex-1 justify-center text-[11px] py-1.5"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create(())
                            >
                                {move || if busy.get() { "创建中…" } else { "创建章节" }}
                            </button>
                            <button
                                class="nm-btn-apple-icon-sm"
                                aria-label="取消新建"
                                title="取消新建"
                                on:click=move |_| {
                                    set_creating.set(false);
                                    set_new_title.set(String::new());
                                }
                            >
                                "✕"
                            </button>
                        </div>
                    </div>
                </Show>
                <div class="flex items-center gap-1.5">
                    <button
                        class="nm-btn-apple nm-btn-apple-secondary flex-1 justify-center text-[11px] py-2"
                        title="新建章节"
                        aria-label="新建章节"
                        on:click=move |_| set_creating.update(|v| *v = !*v)
                    >
                        <span>"＋ 新建章节"</span>
                    </button>
                    <button
                        class="nm-btn-apple-icon-sm shrink-0"
                        aria-label="回收站"
                        title="回收站"
                        on:click=toggle_trash
                    >
                        "🗑"
                    </button>
                </div>
            </div>

            <Show when=move || show_trash.get()>
                <div class="nm-modal-overlay" role="presentation" on:click=move |_| set_show_trash.set(false)>
                    <div
                        class="nm-modal-card w-[520px] max-w-[calc(100vw-32px)] max-h-[70vh] flex flex-col"
                        role="dialog"
                        aria-label="回收站"
                        on:click=move |ev| ev.stop_propagation()
                    >
                        <div class="nm-modal-header flex items-center gap-2">
                            <h2 class="nm-modal-title flex-1">"回收站"</h2>
                            <button
                                class="text-[10px] px-2 py-1 rounded-xl transition-colors hover:bg-[hsl(var(--cinnabar-pale)/0.6)] disabled:opacity-40"
                                title="清空回收站"
                                aria-label="清空回收站"
                                disabled=move || busy.get() || trash.get().map(|r| r.map(|l| l.is_empty()).unwrap_or(true)).unwrap_or(true)
                                on:click=move |_| on_empty.run(())
                            >
                                "清空"
                            </button>
                            <button class="nm-modal-close" aria-label="关闭" on:click=move |_| set_show_trash.set(false)>
                                "✕"
                            </button>
                        </div>
                        <div class="nm-modal-body flex-1 overflow-y-auto px-2 py-2 space-y-1.5">
                            {move || match trash.get() {
                                None => view! { <Spinner/> }.into_any(),
                                Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                                Some(Ok(list)) if list.is_empty() => view! {
                                    <div class="py-8 text-center">
                                        <div class="text-3xl mb-2 opacity-50">"🗑️"</div>
                                        <p class="text-[11px] text-muted-foreground">"回收站为空"</p>
                                    </div>
                                }.into_any(),
                                Some(Ok(list)) => view! {
                                    <div class="space-y-1.5">
                                        {list.into_iter().map(|chapter| {
                                            let id_restore = chapter.id.clone();
                                            let id_hard = chapter.id.clone();
                                            view! {
                                                <div class="nm-modal-item flex items-center gap-2 rounded-lg px-2 py-1.5">
                                                    <div class="flex-1 min-w-0">
                                                        <div class="text-[11px] font-medium truncate">
                                                            {if chapter.title.is_empty() { "未命名章节".to_string() } else { chapter.title.clone() }}
                                                        </div>
                                                        <div class="text-[10px] mt-0.5 flex items-center gap-2 text-muted-foreground">
                                                            <span>{format!("{} 字", chapter.word_count)}</span>
                                                            <span>{chapter.deleted_at.map(format_timestamp).unwrap_or_else(|| "—".into())}</span>
                                                        </div>
                                                    </div>
                                                    <button
                                                        class="shrink-0 flex items-center gap-1 px-2 py-1 text-[10px] rounded-xl transition-colors hover:bg-[hsl(var(--willow-pale)/0.7)] disabled:opacity-40"
                                                        title="还原章节"
                                                        aria-label="还原章节"
                                                        disabled=move || busy.get()
                                                        on:click=move |_| on_restore.run(id_restore.clone())
                                                    >
                                                        "还原"
                                                    </button>
                                                    <button
                                                        class="shrink-0 p-1 rounded-xl transition-colors hover:bg-[hsl(var(--cinnabar-pale)/0.7)] disabled:opacity-40 text-destructive"
                                                        title="彻底删除"
                                                        aria-label="彻底删除"
                                                        disabled=move || busy.get()
                                                        on:click=move |_| on_hard_delete.run(id_hard.clone())
                                                    >
                                                        "删除"
                                                    </button>
                                                </div>
                                            }
                                        }).collect_view()}
                                    </div>
                                }.into_any(),
                            }}
                        </div>
                        <div class="nm-modal-footer" style="justify-content: flex-start">
                            <span class="text-[10px] text-muted-foreground">
                                "软删除的章节可随时还原；「删除」将永久移除。"
                            </span>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn ChapterRow(
    chapter: Chapter,
    selected: RwSignal<Option<String>>,
    editing: RwSignal<Option<String>>,
    edit_title: RwSignal<String>,
    busy: RwSignal<bool>,
    on_rename: Callback<(String, String)>,
    on_delete: Callback<String>,
    on_move: Callback<(String, i32)>,
    /// 点击行 → 切到该章正文（选中 + 聚焦编辑区）。
    on_open: Callback<String>,
) -> impl IntoView {
    // 行内事件闭包只捕获 Copy 值（StoredValue / signal / Callback），
    // 避免 view 的 children 闭包退化成正 FnOnce。
    let id = StoredValue::new(chapter.id.clone());
    let title = if chapter.title.is_empty() {
        "未命名章节".to_string()
    } else {
        chapter.title.clone()
    };
    let title_store = StoredValue::new(title.clone());
    let title_view = title.clone();
    let status = chapter.status_label().to_string();
    let words = chapter.word_count;
    let order = chapter.order;
    let label = chapter.label.clone();

    let start_edit = move |_| {
        edit_title.set(title_store.get_value());
        editing.set(Some(id.get_value()));
    };
    let save_edit = move |_| {
        on_rename.run((id.get_value(), edit_title.get_untracked()));
    };

    view! {
        <div
            class=move || {
                let active = selected.get().as_deref() == Some(id.get_value().as_str());
                if active {
                    "sidebar-chapter-item group flex w-full items-center gap-1 rounded-chip px-2 py-1.5 text-left cursor-pointer transition-colors bg-[hsl(var(--paper-hover,var(--muted)))]"
                } else {
                    "sidebar-chapter-item group flex w-full items-center gap-1 rounded-chip px-2 py-1.5 text-left cursor-pointer transition-colors hover:bg-paper-hover hover:bg-muted"
                }
            }
            on:click=move |_| on_open.run(id.get_value())
        >
            <span class="mc-num shrink-0 text-[10px] text-tone-3">{order}</span>

            <Show
                when=move || editing.get().as_deref() == Some(id.get_value().as_str())
                fallback=move || view! {
                    <div class="flex-1 min-w-0">
                        <div class="truncate text-[12px] font-medium">{title_view.clone()}</div>
                        <div class="mt-0.5 flex items-center gap-1.5 text-[10px] text-muted-foreground">
                            <span>{format!("{} 字", words)}</span>
                            <span class="rounded px-1 bg-muted/70">{status.clone()}</span>
                            {label.clone().map(|value| view! {
                                <span class="rounded px-1 bg-muted/70 truncate max-w-[64px]">{value}</span>
                            })}
                        </div>
                    </div>
                }
            >
                <div class="flex-1 min-w-0">
                    <input
                        class="w-full rounded-md border border-input bg-background px-1.5 py-0.5 text-[11px] outline-none focus:ring-2 focus:ring-ring"
                        prop:value=move || edit_title.get()
                        on:input=move |ev| edit_title.set(event_target_value(&ev))
                        on:click=move |ev| ev.stop_propagation()
                        on:keydown=move |ev| {
                            if ev.key() == "Enter" {
                                on_rename.run((id.get_value(), edit_title.get_untracked()));
                            } else if ev.key() == "Escape" {
                                editing.set(None);
                            }
                        }
                    />
                    <div class="mt-1 flex items-center gap-1">
                        <button
                            class="rounded px-1.5 py-0.5 text-[10px] bg-primary text-primary-foreground disabled:opacity-40"
                            disabled=move || busy.get()
                            on:click=move |ev| { ev.stop_propagation(); save_edit(()); }
                        >
                            "保存"
                        </button>
                        <button
                            class="rounded px-1.5 py-0.5 text-[10px] hover:bg-muted"
                            on:click=move |ev| { ev.stop_propagation(); editing.set(None); }
                        >
                            "取消"
                        </button>
                    </div>
                </div>
            </Show>

            <div class="flex shrink-0 items-center gap-0.5 opacity-0 group-hover:opacity-100">
                <button
                    class="rounded p-0.5 text-[10px] hover:bg-muted"
                    title="上移"
                    aria-label="上移"
                    on:click=move |ev| { ev.stop_propagation(); on_move.run((id.get_value(), -1)); }
                >
                    "↑"
                </button>
                <button
                    class="rounded p-0.5 text-[10px] hover:bg-muted"
                    title="下移"
                    aria-label="下移"
                    on:click=move |ev| { ev.stop_propagation(); on_move.run((id.get_value(), 1)); }
                >
                    "↓"
                </button>
                <button
                    class="rounded p-0.5 text-[10px] hover:bg-muted"
                    title="重命名"
                    aria-label="重命名"
                    on:click=move |ev| { ev.stop_propagation(); start_edit(()); }
                >
                    "✎"
                </button>
                <button
                    class="rounded p-0.5 text-[10px] text-destructive hover:bg-destructive/10"
                    title="移入回收站"
                    aria-label="移入回收站"
                    on:click=move |ev| { ev.stop_propagation(); on_delete.run(id.get_value()); }
                >
                    "✕"
                </button>
            </div>
        </div>
    }
}

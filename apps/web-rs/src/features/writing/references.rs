//! 参考书面板：列表 / 创建 / 编辑 / 删除。
//!
//! 对照阅读界面由 editor 模块负责；这里管理参考书元数据与正文。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};

use super::api::{
    create_reference, delete_reference, list_references, update_reference, CreateReferenceBody,
    UpdateReferenceBody,
};
use super::ui::{parse_i64_or, trim_opt, InlineError};

#[component]
pub fn ReferencesPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let books = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_references(&pid).await }
    });

    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let (new_title, set_new_title) = signal(String::new());
    let (new_author, set_new_author) = signal(String::new());
    let (new_source, set_new_source) = signal(String::new());
    let (new_content, set_new_content) = signal(String::new());

    let submit_create = move |_| {
        let title = new_title.get_untracked().trim().to_string();
        if title.is_empty() {
            error.set(Some("参考书标题不能为空".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let body = CreateReferenceBody {
            project_id: pid.clone(),
            title,
            author: trim_opt(&new_author.get_untracked()),
            content: new_content.get_untracked(),
            chapters: Vec::new(),
            current_chapter: 0,
            source: trim_opt(&new_source.get_untracked()),
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match create_reference(&pid, &body).await {
                Ok(_) => {
                    set_new_title.set(String::new());
                    set_new_author.set(String::new());
                    set_new_source.set(String::new());
                    set_new_content.set(String::new());
                    books.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    let editing_id = RwSignal::new(None::<String>);
    let edit_title = RwSignal::new(String::new());
    let edit_author = RwSignal::new(String::new());
    let edit_source = RwSignal::new(String::new());
    let edit_content = RwSignal::new(String::new());
    let edit_current_chapter = RwSignal::new(String::new());

    view! {
        <div class="h-full flex flex-col">
            <div class="px-6 py-3 flex items-center gap-2 border-b border-border">
                <h2 class="text-sm font-semibold text-foreground">"参考书"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || match books.get() {
                        Some(Ok(list)) => format!("{} 本", list.len()),
                        _ => "…".to_string(),
                    }}
                </span>
            </div>

            <InlineError message=error/>

            <div class="flex-1 overflow-y-auto">
                <div class="max-w-3xl mx-auto px-6 py-5 space-y-4">
                    <div class="rounded-2xl border border-border bg-card p-4 space-y-2">
                        <div class="flex flex-wrap items-center gap-2">
                            <input
                                class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-3 py-1.5 text-sm outline-none focus:ring-2 focus:ring-ring"
                                placeholder="参考书标题 *"
                                prop:value=move || new_title.get()
                                on:input=move |ev| set_new_title.set(event_target_value(&ev))
                            />
                            <input
                                class="w-36 rounded-md border border-input bg-background px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="作者"
                                prop:value=move || new_author.get()
                                on:input=move |ev| set_new_author.set(event_target_value(&ev))
                            />
                            <input
                                class="w-36 rounded-md border border-input bg-background px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="来源 / 平台"
                                prop:value=move || new_source.get()
                                on:input=move |ev| set_new_source.set(event_target_value(&ev))
                            />
                        </div>
                        <textarea
                            class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                            rows="4"
                            placeholder="粘贴参考书正文（可留空，后续导入）"
                            prop:value=move || new_content.get()
                            on:input=move |ev| set_new_content.set(event_target_value(&ev))
                        ></textarea>
                        <div class="flex justify-end">
                            <button
                                class="nm-btn-apple nm-btn-apple-primary text-xs px-3 py-1.5 disabled:opacity-40"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create(())
                            >
                                {move || if busy.get() { "保存中…" } else { "添加参考书" }}
                            </button>
                        </div>
                    </div>

                    {move || match books.get() {
                        None => view! { <Spinner/> }.into_any(),
                        Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                        Some(Ok(list)) if list.is_empty() => view! {
                            <EmptyState
                                title="书架还没有参考书".to_string()
                                hint="添加一本参考书，写作时对照阅读".to_string()
                            />
                        }.into_any(),
                        Some(Ok(list)) => view! {
                            <div class="space-y-2">
                                {list.into_iter().map(|book| {
                                    let id_edit = book.id.clone();
                                    let id_show = book.id.clone();
                                    let id_save = book.id.clone();
                                    let id_delete = book.id.clone();
                                    let book_title = book.title.clone();
                                    let book_author = book.author.clone().unwrap_or_default();
                                    let book_source = book.source.clone().unwrap_or_default();
                                    let book_content = book.content.clone();
                                    let book_current = book.current_chapter;
                                    let chapter_count = book.chapters.len();

                                    view! {
                                        <div class="rounded-2xl border border-border bg-card p-3">
                                            <Show
                                                when=move || editing_id.get().as_deref() == Some(id_show.as_str())
                                                fallback=move || {
                                                    let author = book_author.clone();
                                                    let source = book_source.clone();
                                                    let content = book_content.clone();
                                                    let preview: String = content.chars().take(240).collect();
                                                    let preview_show = preview.clone();
                                                    let preview_view = preview.clone();
                                                    let start_edit = {
                                                        let book_title = book_title.clone();
                                                        let book_author = book_author.clone();
                                                        let book_source = book_source.clone();
                                                        let book_content = book_content.clone();
                                                        let id_edit = id_edit.clone();
                                                        move |ev: web_sys::MouseEvent| {
                                                            ev.stop_propagation();
                                                            edit_title.set(book_title.clone());
                                                            edit_author.set(book_author.clone());
                                                            edit_source.set(book_source.clone());
                                                            edit_content.set(book_content.clone());
                                                            edit_current_chapter.set(book_current.to_string());
                                                            editing_id.set(Some(id_edit.clone()));
                                                        }
                                                    };
                                                    view! {
                                                        <div class="flex items-start gap-2">
                                                            <div class="min-w-0 flex-1">
                                                                <div class="flex flex-wrap items-center gap-2">
                                                                    <span class="truncate text-sm font-semibold text-foreground">{book_title.clone()}</span>
                                                                    {(!author.is_empty()).then(|| view! { <span class="text-[11px] text-muted-foreground">{author.clone()}</span> })}
                                                                    {(!source.is_empty()).then(|| view! { <span class="rounded px-1.5 py-0.5 text-[10px] bg-muted text-muted-foreground">{source.clone()}</span> })}
                                                                </div>
                                                                <div class="mt-1 flex items-center gap-3 text-[10px] text-muted-foreground">
                                                                    <span>{format!("{} 章", chapter_count)}</span>
                                                                    <span>{format!("已读到第 {} 章", book_current + 1)}</span>
                                                                    <span>{format!("{} 字", content.chars().count())}</span>
                                                                </div>
                                                                <Show when=move || !preview_show.is_empty()>
                                                                    <p class="mt-1 whitespace-pre-wrap text-xs text-muted-foreground line-clamp-3">{preview_view.clone()}</p>
                                                                </Show>
                                                            </div>
                                                            <div class="flex shrink-0 items-center gap-1">
                                                                <button class="rounded px-1.5 py-0.5 text-[10px] hover:bg-muted" title="编辑" on:click=start_edit>
                                                                    "编辑"
                                                                </button>
                                                                <button
                                                                    class="rounded px-1.5 py-0.5 text-[10px] text-destructive hover:bg-destructive/10 disabled:opacity-40"
                                                                    title="删除"
                                                                    disabled=move || busy.get()
                                                                    on:click={
                                                                        let id = id_delete.clone();
                                                                        move |_| {
                                                                            let pid = project_id.get_value();
                                                                            let id = id.clone();
                                                                            busy.set(true);
                                                                            error.set(None);
                                                                            spawn_local(async move {
                                                                                match delete_reference(&pid, &id).await {
                                                                                    Ok(_) => books.refetch(),
                                                                                    Err(err) => error.set(Some(err.to_string())),
                                                                                }
                                                                                busy.set(false);
                                                                            });
                                                                        }
                                                                    }
                                                                >
                                                                    "删除"
                                                                </button>
                                                            </div>
                                                        </div>
                                                    }
                                                }
                                            >
                                                <div class="space-y-2">
                                                    <div class="flex flex-wrap items-center gap-2">
                                                        <input
                                                            class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-2 py-1 text-sm outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="参考书标题"
                                                            prop:value=move || edit_title.get()
                                                            on:input=move |ev| edit_title.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-32 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="作者"
                                                            prop:value=move || edit_author.get()
                                                            on:input=move |ev| edit_author.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-32 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="来源"
                                                            prop:value=move || edit_source.get()
                                                            on:input=move |ev| edit_source.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-28 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="读到第几章"
                                                            inputmode="numeric"
                                                            prop:value=move || edit_current_chapter.get()
                                                            on:input=move |ev| edit_current_chapter.set(event_target_value(&ev))
                                                        />
                                                    </div>
                                                    <textarea
                                                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                        rows="4"
                                                        placeholder="参考书正文"
                                                        prop:value=move || edit_content.get()
                                                        on:input=move |ev| edit_content.set(event_target_value(&ev))
                                                    ></textarea>
                                                    <div class="flex justify-end gap-2">
                                                        <button class="rounded border border-border px-2 py-1 text-[11px]" on:click=move |_| editing_id.set(None)>
                                                            "取消"
                                                        </button>
                                                        <button
                                                            class="rounded bg-primary px-2 py-1 text-[11px] text-primary-foreground disabled:opacity-40"
                                                            disabled=move || busy.get()
                                                            on:click={
                                                                let id = id_save.clone();
                                                                move |_| {
                                                                    let title = edit_title.get_untracked().trim().to_string();
                                                                    if title.is_empty() {
                                                                        error.set(Some("参考书标题不能为空".into()));
                                                                        return;
                                                                    }
                                                                    let pid = project_id.get_value();
                                                                    let id = id.clone();
                                                                    let body = UpdateReferenceBody {
                                                                        title: Some(title),
                                                                        author: Some(edit_author.get_untracked()),
                                                                        source: Some(edit_source.get_untracked()),
                                                                        content: Some(edit_content.get_untracked()),
                                                                        current_chapter: Some(parse_i64_or(&edit_current_chapter.get_untracked(), 0).max(0)),
                                                                        ..Default::default()
                                                                    };
                                                                    busy.set(true);
                                                                    error.set(None);
                                                                    spawn_local(async move {
                                                                        match update_reference(&pid, &id, &body).await {
                                                                            Ok(_) => {
                                                                                editing_id.set(None);
                                                                                books.refetch();
                                                                            }
                                                                            Err(err) => error.set(Some(err.to_string())),
                                                                        }
                                                                        busy.set(false);
                                                                    });
                                                                }
                                                            }
                                                        >
                                                            "保存"
                                                        </button>
                                                    </div>
                                                </div>
                                            </Show>
                                        </div>
                                    }
                                }).collect_view()}
                            </div>
                        }.into_any(),
                    }}
                </div>
            </div>
        </div>
    }
}

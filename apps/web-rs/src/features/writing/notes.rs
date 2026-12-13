//! 笔记面板：列表 / 创建 / 编辑 / 删除。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};

use super::api::{create_note, delete_note, list_notes, update_note, CreateNoteBody, UpdateNoteBody};
use super::ui::{parse_tags, InlineError};

#[component]
pub fn NotesPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let notes = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_notes(&pid).await }
    });

    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let (new_title, set_new_title) = signal(String::new());
    let (new_content, set_new_content) = signal(String::new());
    let (new_tags, set_new_tags) = signal(String::new());
    let (new_pinned, set_new_pinned) = signal(false);

    let submit_create = move |_| {
        let content = new_content.get_untracked();
        if content.trim().is_empty() {
            error.set(Some("笔记内容不能为空".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let title = {
            let title = new_title.get_untracked().trim().to_string();
            if title.is_empty() { None } else { Some(title) }
        };
        let body = CreateNoteBody {
            project_id: pid.clone(),
            title,
            content,
            tags: parse_tags(&new_tags.get_untracked()),
            pinned: new_pinned.get_untracked(),
            linked_chapter_id: None,
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match create_note(&pid, &body).await {
                Ok(_) => {
                    set_new_title.set(String::new());
                    set_new_content.set(String::new());
                    set_new_tags.set(String::new());
                    set_new_pinned.set(false);
                    notes.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    let editing_id = RwSignal::new(None::<String>);
    let edit_title = RwSignal::new(String::new());
    let edit_content = RwSignal::new(String::new());
    let edit_tags = RwSignal::new(String::new());
    let edit_pinned = RwSignal::new(false);

    view! {
        <div class="h-full flex flex-col">
            <div class="px-6 py-3 flex items-center gap-2 border-b border-border">
                <h2 class="text-sm font-semibold text-foreground">"笔记"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || match notes.get() {
                        Some(Ok(list)) => format!("{} 条", list.len()),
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
                                placeholder="笔记标题（可选）"
                                prop:value=move || new_title.get()
                                on:input=move |ev| set_new_title.set(event_target_value(&ev))
                            />
                            <label class="flex items-center gap-1 text-xs text-muted-foreground">
                                <input
                                    type="checkbox"
                                    prop:checked=move || new_pinned.get()
                                    on:change=move |ev| set_new_pinned.set(event_target_checked(&ev))
                                />
                                "置顶"
                            </label>
                        </div>
                        <textarea
                            class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                            rows="3"
                            placeholder="随手记下灵感、设定或片段…"
                            prop:value=move || new_content.get()
                            on:input=move |ev| set_new_content.set(event_target_value(&ev))
                        ></textarea>
                        <div class="flex flex-wrap items-center gap-2">
                            <input
                                class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="标签（逗号分隔）"
                                prop:value=move || new_tags.get()
                                on:input=move |ev| set_new_tags.set(event_target_value(&ev))
                            />
                            <button
                                class="nm-btn-apple nm-btn-apple-primary text-xs px-3 py-1.5 disabled:opacity-40"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create(())
                            >
                                {move || if busy.get() { "保存中…" } else { "新建笔记" }}
                            </button>
                        </div>
                    </div>

                    {move || match notes.get() {
                        None => view! { <Spinner/> }.into_any(),
                        Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                        Some(Ok(list)) if list.is_empty() => view! {
                            <EmptyState
                                title="还没有笔记".to_string()
                                hint="把灵感、设定和片段记录在这里".to_string()
                            />
                        }.into_any(),
                        Some(Ok(list)) => view! {
                            <div class="space-y-2">
                                {list.into_iter().map(|note| {
                                    let id_edit = note.id.clone();
                                    let id_show = note.id.clone();
                                    let id_save = note.id.clone();
                                    let id_delete = note.id.clone();
                                    let note_title = note.title.clone().unwrap_or_default();
                                    let note_content = note.content.clone();
                                    let note_tags = note.tags.clone();
                                    let note_pinned = note.pinned;
                                    let display_title = note.display_title();

                                    view! {
                                        <div class="rounded-2xl border border-border bg-card p-3">
                                            <Show
                                                when=move || editing_id.get().as_deref() == Some(id_show.as_str())
                                                fallback=move || {
                                                    let tags = note_tags.clone();
                                                    let content = note_content.clone();
                                                    let start_edit = {
                                                        let note_title = note_title.clone();
                                                        let note_content = note_content.clone();
                                                        let note_tags = note_tags.clone();
                                                        let id_edit = id_edit.clone();
                                                        move |ev: web_sys::MouseEvent| {
                                                            ev.stop_propagation();
                                                            edit_title.set(note_title.clone());
                                                            edit_content.set(note_content.clone());
                                                            edit_tags.set(note_tags.join(", "));
                                                            edit_pinned.set(note_pinned);
                                                            editing_id.set(Some(id_edit.clone()));
                                                        }
                                                    };
                                                    view! {
                                                        <div class="flex items-start gap-2">
                                                            <div class="min-w-0 flex-1">
                                                                <div class="flex items-center gap-2">
                                                                    {note_pinned.then(|| view! {
                                                                        <span class="rounded px-1.5 py-0.5 text-[10px] bg-primary/10 text-primary">"置顶"</span>
                                                                    })}
                                                                    <span class="truncate text-sm font-semibold text-foreground">{display_title.clone()}</span>
                                                                </div>
                                                                <p class="mt-1 whitespace-pre-wrap text-xs text-muted-foreground line-clamp-4">{content}</p>
                                                                {(!tags.is_empty()).then(|| view! {
                                                                    <div class="mt-1 flex flex-wrap gap-1">
                                                                        {tags.into_iter().map(|tag| view! {
                                                                            <span class="rounded px-1.5 py-0.5 text-[10px] bg-muted text-muted-foreground">{format!("#{tag}")}</span>
                                                                        }).collect_view()}
                                                                    </div>
                                                                })}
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
                                                                                match delete_note(&pid, &id).await {
                                                                                    Ok(_) => notes.refetch(),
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
                                                            placeholder="笔记标题"
                                                            prop:value=move || edit_title.get()
                                                            on:input=move |ev| edit_title.set(event_target_value(&ev))
                                                        />
                                                        <label class="flex items-center gap-1 text-xs text-muted-foreground">
                                                            <input
                                                                type="checkbox"
                                                                prop:checked=move || edit_pinned.get()
                                                                on:change=move |ev| edit_pinned.set(event_target_checked(&ev))
                                                            />
                                                            "置顶"
                                                        </label>
                                                    </div>
                                                    <textarea
                                                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                        rows="4"
                                                        prop:value=move || edit_content.get()
                                                        on:input=move |ev| edit_content.set(event_target_value(&ev))
                                                    ></textarea>
                                                    <input
                                                        class="w-full rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                        placeholder="标签（逗号分隔）"
                                                        prop:value=move || edit_tags.get()
                                                        on:input=move |ev| edit_tags.set(event_target_value(&ev))
                                                    />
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
                                                                    let content = edit_content.get_untracked();
                                                                    if content.trim().is_empty() {
                                                                        error.set(Some("笔记内容不能为空".into()));
                                                                        return;
                                                                    }
                                                                    let pid = project_id.get_value();
                                                                    let id = id.clone();
                                                                    let title = edit_title.get_untracked().trim().to_string();
                                                                    let body = UpdateNoteBody {
                                                                        title: Some(title),
                                                                        content: Some(content),
                                                                        tags: Some(parse_tags(&edit_tags.get_untracked())),
                                                                        pinned: Some(edit_pinned.get_untracked()),
                                                                        ..Default::default()
                                                                    };
                                                                    busy.set(true);
                                                                    error.set(None);
                                                                    spawn_local(async move {
                                                                        match update_note(&pid, &id, &body).await {
                                                                            Ok(_) => {
                                                                                editing_id.set(None);
                                                                                notes.refetch();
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

//! 快照面板：按章节列出快照 / 手动创建 / 查看 / 删除。
//!
//! 后端没有 `PUT /snapshots/{id}`，因此快照内容不可原地修改；
//! 编辑正文由 editor 模块负责，这里只做快照的查看与清理。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};

use super::api::{
    create_snapshot, delete_snapshot, list_chapters, list_snapshots, CreateSnapshotBody,
};
use super::ui::{format_timestamp, InlineError};

#[component]
pub fn SnapshotsPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let chapters = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_chapters(&pid).await }
    });

    let selected = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if selected.get_untracked().is_none() {
            if let Some(Ok(list)) = chapters.get() {
                if let Some(first) = list.first() {
                    selected.set(Some(first.id.clone()));
                }
            }
        }
    });

    let snapshots = LocalResource::new(move || {
        let chapter_id = selected.get();
        let pid = project_id.get_value();
        async move {
            match chapter_id {
                Some(chapter_id) => list_snapshots(&pid, &chapter_id).await,
                None => Ok(Vec::new()),
            }
        }
    });

    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let (label, set_label) = signal(String::new());
    let open_snapshot = RwSignal::new(None::<String>);

    let submit_create = move |_| {
        let Some(Ok(list)) = chapters.get_untracked() else {
            error.set(Some("章节尚未加载".into()));
            return;
        };
        let Some(chapter_id) = selected.get_untracked() else {
            error.set(Some("请先选择章节".into()));
            return;
        };
        let Some(chapter) = list.iter().find(|chapter| chapter.id == chapter_id) else {
            error.set(Some("章节不存在".into()));
            return;
        };
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let body = CreateSnapshotBody {
            chapter_id: chapter_id.clone(),
            content: chapter.content.clone(),
            word_count: chapter.word_count,
            label: {
                let label = label.get_untracked().trim().to_string();
                if label.is_empty() { None } else { Some(label) }
            },
            auto: false,
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match create_snapshot(&pid, &body).await {
                Ok(_) => {
                    set_label.set(String::new());
                    snapshots.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    view! {
        <div class="h-full flex flex-col">
            <div class="px-6 py-3 flex flex-wrap items-center gap-2 border-b border-border">
                <h2 class="text-sm font-semibold text-foreground">"快照"</h2>
                <select
                    class="rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                    prop:value=move || selected.get().unwrap_or_default()
                    on:change=move |ev| {
                        let value = event_target_value(&ev);
                        selected.set(if value.is_empty() { None } else { Some(value) });
                    }
                >
                    <option value="">"选择章节"</option>
                    {move || match chapters.get() {
                        Some(Ok(list)) => list.into_iter().map(|chapter| view! {
                            <option value=chapter.id.clone()>
                                {if chapter.title.is_empty() { "未命名章节".to_string() } else { chapter.title.clone() }}
                            </option>
                        }).collect_view().into_any(),
                        _ => view! { <option disabled=true>"加载章节中…"</option> }.into_any(),
                    }}
                </select>
                <span class="text-xs text-muted-foreground">
                    {move || match snapshots.get() {
                        Some(Ok(list)) => format!("{} 个快照", list.len()),
                        _ => "…".to_string(),
                    }}
                </span>
            </div>

            <InlineError message=error/>

            <div class="flex-1 overflow-y-auto">
                <div class="max-w-3xl mx-auto px-6 py-5 space-y-4">
                    <div class="rounded-2xl border border-border bg-card p-4 flex flex-wrap items-center gap-2">
                        <input
                            class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                            placeholder="快照备注（可选）"
                            prop:value=move || label.get()
                            on:input=move |ev| set_label.set(event_target_value(&ev))
                        />
                        <button
                            class="nm-btn-apple nm-btn-apple-primary text-xs px-3 py-1.5 disabled:opacity-40"
                            disabled=move || busy.get() || selected.get().is_none()
                            on:click=move |_| submit_create(())
                        >
                            {move || if busy.get() { "保存中…" } else { "保存当前章节快照" }}
                        </button>
                    </div>

                    {move || match snapshots.get() {
                        None => view! { <Spinner/> }.into_any(),
                        Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                        Some(Ok(list)) if list.is_empty() => view! {
                            <EmptyState
                                title="还没有快照".to_string()
                                hint="保存快照可在改稿前留一份正文备份".to_string()
                            />
                        }.into_any(),
                        Some(Ok(list)) => view! {
                            <div class="space-y-2">
                                {list.into_iter().map(|snapshot| {
                                    let id_toggle = snapshot.id.clone();
                                    let id_show = snapshot.id.clone();
                                    let id_delete = snapshot.id.clone();
                                    let content = snapshot.content.clone();
                                    let label = snapshot.label.clone().unwrap_or_default();
                                    let word_count = snapshot.word_count;
                                    let auto = snapshot.auto;
                                    let created = format_timestamp(snapshot.created_at);
                                    let preview: String = content.chars().take(160).collect();
                                    let preview_show = preview.clone();
                                    let preview_view = preview.clone();
                                    let content_preview = content.chars().take(1200).collect::<String>();

                                    view! {
                                        <div class="rounded-2xl border border-border bg-card p-3">
                                            <div class="flex items-start gap-2">
                                                <div class="min-w-0 flex-1">
                                                    <div class="flex flex-wrap items-center gap-2">
                                                        <span class="text-sm font-medium text-foreground">
                                                            {if label.is_empty() { "未命名快照".to_string() } else { label.clone() }}
                                                        </span>
                                                        <span class="rounded px-1.5 py-0.5 text-[10px] bg-muted text-muted-foreground">
                                                            {if auto { "自动" } else { "手动" }}
                                                        </span>
                                                        <span class="text-[10px] text-muted-foreground">{format!("{} 字", word_count)}</span>
                                                        <span class="text-[10px] text-muted-foreground">{created}</span>
                                                    </div>
                                                    <Show when=move || !preview_show.is_empty()>
                                                        <p class="mt-1 whitespace-pre-wrap text-xs text-muted-foreground line-clamp-2">{preview_view.clone()}</p>
                                                    </Show>
                                                </div>
                                                <div class="flex shrink-0 items-center gap-1">
                                                    <button
                                                        class="rounded px-1.5 py-0.5 text-[10px] hover:bg-muted"
                                                        title="查看内容"
                                                        on:click=move |_| {
                                                            let current = open_snapshot.get_untracked();
                                                            open_snapshot.set(if current.as_deref() == Some(id_toggle.as_str()) { None } else { Some(id_toggle.clone()) });
                                                        }
                                                    >
                                                        "查看"
                                                    </button>
                                                    <button
                                                        class="rounded px-1.5 py-0.5 text-[10px] text-destructive hover:bg-destructive/10 disabled:opacity-40"
                                                        title="删除快照"
                                                        disabled=move || busy.get()
                                                        on:click={
                                                            let id = id_delete.clone();
                                                            move |_| {
                                                                let pid = project_id.get_value();
                                                                let id = id.clone();
                                                                busy.set(true);
                                                                error.set(None);
                                                                spawn_local(async move {
                                                                    match delete_snapshot(&pid, &id).await {
                                                                        Ok(_) => snapshots.refetch(),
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
                                            <Show when=move || open_snapshot.get().as_deref() == Some(id_show.as_str())>
                                                <pre class="mt-2 max-h-64 overflow-y-auto whitespace-pre-wrap rounded-lg bg-muted/60 p-2 text-[11px] text-foreground">
                                                    {content_preview.clone()}
                                                </pre>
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

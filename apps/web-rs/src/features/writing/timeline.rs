//! 时间线面板：事件列表 / 创建 / 编辑 / 删除。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};

use super::api::{
    create_timeline, delete_timeline, list_timeline, update_timeline, CreateTimelineBody,
    UpdateTimelineBody,
};
use super::ui::{parse_opt_i64, trim_opt, InlineError};

const TYPES: [(&str, &str); 3] = [
    ("event", "事件"),
    ("foreshadow", "伏笔"),
    ("state_change", "状态变化"),
];

#[component]
pub fn TimelinePanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let events = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_timeline(&pid).await }
    });

    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let (new_type, set_new_type) = signal("event".to_string());
    let (new_title, set_new_title) = signal(String::new());
    let (new_description, set_new_description) = signal(String::new());
    let (new_chapter, set_new_chapter) = signal(String::new());
    let (new_timestamp, set_new_timestamp) = signal(String::new());
    let (new_color, set_new_color) = signal(String::new());

    let submit_create = move |_| {
        let title = new_title.get_untracked().trim().to_string();
        if title.is_empty() {
            error.set(Some("事件标题不能为空".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let next_order = events
            .get_untracked()
            .and_then(|result| result.ok())
            .map(|list| list.iter().map(|event| event.order).max().unwrap_or(0) + 1)
            .unwrap_or(1);
        let body = CreateTimelineBody {
            project_id: pid.clone(),
            title,
            event_type: new_type.get_untracked(),
            description: trim_opt(&new_description.get_untracked()),
            chapter: parse_opt_i64(&new_chapter.get_untracked()),
            timestamp: trim_opt(&new_timestamp.get_untracked()),
            order: next_order,
            character_ids: Vec::new(),
            color: trim_opt(&new_color.get_untracked()),
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match create_timeline(&pid, &body).await {
                Ok(_) => {
                    set_new_title.set(String::new());
                    set_new_description.set(String::new());
                    set_new_chapter.set(String::new());
                    set_new_timestamp.set(String::new());
                    set_new_color.set(String::new());
                    events.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    let editing_id = RwSignal::new(None::<String>);
    let edit_type = RwSignal::new(String::new());
    let edit_title = RwSignal::new(String::new());
    let edit_description = RwSignal::new(String::new());
    let edit_chapter = RwSignal::new(String::new());
    let edit_timestamp = RwSignal::new(String::new());
    let edit_color = RwSignal::new(String::new());

    view! {
        <div class="h-full flex flex-col">
            <div class="px-6 py-3 flex items-center gap-2 border-b border-border">
                <h2 class="text-sm font-semibold text-foreground">"时间线"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || match events.get() {
                        Some(Ok(list)) => format!("{} 个事件", list.len()),
                        _ => "…".to_string(),
                    }}
                </span>
            </div>

            <InlineError message=error/>

            <div class="flex-1 overflow-y-auto">
                <div class="max-w-3xl mx-auto px-6 py-5 space-y-4">
                    <div class="rounded-2xl border border-border bg-card p-4 space-y-3">
                        <div class="text-xs font-semibold text-muted-foreground">"新建时间线事件"</div>
                        <div class="flex flex-wrap items-center gap-2">
                            <select
                                class="rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                prop:value=move || new_type.get()
                                on:change=move |ev| set_new_type.set(event_target_value(&ev))
                            >
                                {TYPES.iter().map(|(value, label)| view! {
                                    <option value=*value>{*label}</option>
                                }).collect_view()}
                            </select>
                            <input
                                class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-3 py-1.5 text-sm outline-none focus:ring-2 focus:ring-ring"
                                placeholder="事件标题"
                                prop:value=move || new_title.get()
                                on:input=move |ev| set_new_title.set(event_target_value(&ev))
                            />
                        </div>
                        <div class="flex flex-wrap items-center gap-2">
                            <input
                                class="w-28 rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="章节序号"
                                inputmode="numeric"
                                prop:value=move || new_chapter.get()
                                on:input=move |ev| set_new_chapter.set(event_target_value(&ev))
                            />
                            <input
                                class="w-40 rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="故事内时间（可选）"
                                prop:value=move || new_timestamp.get()
                                on:input=move |ev| set_new_timestamp.set(event_target_value(&ev))
                            />
                            <input
                                class="w-32 rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="颜色（可选）"
                                prop:value=move || new_color.get()
                                on:input=move |ev| set_new_color.set(event_target_value(&ev))
                            />
                            <button
                                class="nm-btn-apple nm-btn-apple-primary ml-auto text-xs px-3 py-1.5 disabled:opacity-40"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create(())
                            >
                                {move || if busy.get() { "创建中…" } else { "创建" }}
                            </button>
                        </div>
                        <textarea
                            class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                            rows="2"
                            placeholder="事件说明（可选）"
                            prop:value=move || new_description.get()
                            on:input=move |ev| set_new_description.set(event_target_value(&ev))
                        ></textarea>
                    </div>

                    {move || match events.get() {
                        None => view! { <Spinner/> }.into_any(),
                        Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                        Some(Ok(list)) if list.is_empty() => view! {
                            <EmptyState
                                title="时间线还是空的".to_string()
                                hint="记录事件、伏笔或状态变化，把故事时间串起来".to_string()
                            />
                        }.into_any(),
                        Some(Ok(list)) => view! {
                            <div class="relative space-y-3 border-l border-border pl-4">
                                {list.into_iter().map(|event| {
                                    let id_edit = event.id.clone();
                                    let id_show = event.id.clone();
                                    let id_save = event.id.clone();
                                    let id_delete = event.id.clone();
                                    let event_type = event.event_type.clone();
                                    let event_title = event.title.clone();
                                    let event_description = event.description.clone().unwrap_or_default();
                                    let event_chapter = event.chapter.map(|n| n.to_string()).unwrap_or_default();
                                    let event_timestamp = event.timestamp.clone().unwrap_or_default();
                                    let event_color = event.color.clone().unwrap_or_default();
                                    let type_label = event.type_label().to_string();
                                    let order = event.order;
                                    let color_bar = match event.color.as_deref() {
                                        Some(color) if !color.is_empty() => color.to_string(),
                                        _ => "hsl(var(--primary))".to_string(),
                                    };

                                    view! {
                                        <div class="rounded-2xl border border-border bg-card p-3">
                                            <Show
                                                when=move || editing_id.get().as_deref() == Some(id_show.as_str())
                                                fallback=move || {
                                                    let description_show = event_description.clone();
                                                    let description_view = event_description.clone();
                                                    let chapter = event_chapter.clone();
                                                    let timestamp = event_timestamp.clone();
                                                    let color_bar = color_bar.clone();
                                                    let start_edit = {
                                                        let event_type = event_type.clone();
                                                        let event_title = event_title.clone();
                                                        let event_description = event_description.clone();
                                                        let event_chapter = event_chapter.clone();
                                                        let event_timestamp = event_timestamp.clone();
                                                        let event_color = event_color.clone();
                                                        let id_edit = id_edit.clone();
                                                        move |ev: web_sys::MouseEvent| {
                                                            ev.stop_propagation();
                                                            edit_type.set(event_type.clone());
                                                            edit_title.set(event_title.clone());
                                                            edit_description.set(event_description.clone());
                                                            edit_chapter.set(event_chapter.clone());
                                                            edit_timestamp.set(event_timestamp.clone());
                                                            edit_color.set(event_color.clone());
                                                            editing_id.set(Some(id_edit.clone()));
                                                        }
                                                    };
                                                    view! {
                                                        <div class="flex items-start gap-2">
                                                            <span class="mt-1 h-3 w-1 shrink-0 rounded" style=format!("background:{color_bar}")></span>
                                                            <div class="min-w-0 flex-1">
                                                                <div class="flex items-center gap-2">
                                                                    <span class="rounded px-1.5 py-0.5 text-[10px] bg-primary/10 text-primary">{type_label.clone()}</span>
                                                                    <span class="truncate text-sm font-medium text-foreground">{event_title.clone()}</span>
                                                                </div>
                                                                <Show when=move || !description_show.is_empty()>
                                                                    <p class="mt-1 text-xs text-muted-foreground whitespace-pre-wrap">{description_view.clone()}</p>
                                                                </Show>
                                                                <div class="mt-1 flex flex-wrap items-center gap-2 text-[10px] text-muted-foreground">
                                                                    <span>{format!("#{}", order)}</span>
                                                                    {(!chapter.is_empty()).then(|| view! { <span>{format!("第 {} 章", chapter)}</span> })}
                                                                    {(!timestamp.is_empty()).then(|| view! { <span>{timestamp.clone()}</span> })}
                                                                </div>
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
                                                                                match delete_timeline(&pid, &id).await {
                                                                                    Ok(_) => events.refetch(),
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
                                                        <select
                                                            class="rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            prop:value=move || edit_type.get()
                                                            on:change=move |ev| edit_type.set(event_target_value(&ev))
                                                        >
                                                            {TYPES.iter().map(|(value, label)| view! {
                                                                <option value=*value>{*label}</option>
                                                            }).collect_view()}
                                                        </select>
                                                        <input
                                                            class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-2 py-1 text-sm outline-none focus:ring-2 focus:ring-ring"
                                                            prop:value=move || edit_title.get()
                                                            on:input=move |ev| edit_title.set(event_target_value(&ev))
                                                        />
                                                    </div>
                                                    <div class="flex flex-wrap items-center gap-2">
                                                        <input
                                                            class="w-28 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="章节序号"
                                                            inputmode="numeric"
                                                            prop:value=move || edit_chapter.get()
                                                            on:input=move |ev| edit_chapter.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-40 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="故事内时间"
                                                            prop:value=move || edit_timestamp.get()
                                                            on:input=move |ev| edit_timestamp.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-32 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="颜色"
                                                            prop:value=move || edit_color.get()
                                                            on:input=move |ev| edit_color.set(event_target_value(&ev))
                                                        />
                                                    </div>
                                                    <textarea
                                                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                        rows="2"
                                                        placeholder="事件说明"
                                                        prop:value=move || edit_description.get()
                                                        on:input=move |ev| edit_description.set(event_target_value(&ev))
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
                                                                        error.set(Some("事件标题不能为空".into()));
                                                                        return;
                                                                    }
                                                                    let pid = project_id.get_value();
                                                                    let id = id.clone();
                                                                    let body = UpdateTimelineBody {
                                                                        title: Some(title),
                                                                        event_type: Some(edit_type.get_untracked()),
                                                                        description: Some(edit_description.get_untracked()),
                                                                        chapter: Some(parse_opt_i64(&edit_chapter.get_untracked())),
                                                                        timestamp: Some(edit_timestamp.get_untracked()),
                                                                        color: Some(edit_color.get_untracked()),
                                                                        ..Default::default()
                                                                    };
                                                                    busy.set(true);
                                                                    error.set(None);
                                                                    spawn_local(async move {
                                                                        match update_timeline(&pid, &id, &body).await {
                                                                            Ok(_) => {
                                                                                editing_id.set(None);
                                                                                events.refetch();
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

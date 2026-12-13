//! 大纲面板：左侧节点列表 + 右侧节点详情编辑（主从布局）。
//!
//! 交互与实体面板（`features/entities/panel.rs`）同一套口径：
//! - 左栏：节点按 `order` 升序排列，显示序号 / 类型 / 标题 / 故事时间，
//!   顶部有搜索框与「新建」按钮；
//! - 右栏：选中节点的编辑表单（标题、类型、故事时间、说明），
//!   新建节点也走右栏（表单清空、保存即创建）。
//!
//! 故事时间（`storyTime`）是自由文本，与章节的 `storyTime` 同口径：
//! 作者写「第三天 黄昏」「雨夜前」都可以，不做格式校验。

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};

use super::api::{
    create_outline, delete_outline, list_outline, update_outline, CreateOutlineBody,
    UpdateOutlineBody,
};
use super::models::OutlineNode;
use super::ui::{trim_opt, InlineError};

const TYPES: [(&str, &str); 5] = [
    ("act", "幕"),
    ("chapter", "章"),
    ("scene", "场景"),
    ("beat", "节拍"),
    ("note", "笔记"),
];

fn type_label(value: &str) -> &'static str {
    TYPES
        .iter()
        .find(|(key, _)| *key == value)
        .map(|(_, label)| *label)
        .unwrap_or("场景")
}

/// 右栏表单的可编辑状态。`id = None` 表示「新建」。
#[derive(Clone, Debug, PartialEq)]
struct Draft {
    id: Option<String>,
    node_type: String,
    title: String,
    story_time: String,
    description: String,
}

impl Draft {
    fn empty() -> Self {
        Self {
            id: None,
            node_type: "scene".to_string(),
            title: String::new(),
            story_time: String::new(),
            description: String::new(),
        }
    }

    fn from_node(node: &OutlineNode) -> Self {
        Self {
            id: Some(node.id.clone()),
            node_type: if node.node_type.is_empty() {
                "scene".to_string()
            } else {
                node.node_type.clone()
            },
            title: node.title.clone(),
            story_time: node.story_time.clone().unwrap_or_default(),
            description: node.description.clone().unwrap_or_default(),
        }
    }
}

#[component]
pub fn OutlinePanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let nodes = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_outline(&pid).await }
    });

    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let search = RwSignal::new(String::new());
    // 右栏当前编辑的对象；`None` 时显示空态提示。
    let draft = RwSignal::new(None::<Draft>);

    // 列表里当前选中的 id（用于高亮）。
    let selected_id = RwSignal::new(None::<String>);

    let select_node = move |node: &OutlineNode| {
        selected_id.set(Some(node.id.clone()));
        draft.set(Some(Draft::from_node(node)));
    };

    let start_new = move |_| {
        selected_id.set(None);
        draft.set(Some(Draft::empty()));
    };

    // 保存：id 为空 → 创建；否则更新。
    let save = move |_| {
        let Some(current) = draft.get_untracked() else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        let title = current.title.trim().to_string();
        if title.is_empty() {
            error.set(Some("大纲标题不能为空".into()));
            return;
        }
        let pid = project_id.get_value();
        let story_time = trim_opt(&current.story_time);
        let description = trim_opt(&current.description);

        busy.set(true);
        error.set(None);
        match current.id.clone() {
            Some(id) => {
                let body = UpdateOutlineBody {
                    node_type: Some(current.node_type.clone()),
                    title: Some(title),
                    // 显式传空串表示清空：后端会把空串写成 NULL。
                    description: Some(description.unwrap_or_default()),
                    story_time: Some(story_time.unwrap_or_default()),
                    ..Default::default()
                };
                spawn_local(async move {
                    match update_outline(&pid, &id, &body).await {
                        Ok(node) => {
                            draft.set(Some(Draft::from_node(&node)));
                            selected_id.set(Some(node.id.clone()));
                            nodes.refetch();
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    }
                    busy.set(false);
                });
            }
            None => {
                let next_order = nodes
                    .get_untracked()
                    .and_then(|result| result.ok())
                    .map(|list| list.iter().map(|node| node.order).max().unwrap_or(0) + 1)
                    .unwrap_or(1);
                let body = CreateOutlineBody {
                    project_id: pid.clone(),
                    node_type: current.node_type.clone(),
                    title,
                    description,
                    story_time,
                    order: next_order,
                    parent_id: None,
                    linked_chapter_ids: Vec::new(),
                    tags: Vec::new(),
                };
                spawn_local(async move {
                    match create_outline(&pid, &body).await {
                        Ok(node) => {
                            draft.set(Some(Draft::from_node(&node)));
                            selected_id.set(Some(node.id.clone()));
                            nodes.refetch();
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    }
                    busy.set(false);
                });
            }
        }
    };

    let remove = move |id: String| {
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match delete_outline(&pid, &id).await {
                Ok(_) => {
                    if selected_id.get_untracked().as_deref() == Some(id.as_str()) {
                        selected_id.set(None);
                        draft.set(None);
                    }
                    nodes.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    view! {
        <div class="h-full flex flex-col">
            <div class="px-6 py-3 flex items-center gap-2 border-b border-border">
                <h2 class="text-sm font-semibold text-foreground">"大纲编辑器"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || match nodes.get() {
                        Some(Ok(list)) => format!("{} 个节点", list.len()),
                        _ => "…".to_string(),
                    }}
                </span>
                <button
                    class="ml-auto nm-btn-apple nm-btn-apple-primary text-xs px-3 py-1.5"
                    on:click=start_new
                >
                    "+ 新建节点"
                </button>
            </div>

            <InlineError message=error/>

            <div class="flex-1 flex overflow-hidden">
                // ---- 左栏：大纲名字列表 ----
                <aside class="w-72 shrink-0 border-r border-border/50 flex flex-col">
                    <div class="px-3 pt-3 pb-2">
                        <input
                            class="nm-input"
                            style="height:34px;font-size:13px"
                            placeholder="搜索大纲…"
                            on:input=move |ev| search.set(event_target_value(&ev))
                        />
                    </div>
                    <div class="flex-1 overflow-y-auto px-2 pb-2">
                        {move || match nodes.get() {
                            None => view! { <Spinner/> }.into_any(),
                            Some(Err(err)) => view! {
                                <div class="p-2"><ErrorBanner error=err/></div>
                            }.into_any(),
                            Some(Ok(list)) => {
                                let query = search.get();
                                let filtered: Vec<OutlineNode> = list
                                    .into_iter()
                                    .filter(|node| node.matches(&query))
                                    .collect();
                                if filtered.is_empty() {
                                    view! {
                                        <div class="px-3 py-8 text-center text-xs text-muted-foreground">
                                            {if query.trim().is_empty() {
                                                "还没有大纲节点".to_string()
                                            } else {
                                                "无匹配结果".to_string()
                                            }}
                                        </div>
                                    }.into_any()
                                } else {
                                    view! {
                                        <div class="space-y-1">
                                            {filtered.into_iter().map(|node| {
                                                render_row(node, selected_id, select_node)
                                            }).collect_view()}
                                        </div>
                                    }.into_any()
                                }
                            }
                        }}
                    </div>
                </aside>

                // ---- 右栏：选中节点的编辑表单 ----
                <section class="flex-1 overflow-y-auto">
                    {move || match draft.get() {
                        None => view! {
                            <div class="h-full flex items-center justify-center px-6">
                                <EmptyState
                                    title="选择左侧大纲节点开始编辑".to_string()
                                    hint="也可以点右上角「+ 新建节点」，在右侧填写标题、类型与故事时间".to_string()
                                />
                            </div>
                        }.into_any(),
                        Some(current) => view! {
                            <div class="max-w-2xl mx-auto px-6 py-5 space-y-4">
                                <div class="text-xs font-semibold text-muted-foreground">
                                    {if current.id.is_some() { "编辑节点" } else { "新建节点" }}
                                </div>

                                <label class="block">
                                    <span class="mb-1 block text-xs text-muted-foreground">"大纲名字"</span>
                                    <input
                                        class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                                        placeholder="例如：第一章 夜雨"
                                        prop:value=move || draft.get().map(|d| d.title).unwrap_or_default()
                                        on:input=move |ev| {
                                            let value = event_target_value(&ev);
                                            draft.update(|d| { if let Some(d) = d { d.title = value; } });
                                        }
                                    />
                                </label>

                                <div class="grid grid-cols-2 gap-3">
                                    <label class="block">
                                        <span class="mb-1 block text-xs text-muted-foreground">"类型"</span>
                                        <select
                                            class="w-full rounded-md border border-input bg-background px-2 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                                            prop:value=move || draft.get().map(|d| d.node_type).unwrap_or_default()
                                            on:change=move |ev| {
                                                let value = event_target_value(&ev);
                                                draft.update(|d| { if let Some(d) = d { d.node_type = value; } });
                                            }
                                        >
                                            {TYPES.iter().map(|(value, label)| view! {
                                                <option value=*value>{*label}</option>
                                            }).collect_view()}
                                        </select>
                                    </label>
                                    <label class="block">
                                        <span class="mb-1 block text-xs text-muted-foreground">"故事时间"</span>
                                        <input
                                            class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                                            placeholder="例如：第三天 黄昏"
                                            prop:value=move || draft.get().map(|d| d.story_time).unwrap_or_default()
                                            on:input=move |ev| {
                                                let value = event_target_value(&ev);
                                                draft.update(|d| { if let Some(d) = d { d.story_time = value; } });
                                            }
                                        />
                                    </label>
                                </div>

                                <label class="block">
                                    <span class="mb-1 block text-xs text-muted-foreground">"大纲内容"</span>
                                    <textarea
                                        class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                                        rows="10"
                                        placeholder="这一节点要发生什么：人物、冲突、转折…"
                                        prop:value=move || draft.get().map(|d| d.description).unwrap_or_default()
                                        on:input=move |ev| {
                                            let value = event_target_value(&ev);
                                            draft.update(|d| { if let Some(d) = d { d.description = value; } });
                                        }
                                    ></textarea>
                                </label>

                                <div class="flex items-center justify-end gap-2">
                                    {move || draft.get().and_then(|d| d.id).map(|id| view! {
                                        <button
                                            class="rounded border border-destructive/50 px-3 py-1.5 text-xs text-destructive hover:bg-destructive/10 disabled:opacity-40"
                                            disabled=move || busy.get()
                                            on:click={
                                                let id = id.clone();
                                                move |_| remove(id.clone())
                                            }
                                        >
                                            "删除节点"
                                        </button>
                                    })}
                                    <button
                                        class="nm-btn-apple nm-btn-apple-primary text-xs px-4 py-1.5 disabled:opacity-40"
                                        disabled=move || busy.get()
                                        on:click=move |_| save(())
                                    >
                                        {move || if busy.get() { "保存中…" } else { "保存" }}
                                    </button>
                                </div>
                            </div>
                        }.into_any(),
                    }}
                </section>
            </div>
        </div>
    }
}

/// 左栏单行：序号 + 类型徽标 + 标题 + 故事时间。
fn render_row(
    node: OutlineNode,
    selected_id: RwSignal<Option<String>>,
    on_select: impl Fn(&OutlineNode) + Copy + 'static,
) -> impl IntoView {
    let id_highlight = node.id.clone();
    let id_click = node.id.clone();
    let node_click = node.clone();
    let title = node.title.clone();
    let label = type_label(&node.node_type).to_string();
    let order = node.order;
    let story_time = node.story_time.clone().unwrap_or_default();
    let has_time = !story_time.trim().is_empty();
    let description = node.description.clone().unwrap_or_default();

    view! {
        <button
            type="button"
            class=move || {
                let active = selected_id.get().as_deref() == Some(id_highlight.as_str());
                if active {
                    "w-full rounded-lg px-2 py-2 text-left bg-primary/10 ring-1 ring-primary/30"
                } else {
                    "w-full rounded-lg px-2 py-2 text-left hover:bg-muted/60"
                }
            }
            on:click={
                let node = node_click.clone();
                let id = id_click.clone();
                move |_| {
                    selected_id.set(Some(id.clone()));
                    on_select(&node);
                }
            }
        >
            <div class="flex items-center gap-1.5">
                <span class="mc-num shrink-0 rounded px-1 py-0.5 text-[10px] bg-muted text-muted-foreground">
                    {order}
                </span>
                <span class="shrink-0 rounded px-1.5 py-0.5 text-[10px] bg-primary/10 text-primary">
                    {label}
                </span>
                <span class="min-w-0 flex-1 truncate text-[12.5px] font-medium text-foreground">
                    {title}
                </span>
            </div>
            {has_time.then(|| view! {
                <div class="mt-1 pl-1 text-[10.5px] text-muted-foreground truncate">
                    {format!("⏱ {story_time}")}
                </div>
            })}
            {(!description.trim().is_empty()).then(|| view! {
                <div class="mt-0.5 pl-1 text-[10.5px] text-muted-foreground/80 truncate">
                    {description}
                </div>
            })}
        </button>
    }
}

impl OutlineNode {
    /// 搜索匹配：标题 / 说明 / 故事时间 / 标签任一包含关键词。
    fn matches(&self, query: &str) -> bool {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        let haystacks = [
            self.title.to_lowercase(),
            self.description.clone().unwrap_or_default().to_lowercase(),
            self.story_time.clone().unwrap_or_default().to_lowercase(),
            self.tags.join(" ").to_lowercase(),
        ];
        haystacks.iter().any(|text| text.contains(&needle))
    }
}

//! 技能库面板（对应 React 版 `SkillLibraryPanel` + `AgentSkillsPanel` + `AgentSkillList`）。
//!
//! 三个页签：
//!   · 技能库   —— `/ai/skill-library` 的全部技能，安装 / 删除；
//!   · 写作 agent —— `writer` 这一个智能体的技能开关；
//!   · 智能体   —— `/ai/skill-targets` 的智能体清单，下钻看各自技能与 toggle-all。
//!
//! 开关状态**以服务端为准**：切换成功后回填本地数据，失败弹 Toast 并保持原状。
//! 所有页签都有加载 / 空态 / 错误提示。

use std::collections::HashSet;

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, EmptyState, ErrorBanner, Spinner, ToastKind};
use crate::services::ApiError;

use super::api::{
    export_skill, fetch_library, fetch_market, fetch_target_skills, fetch_targets, install_skill,
    remove_skill, toggle_all_skills, toggle_skill, upload_skill,
};
use super::models::{
    InstallSkillInput, LibrarySkill, MarketEntry, SkillTargetView, TargetSkill, TargetSkillsData,
};
use super::switch::SkillSwitch;

/// 写作 agent 的固定 id（`builtin_skill_targets()` 里的 `writer`）。
const WRITER_AGENT_ID: &str = "writer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Library,
    Market,
    Writer,
    Agents,
}

// ============================================================
// 面板外壳
// ============================================================

/// 技能库面板。
#[component]
pub fn SkillsPanel() -> impl IntoView {
    let tab = RwSignal::new(Tab::Library);

    view! {
        <div class="flex h-full min-h-0 flex-col">
            // 标题栏：与其它面板同一套视觉语言（图标 + 标题 + 一句说明）
            <div
                class="shrink-0 flex items-center gap-2 px-3.5 py-2.5"
                style="border-bottom:0.5px solid hsl(var(--border) / 0.6)"
            >
                <span style="color:hsl(var(--mountain-cyan))" aria-hidden="true">"✦"</span>
                <span class="text-[12.5px] font-medium" style="color:hsl(var(--foreground))">
                    "技能库"
                </span>
                <span class="text-[11px]" style="color:hsl(var(--muted-foreground))">
                    "安装 / 删除技能，并在这里给智能体开启"
                </span>
            </div>

            <div class="flex-1 min-h-0 overflow-y-auto">
                <div class="flex flex-col gap-2 p-2.5">
                    <div
                        class="flex gap-1 p-0.5 rounded-xl"
                        style="background:hsl(var(--muted) / 0.5)"
                        role="tablist"
                    >
                        {[(Tab::Library, "技能库"), (Tab::Market, "技能市场"), (Tab::Writer, "写作 agent"), (Tab::Agents, "智能体")]
                            .into_iter()
                            .map(|(key, label)| {
                                view! {
                                    <button
                                        type="button"
                                        role="tab"
                                        aria-selected=move || (tab.get() == key).to_string()
                                        on:click=move |_| tab.set(key)
                                        class="flex-1 px-2 py-1 rounded-lg text-[11px] transition-all"
                                        style=move || {
                                            if tab.get() == key {
                                                "background:hsl(var(--background));font-weight:600;color:hsl(var(--foreground))"
                                            } else {
                                                "background:transparent;font-weight:400;color:hsl(var(--muted-foreground))"
                                            }
                                        }
                                    >
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </div>

                    {move || match tab.get() {
                        Tab::Library => view! { <LibraryTab/> }.into_any(),
                        Tab::Market => view! { <MarketTab/> }.into_any(),
                        Tab::Writer => view! {
                            <div class="flex flex-col gap-2 p-1">
                                <div class="flex items-baseline gap-2">
                                    <span class="text-[12px] font-semibold">"写作 Skills"</span>
                                    <span class="text-[11px] text-muted-foreground">
                                        "写作官 · 按本章结论落笔成文"
                                    </span>
                                </div>
                                <AgentSkillList
                                    agent_id=RwSignal::new(WRITER_AGENT_ID.to_string())
                                    on_changed=None
                                />
                            </div>
                        }
                        .into_any(),
                        Tab::Agents => view! { <AgentsTab/> }.into_any(),
                    }}
                </div>
            </div>
        </div>
    }
}

// ============================================================
// 技能库页签
// ============================================================

#[component]
fn LibraryTab() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let library = LocalResource::new(move || {
        let _ = refresh.get();
        async move { fetch_library().await }
    });
    // 安装表单的「归属智能体」下拉需要智能体清单；失败不阻塞技能库展示。
    let targets = LocalResource::new(move || {
        let _ = refresh.get();
        async move { fetch_targets().await }
    });

    let install_open = RwSignal::new(false);
    let installing = RwSignal::new(false);
    let install_error = RwSignal::new(None::<String>);
    let pending_delete = RwSignal::new(None::<String>);
    let uploading = RwSignal::new(false);

    // 上传：文件读成文本（JSON 包或 Markdown），交给后端解析并装成私有技能。
    let on_upload = move |event: web_sys::Event| {
        let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(file) = input.files().and_then(|files| files.get(0)) else {
            return;
        };
        let file_name = file.name();
        let on_done = move |result: Result<String, String>| match result {
            Ok(content) => {
                uploading.set(true);
                spawn_local(async move {
                    match upload_skill(Some(&file_name), &content).await {
                        Ok(skill) => {
                            push_toast(ToastKind::Success, format!("已上传「{}」", skill.name));
                            refresh.update(|count| *count += 1);
                        }
                        Err(err) => push_toast(ToastKind::Error, format!("上传失败：{}", err.message)),
                    }
                    uploading.set(false);
                });
            }
            Err(message) => push_toast(ToastKind::Error, format!("读取文件失败：{message}")),
        };
        read_file_text(&file, on_done);
    };

    let do_delete = Callback::new(move |skill: LibrarySkill| {
        if pending_delete.get_untracked().is_some() {
            return;
        }
        let warning = if skill.is_public() {
            "⚠ 这是公共技能（内置 / 插件带）。\n删除后所有用户都会失去它，且不会自动恢复。"
        } else {
            "这是你自己的技能，删除后只影响你自己。"
        };
        let message = format!(
            "从技能库删除「{}」？\n\n{warning}\n\n（同时会清掉所有智能体对它的开关记录）",
            skill.name
        );
        let confirmed = web_sys::window()
            .and_then(|window| window.confirm_with_message(&message).ok())
            .unwrap_or(false);
        if !confirmed {
            return;
        }
        let id = skill.id.clone();
        let name = skill.name.clone();
        pending_delete.set(Some(id.clone()));
        spawn_local(async move {
            match remove_skill(&id).await {
                Ok(_) => {
                    push_toast(ToastKind::Success, format!("已删除「{name}」"));
                    refresh.update(|count| *count += 1);
                }
                Err(err) => push_toast(ToastKind::Error, format!("删除失败：{}", err.message)),
            }
            pending_delete.set(None);
        });
    });

    let submit_install = Callback::new(move |input: InstallSkillInput| {
        if installing.get_untracked() {
            return;
        }
        installing.set(true);
        install_error.set(None);
        spawn_local(async move {
            match install_skill(&input).await {
                Ok(skill) => {
                    push_toast(ToastKind::Success, format!("已安装「{}」", skill.name));
                    install_open.set(false);
                    refresh.update(|count| *count += 1);
                }
                // 后端会把「为什么装不上」说清楚（id 非法 / 未知智能体），原样转达。
                Err(err) => install_error.set(Some(err.message)),
            }
            installing.set(false);
        });
    });

    view! {
        <div class="flex flex-col gap-3">
            <div class="flex items-center gap-1.5">
                <button
                    type="button"
                    on:click=move |_| install_open.update(|open| *open = !*open)
                    class="flex flex-1 items-center justify-center gap-1.5 px-2 py-1.5 rounded-xl border text-[11px] hover:bg-muted/60"
                >
                    {move || if install_open.get() { "✕ 收起安装表单" } else { "＋ 安装技能" }}
                </button>
                <label
                    class="flex items-center justify-center gap-1.5 px-2 py-1.5 rounded-xl border text-[11px] cursor-pointer hover:bg-muted/60"
                    title="上传技能包（.json）或 Markdown（# 技能名 开头）"
                >
                    {move || if uploading.get() { "上传中…" } else { "↑ 上传" }}
                    <input type="file" accept=".json,.md,.txt" class="hidden" on:change=on_upload/>
                </label>
            </div>

            <Show when=move || install_open.get()>
                <InstallForm
                    targets=targets
                    busy=installing
                    error=install_error
                    on_submit=submit_install
                />
            </Show>

            {move || match library.get() {
                None => view! { <Spinner/> }.into_any(),
                Some(Err(err)) => view! {
                    <div class="space-y-2">
                        <ErrorBanner error=err/>
                        <button
                            type="button"
                            class="nm-btn-mist-soft rounded-md px-3 py-1 text-xs"
                            on:click=move |_| refresh.update(|count| *count += 1)
                        >
                            "重试"
                        </button>
                    </div>
                }
                .into_any(),
                Some(Ok(data)) => {
                    let orphans = data.orphans.clone();
                    let assistant = data.by_category.assistant.clone();
                    let agent = data.by_category.agent.clone();
                    view! {
                        <div class="flex flex-col gap-3">
                            {(!orphans.is_empty()).then(|| {
                                let text = orphans
                                    .iter()
                                    .map(|owner| format!("{} 条技能归属到「{}」", owner.count, owner.agent_id))
                                    .collect::<Vec<_>>()
                                    .join("、");
                                view! {
                                    <div
                                        class="flex items-start gap-1.5 rounded-xl px-2 py-1.5 text-[11px] border"
                                        style="border-color:hsl(var(--destructive) / 0.4)"
                                        role="alert"
                                    >
                                        <span class="shrink-0 mt-0.5 text-destructive" aria-hidden="true">"⚠"</span>
                                        <span>
                                            {format!(
                                                "有 {text}，但智能体清单里没有它 —— 这些技能在「智能体」里永远看不到。请改归属，或把该智能体声明出来。"
                                            )}
                                        </span>
                                    </div>
                                }
                            })}
                            <LibrarySection
                                label="智能体 skills".to_string()
                                note="归对话智能体本体".to_string()
                                items=assistant
                                pending_delete=pending_delete
                                on_delete=do_delete
                            />
                            <LibrarySection
                                label="agent skills".to_string()
                                note="归各子智能体".to_string()
                                items=agent
                                pending_delete=pending_delete
                                on_delete=do_delete
                            />
                        </div>
                    }
                    .into_any()
                }
            }}
        </div>
    }
}

/// 技能库的一组（按分类）。
#[component]
fn LibrarySection(
    label: String,
    note: String,
    items: Vec<LibrarySkill>,
    pending_delete: RwSignal<Option<String>>,
    on_delete: Callback<LibrarySkill>,
) -> impl IntoView {
    let count = items.len();
    view! {
        <div class="flex flex-col gap-1">
            <div class="flex items-baseline gap-2 px-1">
                <span class="text-[11px] font-semibold">{label}</span>
                <span class="text-[11px] text-muted-foreground">{count}</span>
                <span class="text-[11px] text-muted-foreground truncate">{note}</span>
            </div>
            {if items.is_empty() {
                view! {
                    <div class="px-2 py-2 text-[11px] text-muted-foreground">"（这一类还没有技能）"</div>
                }
                .into_any()
            } else {
                items
                    .into_iter()
                    .map(|skill| {
                        let is_public = skill.is_public();
                        let name = skill.name.clone();
                        let id = skill.id.clone();
                        let color = skill.color_or_default().to_string();
                        let owner = skill.owner_label();
                        let description = skill.description.clone();
                        let id_for_busy = id.clone();
                        let busy = StoredValue::new(id_for_busy);
                        let is_busy = move || pending_delete.get().as_deref() == Some(busy.get_value().as_str());
                        let title = if is_public {
                            "删除（公共技能，影响所有用户）"
                        } else {
                            "删除（你自己的技能）"
                        };
                        view! {
                            <div
                                class="flex items-center gap-2 rounded-xl px-2 py-1.5 border"
                                data-skill=id.clone()
                            >
                                <span
                                    class="shrink-0 text-[13px]"
                                    style=format!("color:{color}")
                                    aria-hidden="true"
                                >
                                    "✦"
                                </span>
                                <div class="min-w-0 flex-1">
                                    <div class="flex items-center gap-1.5">
                                        <span class="text-[12px] font-medium truncate">{name.clone()}</span>
                                        {if is_public {
                                            view! {
                                                <span
                                                    class="shrink-0 text-[10px] px-1 rounded bg-muted text-muted-foreground"
                                                    title="内置 / 插件带，所有用户可见"
                                                >
                                                    "公共"
                                                </span>
                                            }
                                            .into_any()
                                        } else {
                                            view! {
                                                <span
                                                    class="shrink-0 text-[10px] px-1 rounded"
                                                    style="background:hsl(var(--mountain-cyan) / 0.12);color:hsl(var(--mountain-cyan))"
                                                    title="你自己上传的，只有你能看到"
                                                >
                                                    "私有"
                                                </span>
                                            }
                                            .into_any()
                                        }}
                                    </div>
                                    <div class="text-[11px] text-muted-foreground truncate">
                                        {if description.is_empty() {
                                            owner.clone()
                                        } else {
                                            format!("{owner} · {description}")
                                        }}
                                    </div>
                                </div>
                                <button
                                    type="button"
                                    on:click={
                                        let id = id.clone();
                                        move |_| {
                                            let id = id.clone();
                                            spawn_local(async move {
                                                match export_skill(&id).await {
                                                    Ok(value) => {
                                                        let file_name = value
                                                            .get("fileName")
                                                            .and_then(|v| v.as_str())
                                                            .unwrap_or("skill.json")
                                                            .to_string();
                                                        let package = value
                                                            .get("package")
                                                            .cloned()
                                                            .unwrap_or(serde_json::Value::Null);
                                                        let text = serde_json::to_string_pretty(&package)
                                                            .unwrap_or_default();
                                                        crate::features::export::formats::download(
                                                            &file_name,
                                                            &text,
                                                            "application/json",
                                                        );
                                                    }
                                                    Err(err) => push_toast(
                                                        ToastKind::Error,
                                                        format!("导出失败：{}", err.message),
                                                    ),
                                                }
                                            });
                                        }
                                    }
                                    class="shrink-0 w-6 h-6 flex items-center justify-center rounded-lg text-muted-foreground hover:text-foreground hover:bg-muted/60"
                                    aria-label=format!("导出技能 {name}")
                                    title="导出为可再次上传的 JSON 包"
                                >
                                    "↓"
                                </button>
                                <button
                                    type="button"
                                    on:click={
                                        let skill = skill.clone();
                                        move |_| on_delete.run(skill.clone())
                                    }
                                    disabled=is_busy
                                    class="shrink-0 w-6 h-6 flex items-center justify-center rounded-lg text-muted-foreground hover:text-destructive hover:bg-destructive/10 disabled:opacity-40"
                                    aria-label=format!("删除技能 {name}")
                                    title=title
                                >
                                    {move || if is_busy() { "…" } else { "🗑" }}
                                </button>
                            </div>
                        }
                    })
                    .collect_view()
                    .into_any()
            }}
        </div>
    }
}

/// 安装表单 —— 库只支持安装与删除，所以这是唯一入口。
#[component]
fn InstallForm(
    targets: LocalResource<Result<super::models::TargetsData, ApiError>>,
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    on_submit: Callback<InstallSkillInput>,
) -> impl IntoView {
    let id = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let system_prompt = RwSignal::new(String::new());
    // `"agent"` | `"assistant"`。
    let category = RwSignal::new("agent".to_string());
    let owner_agent = RwSignal::new(WRITER_AGENT_ID.to_string());

    let submit = move |_| {
        if busy.get_untracked() {
            return;
        }
        error.set(None);
        let id_value = id.get_untracked().trim().to_string();
        let name_value = name.get_untracked().trim().to_string();
        if id_value.is_empty() || name_value.is_empty() {
            error.set(Some("技能 id 与展示名称都不能为空".to_string()));
            return;
        }
        let is_agent = category.get_untracked() == "agent";
        let owner = owner_agent.get_untracked();
        if is_agent && owner.is_empty() {
            error.set(Some("agent skills 必须指定归属智能体".to_string()));
            return;
        }
        let description_value = description.get_untracked().trim().to_string();
        let system_prompt_value = system_prompt.get_untracked().trim().to_string();
        on_submit.run(InstallSkillInput {
            id: id_value,
            name: name_value,
            description: (!description_value.is_empty()).then_some(description_value),
            color: None,
            icon_key: None,
            category: if is_agent { "agent".to_string() } else { "assistant".to_string() },
            owner_agent: is_agent.then_some(owner),
            system_prompt: (!system_prompt_value.is_empty()).then_some(system_prompt_value),
            context_keys: None,
        });
    };

    let input_class = "px-2 py-1 rounded-md border bg-background text-[11px] w-full";
    let category_button = move |key: &'static str, label: &'static str| {
        view! {
            <button
                type="button"
                on:click=move |_| category.set(key.to_string())
                class="flex-1 px-2 py-1 rounded-lg text-[11px] border"
                style=move || {
                    if category.get() == key {
                        "background:hsl(var(--primary) / 0.12);border-color:hsl(var(--primary) / 0.5);font-weight:600"
                    } else {
                        "background:transparent;border-color:hsl(var(--border));font-weight:400"
                    }
                }
            >
                {label}
            </button>
        }
    };

    view! {
        <div class="flex flex-col gap-1.5 rounded-xl p-2 border">
            <div class="flex gap-1">
                {category_button("agent", "agent skills")}
                {category_button("assistant", "智能体 skills")}
            </div>

            <Show when=move || category.get() == "agent">
                <label class="flex items-center gap-1.5 text-[11px]">
                    <span class="text-muted-foreground shrink-0">"归属智能体"</span>
                    <select
                        class="flex-1 min-w-0 px-1.5 py-1 rounded-md border bg-background text-[11px]"
                        prop:value=move || owner_agent.get()
                        on:change=move |ev| owner_agent.set(event_target_value(&ev))
                    >
                        {move || {
                            let agents: Vec<SkillTargetView> = targets
                                .get()
                                .and_then(Result::ok)
                                .map(|data| data.targets.into_iter().filter(|t| t.is_agent()).collect())
                                .unwrap_or_default();
                            agents
                                .into_iter()
                                .map(|target| view! {
                                    <option value=target.id.clone()>{target.name.clone()}</option>
                                })
                                .collect_view()
                        }}
                    </select>
                </label>
            </Show>

            <input
                class=input_class
                type="text"
                placeholder="技能 id（字母数字，如 foreshadow-doctor）"
                prop:value=move || id.get()
                on:input=move |ev| id.set(event_target_value(&ev))
                spellcheck="false"
                autocomplete="off"
            />
            <input
                class=input_class
                type="text"
                placeholder="展示名称"
                prop:value=move || name.get()
                on:input=move |ev| name.set(event_target_value(&ev))
            />
            <input
                class=input_class
                type="text"
                placeholder="一句话描述"
                prop:value=move || description.get()
                on:input=move |ev| description.set(event_target_value(&ev))
            />
            <textarea
                class="px-2 py-1 rounded-md border bg-background text-[11px] resize-y"
                rows="3"
                placeholder="技能正文：叠加到 system prompt 的专家指导"
                prop:value=move || system_prompt.get()
                on:input=move |ev| system_prompt.set(event_target_value(&ev))
            ></textarea>

            {move || error.get().map(|message| view! {
                <div class="text-[11px] text-destructive" role="alert">{message}</div>
            })}

            <button
                type="button"
                disabled=move || busy.get()
                on:click=submit
                class="nm-btn-mist-primary px-2 py-1.5 rounded-lg text-[11px] disabled:opacity-50"
            >
                {move || if busy.get() { "安装中…" } else { "安装到技能库" }}
            </button>
        </div>
    }
}

// ============================================================
// 技能市场页签
// ============================================================

/// 技能市场：公共目录 + 「我装没装」。
///
/// 数据源 `GET /ai/skill-market`（`{data:{entries,byCategory}}`）；
/// 安装走与技能库同一个 `POST /ai/skill-library/install`，服务端会给 id 加
/// `${userId}:` 前缀装成私有副本。
#[component]
fn MarketTab() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let market = LocalResource::new(move || {
        let _ = refresh.get();
        async move { fetch_market().await }
    });
    let installing = RwSignal::new(None::<String>);
    let error = RwSignal::new(None::<String>);
    let (filter, set_filter) = signal(String::new());

    let do_install = Callback::new(move |entry: MarketEntry| {
        if installing.get_untracked().is_some() {
            return;
        }
        installing.set(Some(entry.id.clone()));
        error.set(None);
        let id = entry.id.clone();
        let name = entry.name.clone();
        spawn_local(async move {
            let input = InstallSkillInput {
                id: entry.id.clone(),
                name: entry.name.clone(),
                description: (!entry.description.is_empty()).then(|| entry.description.clone()),
                color: None,
                icon_key: None,
                category: if entry.category.is_empty() { "agent".into() } else { entry.category.clone() },
                owner_agent: entry.owner_agent.clone(),
                system_prompt: (!entry.system_prompt.is_empty()).then(|| entry.system_prompt.clone()),
                context_keys: None,
            };
            match install_skill(&input).await {
                Ok(skill) => {
                    push_toast(ToastKind::Success, format!("已安装「{}」", skill.name));
                    refresh.update(|count| *count += 1);
                }
                Err(err) => {
                    error.set(Some(format!("{}: {}", err.code, err.message)));
                    let _ = (id, name);
                }
            }
            installing.set(None);
        });
    });

    view! {
        <div class="flex flex-col gap-2">
            <div class="flex items-center gap-2">
                <input
                    class="flex-1 rounded-lg border border-input bg-background px-2 py-1 text-[11px] outline-none focus:ring-1 focus:ring-ring"
                    placeholder="搜索技能名或描述…"
                    prop:value=move || filter.get()
                    on:input=move |ev| set_filter.set(event_target_value(&ev))
                />
                <button
                    type="button"
                    class="rounded-lg border px-2 py-1 text-[11px] hover:bg-muted/60"
                    on:click=move |_| refresh.update(|count| *count += 1)
                >
                    "刷新"
                </button>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            {move || match market.get() {
                None => view! { <Spinner/> }.into_any(),
                Some(Err(err)) => view! {
                    <div class="space-y-2">
                        <ErrorBanner error=err/>
                        <button
                            type="button"
                            class="nm-btn-mist-soft rounded-md px-3 py-1 text-xs"
                            on:click=move |_| refresh.update(|count| *count += 1)
                        >
                            "重试"
                        </button>
                    </div>
                }
                .into_any(),
                Some(Ok(data)) => {
                    let q = filter.get().to_lowercase();
                    let items: Vec<MarketEntry> = data
                        .entries
                        .into_iter()
                        .filter(|entry| {
                            q.is_empty()
                                || entry.name.to_lowercase().contains(&q)
                                || entry.description.to_lowercase().contains(&q)
                        })
                        .collect();
                    if items.is_empty() {
                        return view! {
                            <EmptyState
                                title="没有匹配的技能".to_string()
                                hint="换个关键词，或点「刷新」重新拉取目录".to_string()
                            />
                        }
                        .into_any();
                    }
                    view! {
                        <div class="flex flex-col gap-1">
                            {items.into_iter().map(|entry| {
                                let id = entry.id.clone();
                                let busy = move || installing.get().as_deref() == Some(id.as_str());
                                let installed = entry.installed;
                                let owner_unknown = entry.owner_agent.is_some() && !entry.owner_known;
                                let name = entry.name.clone();
                                let description = entry.description.clone();
                                let version = entry.version.clone();
                                let tags = entry.tags.clone();
                                view! {
                                    <div class="rounded-xl border px-2 py-1.5">
                                        <div class="flex items-center gap-2">
                                            <span class="text-[12px] font-medium truncate">{name}</span>
                                            <span class="text-[10px] text-muted-foreground shrink-0">
                                                {if version.is_empty() { String::new() } else { format!("v{version}") }}
                                            </span>
                                            <button
                                                type="button"
                                                class="ml-auto shrink-0 rounded-lg px-2 py-0.5 text-[10px] disabled:opacity-50"
                                                style=if installed {
                                                    "border:1px solid hsl(var(--border));color:hsl(var(--muted-foreground))"
                                                } else {
                                                    "background:hsl(var(--primary));color:hsl(var(--primary-foreground))"
                                                }
                                                disabled=move || installed || busy()
                                                on:click={
                                                    let entry = entry.clone();
                                                    move |_| do_install.run(entry.clone())
                                                }
                                            >
                                                {if installed { "已安装" } else if busy() { "安装中…" } else { "安装" }}
                                            </button>
                                        </div>
                                        <div class="mt-0.5 text-[11px] text-muted-foreground">{description}</div>
                                        <div class="mt-1 flex flex-wrap items-center gap-1 text-[10px] text-muted-foreground">
                                            {(!tags.is_empty()).then(|| tags.iter().map(|tag| view! {
                                                <span class="rounded bg-muted px-1 py-0.5">{tag.clone()}</span>
                                            }).collect_view())}
                                            {owner_unknown.then(|| view! {
                                                <span class="rounded px-1 py-0.5 text-destructive" style="background:hsl(var(--destructive) / 0.1)">
                                                    "归属智能体未声明"
                                                </span>
                                            })}
                                        </div>
                                    </div>
                                }
                            }).collect_view()}
                        </div>
                    }
                    .into_any()
                }
            }}
        </div>
    }
}

// ============================================================
// 智能体页签
// ============================================================

#[component]
fn AgentsTab() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let targets = LocalResource::new(move || {
        let _ = refresh.get();
        async move { fetch_targets().await }
    });
    let selected = RwSignal::new(None::<String>);
    let agent_id = RwSignal::new(String::new());
    let bump = Callback::new(move |_: ()| refresh.update(|count| *count += 1));

    view! {
        {move || match selected.get() {
            Some(current) => {
                let name = targets
                    .get()
                    .and_then(Result::ok)
                    .and_then(|data| data.targets.into_iter().find(|target| target.id == current));
                view! {
                    <div class="flex flex-col gap-2 p-1">
                        <div class="flex items-center gap-2">
                            <button
                                type="button"
                                on:click=move |_| selected.set(None)
                                class="shrink-0 flex items-center gap-0.5 text-[11px] text-muted-foreground hover:text-foreground"
                            >
                                "‹ 全部智能体"
                            </button>
                            <div class="flex-1"></div>
                            {name.as_ref().map(|target| view! {
                                <span class="text-[11px] text-muted-foreground">{target.group.clone()}</span>
                            })}
                        </div>
                        {name.map(|target| view! {
                            <div class="flex items-center gap-2">
                                <AgentAvatar short=target.short.clone() color=target.color_or_default().to_string() size=26/>
                                <div class="min-w-0">
                                    <div class="text-[12px] font-semibold truncate">{target.name.clone()}</div>
                                    <div class="text-[11px] text-muted-foreground truncate">
                                        {target.description.clone()}
                                    </div>
                                </div>
                            </div>
                        })}
                        <AgentSkillList agent_id=agent_id on_changed=Some(bump)/>
                    </div>
                }
                .into_any()
            }
            None => {
                match targets.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => view! {
                        <div class="space-y-2">
                            <ErrorBanner error=err/>
                            <button
                                type="button"
                                class="nm-btn-mist-soft rounded-md px-3 py-1 text-xs"
                                on:click=move |_| refresh.update(|count| *count += 1)
                            >
                                "重试"
                            </button>
                        </div>
                    }
                    .into_any(),
                    Some(Ok(data)) if data.targets.is_empty() => view! {
                        <EmptyState
                            title="没有已声明的智能体".to_string()
                            hint="插件声明智能体后会出现在这里".to_string()
                        />
                    }
                    .into_any(),
                    Some(Ok(data)) => {
                        let mut groups: Vec<String> = Vec::new();
                        for target in &data.targets {
                            if !groups.iter().any(|group| group == &target.group) {
                                groups.push(target.group.clone());
                            }
                        }
                        view! {
                            <div class="flex flex-col gap-2">
                                {groups.into_iter().map(|group| {
                                    let items: Vec<SkillTargetView> = data
                                        .targets
                                        .iter()
                                        .filter(|target| target.group == group)
                                        .cloned()
                                        .collect();
                                    view! {
                                        <div class="flex flex-col gap-1">
                                            <div class="px-1 text-[11px] text-muted-foreground">{group}</div>
                                            {items.into_iter().map(|target| {
                                                let id = target.id.clone();
                                                let pick = move |_| {
                                                    agent_id.set(id.clone());
                                                    selected.set(Some(id.clone()));
                                                };
                                                let count_style = if target.enabled > 0 {
                                                    format!("color:{}", target.color_or_default())
                                                } else {
                                                    "color:hsl(var(--muted-foreground))".to_string()
                                                };
                                                view! {
                                                    <button
                                                        type="button"
                                                        data-agent=target.id.clone()
                                                        on:click=pick
                                                        class="flex items-center gap-2 rounded-xl px-2 py-1.5 border text-left transition-colors hover:bg-muted/50"
                                                    >
                                                        <AgentAvatar
                                                            short=target.short.clone()
                                                            color=target.color_or_default().to_string()
                                                        />
                                                        <div class="min-w-0 flex-1">
                                                            <div class="text-[12px] font-medium truncate">
                                                                {target.name.clone()}
                                                            </div>
                                                            <div class="text-[11px] text-muted-foreground truncate">
                                                                {target.description.clone()}
                                                            </div>
                                                        </div>
                                                        <span class="shrink-0 text-[11px]" style=count_style>
                                                            {format!("{}/{}", target.enabled, target.total)}
                                                        </span>
                                                        <span class="shrink-0 text-muted-foreground" aria-hidden="true">
                                                            "›"
                                                        </span>
                                                    </button>
                                                }
                                            }).collect_view()}
                                        </div>
                                    }
                                }).collect_view()}
                            </div>
                        }
                        .into_any()
                    }
                }
            }
        }}
    }
}

/// 智能体头像（色底 + 单字）。
#[component]
fn AgentAvatar(
    short: String,
    color: String,
    #[prop(default = 22)] size: i32,
) -> impl IntoView {
    let style = format!(
        "width:{size}px;height:{size}px;background:{color}22;color:{color};font-size:{}px;border:1px solid {color}55;",
        (size as f32) * 0.5,
    );
    view! {
        <span
            class="shrink-0 flex items-center justify-center rounded-full font-semibold"
            style=style
            aria-hidden="true"
        >
            {short}
        </span>
    }
}

// ============================================================
// 某智能体的技能列表（通用件）
// ============================================================

/// 数据来自 `GET /api/ai/skill-targets/{agentId}`（技能 + 开关一起下发）。
///
/// `agent_id` 用信号而不是字符串：切换智能体时组件可能被复用，信号变化能保证重新拉取。
#[component]
fn AgentSkillList(
    agent_id: RwSignal<String>,
    on_changed: Option<Callback<()>>,
) -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let data = RwSignal::new(None::<TargetSkillsData>);
    let loading = RwSignal::new(true);
    let error = RwSignal::new(None::<ApiError>);
    let pending = RwSignal::new(HashSet::<String>::new());
    let bulk_busy = RwSignal::new(false);

    Effect::new(move |_| {
        let _ = refresh.get();
        let id = agent_id.get();
        if id.is_empty() {
            return;
        }
        loading.set(true);
        error.set(None);
        spawn_local(async move {
            match fetch_target_skills(&id).await {
                Ok(view) => data.set(Some(view)),
                Err(err) => {
                    data.set(None);
                    error.set(Some(err));
                }
            }
            loading.set(false);
        });
    });

    let on_toggle = Callback::new(move |(skill_id, next): (String, bool)| {
        if pending.get_untracked().contains(&skill_id) {
            return;
        }
        pending.update(|set| {
            set.insert(skill_id.clone());
        });
        let id = agent_id.get_untracked();
        spawn_local(async move {
            match toggle_skill(&id, &skill_id, next).await {
                Ok(_) => {
                    data.update(|view| {
                        if let Some(view) = view {
                            let mut enabled_count = 0;
                            for skill in &mut view.skills {
                                if skill.skill.id == skill_id {
                                    skill.enabled = next;
                                    skill.configured = true;
                                }
                                if skill.enabled {
                                    enabled_count += 1;
                                }
                            }
                            view.target.enabled = enabled_count;
                        }
                    });
                    if let Some(cb) = on_changed {
                        cb.run(());
                    }
                }
                Err(err) => push_toast(ToastKind::Error, err.message),
            }
            pending.update(|set| {
                set.remove(&skill_id);
            });
        });
    });

    let on_all = Callback::new(move |next: bool| {
        if bulk_busy.get_untracked() {
            return;
        }
        bulk_busy.set(true);
        let id = agent_id.get_untracked();
        spawn_local(async move {
            match toggle_all_skills(&id, next).await {
                Ok(result) => {
                    data.update(|view| {
                        if let Some(view) = view {
                            for skill in &mut view.skills {
                                skill.enabled = next;
                                skill.configured = true;
                            }
                            view.target.enabled = if next { view.skills.len() as i64 } else { 0 };
                        }
                    });
                    push_toast(
                        ToastKind::Success,
                        format!("已{} {} 条技能", if next { "开启" } else { "关闭" }, result.count),
                    );
                    if let Some(cb) = on_changed {
                        cb.run(());
                    }
                }
                Err(err) => push_toast(ToastKind::Error, err.message),
            }
            bulk_busy.set(false);
        });
    });

    view! {
        {move || {
            if loading.get() && data.get().is_none() {
                return view! { <Spinner/> }.into_any();
            }
            if let Some(err) = error.get() {
                return view! {
                    <div class="space-y-2">
                        <ErrorBanner error=err/>
                        <button
                            type="button"
                            class="nm-btn-mist-soft rounded-md px-3 py-1 text-xs"
                            on:click=move |_| refresh.update(|count| *count += 1)
                        >
                            "重试"
                        </button>
                    </div>
                }
                .into_any();
            }
            let Some(view_data) = data.get() else {
                return ().into_any();
            };
            let skill_count = view_data.skills.len();
            let target_name = view_data.target.name.clone();
            let enabled = view_data.target.enabled;
            let total = view_data.target.total;
            let skills = view_data.skills;
            view! {
                <div class="flex flex-col gap-2">
                    <div class="flex items-center gap-2 px-1">
                        <span class="text-[11px] text-muted-foreground">
                            "已开启 "
                            <span class="text-foreground font-semibold">{enabled}</span>
                            " / "
                            {total}
                        </span>
                        <div class="flex-1"></div>
                        <button
                            type="button"
                            disabled=move || bulk_busy.get() || skill_count == 0
                            on:click=move |_| on_all.run(true)
                            class="text-[11px] px-1.5 py-0.5 rounded-md border hover:bg-muted/60 disabled:opacity-40"
                        >
                            "全部开启"
                        </button>
                        <button
                            type="button"
                            disabled=move || bulk_busy.get() || skill_count == 0
                            on:click=move |_| on_all.run(false)
                            class="text-[11px] px-1.5 py-0.5 rounded-md border hover:bg-muted/60 disabled:opacity-40"
                        >
                            "全部关闭"
                        </button>
                    </div>

                    {if skills.is_empty() {
                        view! {
                            <div class="flex flex-col items-center gap-1.5 py-6 text-[11px] text-muted-foreground" role="status">
                                <span aria-hidden="true">"🗂"</span>
                                <div>{format!("{target_name}名下还没有技能")}</div>
                                <div class="opacity-80">
                                    "去「技能库」安装，或把已有技能的归属改到它"
                                </div>
                            </div>
                        }
                        .into_any()
                    } else {
                        skills
                            .into_iter()
                            .map(|skill| render_skill_row(skill, pending, on_toggle))
                            .collect_view()
                            .into_any()
                    }}
                </div>
            }
            .into_any()
        }}
    }
}

fn render_skill_row(
    skill: TargetSkill,
    pending: RwSignal<HashSet<String>>,
    on_toggle: Callback<(String, bool)>,
) -> AnyView {
    let id = skill.skill.id.clone();
    let name = skill.skill.name.clone();
    let description = skill.skill.description.clone();
    let color = skill.skill.color_or_default().to_string();
    let enabled = skill.enabled;
    let installed = skill.skill.source == "installed";
    let border = if enabled {
        format!("border-color:{color}66;background:{color}12")
    } else {
        "border-color:hsl(var(--border) / 0.6);background:transparent".to_string()
    };
    let busy = move || pending.get().contains(&id);
    let label = format!("{name} 技能开关");

    view! {
        <div
            class="flex items-center gap-2 rounded-xl px-2 py-1.5 border"
            data-skill=skill.skill.id.clone()
            data-enabled=if enabled { "true" } else { "false" }
            style=border
        >
            <span class="shrink-0 text-[13px]" style=format!("color:{color}") aria-hidden="true">
                "✦"
            </span>
            <div class="min-w-0 flex-1">
                <div class="text-[12px] font-medium truncate flex items-center gap-1.5">
                    <span class="truncate">{name.clone()}</span>
                    {installed.then(|| view! {
                        <span class="shrink-0 text-[10px] px-1 rounded bg-muted text-muted-foreground">
                            "已装"
                        </span>
                    })}
                </div>
                {(!description.is_empty()).then(|| view! {
                    <div class="text-[11px] text-muted-foreground leading-tight truncate">
                        {description.clone()}
                    </div>
                })}
            </div>
            <SkillSwitch
                enabled=enabled
                busy=busy()
                label=label
                on_change={
                    let skill_id = skill.skill.id.clone();
                    Callback::new(move |next: bool| on_toggle.run((skill_id.clone(), next)))
                }
            />
        </div>
    }
    .into_any()
}

/// 把 `<input type="file">` 选中的文件读成 UTF-8 文本（技能包 / Markdown）。
///
/// 用 FileReader.readAsText：技能包是文本，不需要 data URL。
fn read_file_text(file: &web_sys::File, on_done: impl FnOnce(Result<String, String>) + 'static) {
    use wasm_bindgen::JsCast;
    let Some(window) = web_sys::window() else {
        on_done(Err("没有 window".into()));
        return;
    };
    let Ok(ctor) = js_sys::Reflect::get(&window, &"FileReader".into()) else {
        on_done(Err("浏览器不支持 FileReader".into()));
        return;
    };
    let Ok(ctor) = ctor.dyn_into::<js_sys::Function>() else {
        on_done(Err("FileReader 不可构造".into()));
        return;
    };
    let Ok(reader) = ctor.call0(&window) else {
        on_done(Err("无法创建 FileReader".into()));
        return;
    };
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(on_done)));
    let slot_load = std::rc::Rc::clone(&slot);
    let reader_load = reader.clone();
    let on_load = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        let result = js_sys::Reflect::get(&reader_load, &"result".into())
            .ok()
            .and_then(|value| value.as_string());
        if let Some(callback) = slot_load.borrow_mut().take() {
            match result {
                Some(text) => callback(Ok(text)),
                None => callback(Err("读取文件失败".into())),
            }
        }
    });
    let _ = js_sys::Reflect::set(&reader, &"onload".into(), on_load.as_ref().unchecked_ref());
    on_load.forget();
    let slot_error = std::rc::Rc::clone(&slot);
    let on_error = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        if let Some(callback) = slot_error.borrow_mut().take() {
            callback(Err("读取文件失败".into()));
        }
    });
    let _ = js_sys::Reflect::set(&reader, &"onerror".into(), on_error.as_ref().unchecked_ref());
    on_error.forget();
    if let Ok(read) = js_sys::Reflect::get(&reader, &"readAsText".into()) {
        if let Some(read) = read.dyn_ref::<js_sys::Function>() {
            let _ = read.call1(&reader, file);
        }
    }
}

//! 势力面板（React `apps/plugins/manual/worldbuilding/src/web/index.tsx` 的移植）。
//!
//! **真实数据来源（已核对 React 版）**：不是 `characters` 实体表，而是
//! 世界观插件的服务端路由 `GET/POST/DELETE /api/plugins/worldbuilding`。
//! 插件把势力存在**插件 KV**（`faction:*`）里，项目隔离；字段为
//! `id / name / description / alignment / goals / appearances`。React 版的
//! 面板只读 `name / alignment / appearances`，本移植额外展示描述、目标与标签。
//!
//! 降级实现：若该插件路由不可用（插件未启用 / 尚未加载 / 404），改用
//! `characters::list` 拉取角色并按「角色 + 标签」浏览与筛选。这是**明确标注的
//! 降级**，不是势力实体表；界面会显示提示条。

use std::collections::HashSet;

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, EmptyState, Icon, Spinner, ToastKind};
use crate::features::entities::characters::{self, Character};
use crate::services::ApiError;

use super::plugin_request;

const ENDPOINT: &str = "/api/plugins/worldbuilding";

// ============================================================
// 数据合同（与世界观插件 server/index.ts 对齐）
// ============================================================

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FactionDto {
    id: String,
    name: String,
    description: String,
    alignment: String,
    goals: Vec<String>,
    appearances: i64,
    created_at: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct FactionsResponse {
    factions: Vec<FactionDto>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct FactionCreated {
    faction: Option<FactionDto>,
}

/// 面板内部统一模型（插件势力与角色降级共用）。
#[derive(Clone, Debug, Default, PartialEq)]
struct FactionItem {
    id: String,
    name: String,
    alignment: String,
    appearances: i64,
    tags: Vec<String>,
    description: String,
    goals: Vec<String>,
}

fn from_dto(dto: FactionDto) -> FactionItem {
    FactionItem {
        id: dto.id,
        name: if dto.name.trim().is_empty() {
            "未命名势力".to_string()
        } else {
            dto.name
        },
        alignment: if dto.alignment.trim().is_empty() {
            "中立".to_string()
        } else {
            dto.alignment
        },
        appearances: dto.appearances,
        tags: Vec::new(),
        description: dto.description,
        goals: dto.goals,
    }
}

fn role_label(role: Option<&str>) -> String {
    match role {
        Some("protagonist") => "主角",
        Some("femaleLead") => "女主",
        Some("supporting") => "配角",
        Some("minor") => "路人甲",
        Some(other) if !other.trim().is_empty() => other,
        _ => "角色",
    }
    .to_string()
}

fn from_character(character: Character) -> FactionItem {
    let id = character.id;
    let name = if character.name.trim().is_empty() {
        "未命名角色".to_string()
    } else {
        character.name
    };
    let alignment = role_label(character.role.as_deref());
    let appearances = character.chapters.len() as i64;
    let tags = character.tags;
    let description = character
        .personality
        .or(character.backstory)
        .unwrap_or_default();
    FactionItem {
        id,
        name,
        alignment,
        appearances,
        tags,
        description,
        goals: Vec::new(),
    }
}

// ============================================================
// 网络
// ============================================================

/// 返回 `(是否降级, 条目)`。
async fn load_factions(pid: &str) -> Result<(bool, Vec<FactionItem>), ApiError> {
    match plugin_request::<FactionsResponse>("GET", ENDPOINT, pid, None).await {
        Ok(response) => Ok((
            false,
            response.factions.into_iter().map(from_dto).collect(),
        )),
        Err(primary) => match characters::list(pid).await {
            Ok(list) => Ok((true, list.into_iter().map(from_character).collect())),
            Err(fallback_err) => Err(ApiError {
                status: primary.status,
                code: primary.code,
                message: format!(
                    "势力接口不可用（{}）；角色降级也失败（{}）",
                    primary.message, fallback_err.message
                ),
            }),
        },
    }
}

async fn refresh_factions(
    pid: String,
    items: RwSignal<Vec<FactionItem>>,
    fallback: RwSignal<bool>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) {
    loading.set(true);
    error.set(None);
    match load_factions(&pid).await {
        Ok((is_fallback, list)) => {
            fallback.set(is_fallback);
            items.set(list);
        }
        Err(err) => error.set(Some(err.message)),
    }
    loading.set(false);
}

fn start_load(
    pid: StoredValue<String>,
    items: RwSignal<Vec<FactionItem>>,
    fallback: RwSignal<bool>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) {
    let pid_v = pid.get_value();
    if pid_v.trim().is_empty() {
        error.set(Some("缺少项目 id".into()));
        return;
    }
    spawn_local(refresh_factions(pid_v, items, fallback, loading, error));
}

#[allow(clippy::too_many_arguments)]
async fn create_faction(
    pid: String,
    name: String,
    alignment: String,
    description: String,
    creating: RwSignal<bool>,
    new_name: RwSignal<String>,
    new_description: RwSignal<String>,
    items: RwSignal<Vec<FactionItem>>,
    fallback: RwSignal<bool>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) {
    creating.set(true);
    let body = json!({
        "name": name,
        "alignment": alignment,
        "description": description,
    });
    match plugin_request::<FactionCreated>("POST", ENDPOINT, &pid, Some(&body)).await {
        Ok(_) => {
            new_name.set(String::new());
            new_description.set(String::new());
            push_toast(ToastKind::Success, "已新增势力");
            refresh_factions(pid, items, fallback, loading, error).await;
        }
        Err(err) => {
            let message = format!("新增势力失败：{}", err.message);
            error.set(Some(message.clone()));
            push_toast(ToastKind::Error, message);
        }
    }
    creating.set(false);
}

async fn delete_faction(
    pid: String,
    faction_id: String,
    items: RwSignal<Vec<FactionItem>>,
    fallback: RwSignal<bool>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) {
    let path = format!("{ENDPOINT}/{faction_id}");
    match plugin_request::<Value>("DELETE", &path, &pid, None).await {
        Ok(_) => {
            push_toast(ToastKind::Success, "已删除势力");
            refresh_factions(pid, items, fallback, loading, error).await;
        }
        Err(err) => {
            let message = format!("删除势力失败：{}", err.message);
            error.set(Some(message.clone()));
            push_toast(ToastKind::Error, message);
        }
    }
}

// ============================================================
// 筛选
// ============================================================

/// 插件模式按阵营分组，降级模式按角色标签分组。
fn faction_chips(items: &[FactionItem], fallback: bool) -> Vec<String> {
    let mut values: HashSet<String> = HashSet::new();
    for item in items {
        if fallback {
            for tag in &item.tags {
                let tag = tag.trim();
                if !tag.is_empty() {
                    values.insert(tag.to_string());
                }
            }
        } else {
            let alignment = item.alignment.trim();
            if !alignment.is_empty() {
                values.insert(alignment.to_string());
            }
        }
    }
    let mut rest: Vec<String> = values.into_iter().collect();
    rest.sort();
    let mut chips = vec!["全部".to_string()];
    chips.extend(rest);
    chips
}

fn filtered_items(
    items: &[FactionItem],
    fallback: bool,
    query: &str,
    requested_filter: &str,
) -> Vec<FactionItem> {
    let query = query.trim().to_lowercase();
    let chips = faction_chips(items, fallback);
    let active = if chips.iter().any(|chip| chip == requested_filter) {
        requested_filter.to_string()
    } else {
        "全部".to_string()
    };
    items
        .iter()
        .filter(|item| {
            let matches_query = query.is_empty()
                || item.name.to_lowercase().contains(&query)
                || item.description.to_lowercase().contains(&query)
                || item.tags.iter().any(|tag| tag.to_lowercase().contains(&query));
            let matches_filter = active == "全部"
                || if fallback {
                    item.tags.iter().any(|tag| tag == &active)
                } else {
                    item.alignment == active
                };
            matches_query && matches_filter
        })
        .cloned()
        .collect()
}

// ============================================================
// 面板
// ============================================================

#[component]
pub fn FactionsPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let items = RwSignal::new(Vec::<FactionItem>::new());
    let fallback = RwSignal::new(false);
    let loading = RwSignal::new(true);
    let error = RwSignal::new(None::<String>);
    let search = RwSignal::new(String::new());
    let filter = RwSignal::new("全部".to_string());
    let new_name = RwSignal::new(String::new());
    let new_alignment = RwSignal::new("中立".to_string());
    let new_description = RwSignal::new(String::new());
    let creating = RwSignal::new(false);

    start_load(pid, items, fallback, loading, error);

    let filtered = Signal::derive(move || {
        filtered_items(
            &items.get(),
            fallback.get(),
            &search.get(),
            &filter.get(),
        )
    });

    let refresh_click = move |_| {
        start_load(pid, items, fallback, loading, error);
    };

    let create_click = move |_| {
        let name = new_name.get_untracked().trim().to_string();
        if name.is_empty() {
            push_toast(ToastKind::Info, "请输入势力名称");
            return;
        }
        if creating.get_untracked() {
            return;
        }
        spawn_local(create_faction(
            pid.get_value(),
            name,
            new_alignment.get_untracked(),
            new_description.get_untracked(),
            creating,
            new_name,
            new_description,
            items,
            fallback,
            loading,
            error,
        ));
    };

    view! {
        <div class="h-full overflow-y-auto p-4">
            <header class="flex flex-wrap items-center gap-2">
                <h2 class="mc-title flex items-center gap-2">
                    <Icon name="users" size=18/>
                    "势力"
                </h2>
                <span class="text-xs text-muted-foreground">
                    {move || if fallback.get() { "降级：角色 + 标签" } else { "世界观插件" }}
                </span>
                <button
                    type="button"
                    class="mc-hotbar-btn ml-auto flex items-center gap-1 px-2 py-1 text-xs"
                    on:click=refresh_click
                    disabled=move || loading.get()
                >
                    <Icon name="activity" size=13/>
                    "刷新"
                </button>
            </header>

            <Show when=move || error.get().is_some()>
                <div class="mt-3 rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            {move || {
                if loading.get() && items.get().is_empty() {
                    view! { <Spinner/> }.into_any()
                } else if error.get().is_some() && items.get().is_empty() {
                    view! {
                        <div class="mt-3">
                            <EmptyState
                                title="势力加载失败".to_string()
                                hint="插件接口与角色降级都不可用；请检查登录状态或插件是否启用，然后点「刷新」重试。".to_string()
                            />
                        </div>
                    }.into_any()
                } else {
                    view! {
                        <div class="mt-3 flex flex-col gap-3">
                            <Show when=move || fallback.get()>
                                <div class="rounded border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-700">
                                    "势力插件接口 /api/plugins/worldbuilding 不可用，已降级为「角色 + 标签」浏览。"
                                    "React 版势力数据的真实来源是该插件路由写入的插件 KV（name / alignment / appearances / goals）。"
                                </div>
                            </Show>

                            <Show when=move || !fallback.get()>
                                <div class="flex flex-wrap items-center gap-2">
                                    <input
                                        type="text"
                                        class="mc-hotbar-btn min-w-40 flex-1 px-2 py-1 text-xs"
                                        placeholder="新势力名称..."
                                        prop:value=move || new_name.get()
                                        on:input=move |ev| new_name.set(event_target_value(&ev))
                                    />
                                    <select
                                        class="mc-hotbar-btn px-2 py-1 text-xs"
                                        prop:value=move || new_alignment.get()
                                        on:change=move |ev| new_alignment.set(event_target_value(&ev))
                                    >
                                        <option value="正派">"正派"</option>
                                        <option value="反派">"反派"</option>
                                        <option value="中立">"中立"</option>
                                    </select>
                                    <input
                                        type="text"
                                        class="mc-hotbar-btn min-w-40 flex-1 px-2 py-1 text-xs"
                                        placeholder="描述（可选）"
                                        prop:value=move || new_description.get()
                                        on:input=move |ev| new_description.set(event_target_value(&ev))
                                    />
                                    <button
                                        type="button"
                                        class="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
                                        disabled=move || creating.get()
                                        on:click=create_click
                                    >
                                        <Icon name="plus" size=12/>
                                        {move || if creating.get() { "新增中…" } else { "新增" }}
                                    </button>
                                </div>
                            </Show>

                            <div class="flex flex-wrap items-center gap-2">
                                <input
                                    type="search"
                                    class="mc-hotbar-btn min-w-40 flex-1 px-2 py-1 text-xs"
                                    placeholder="搜索名称 / 描述 / 标签"
                                    prop:value=move || search.get()
                                    on:input=move |ev| search.set(event_target_value(&ev))
                                />
                                <span class="text-xs text-muted-foreground">
                                    {move || format!("{} 项", filtered.get().len())}
                                </span>
                            </div>

                            <div class="flex flex-wrap gap-1.5">
                                {move || {
                                    let list = items.get();
                                    let fallback_mode = fallback.get();
                                    let chips = faction_chips(&list, fallback_mode);
                                    let requested = filter.get();
                                    let active = if chips.iter().any(|chip| chip == &requested) {
                                        requested
                                    } else {
                                        "全部".to_string()
                                    };
                                    chips.into_iter().map(|chip| {
                                        let is_active = chip == active;
                                        let value = chip.clone();
                                        view! {
                                            <button
                                                type="button"
                                                class=if is_active {
                                                    "mc-hotbar-btn px-2 py-0.5 text-xs border border-primary/50 text-primary"
                                                } else {
                                                    "mc-hotbar-btn px-2 py-0.5 text-xs text-muted-foreground"
                                                }
                                                on:click=move |_| filter.set(value.clone())
                                            >
                                                {chip}
                                            </button>
                                        }
                                    }).collect_view()
                                }}
                            </div>

                            <div class="space-y-2">
                                {move || {
                                    let list = filtered.get();
                                    if list.is_empty() {
                                        view! {
                                            <EmptyState
                                                title=if fallback.get() {
                                                    "暂无带标签的角色".to_string()
                                                } else {
                                                    "暂无势力".to_string()
                                                }
                                                hint=if fallback.get() {
                                                    "降级模式只展示角色及其标签；可先去角色面板补充标签。".to_string()
                                                } else {
                                                    "输入名称创建第一个势力，或调整筛选条件。".to_string()
                                                }
                                            />
                                        }.into_any()
                                    } else {
                                        let fallback_mode = fallback.get();
                                        list.into_iter().map(|item| {
                                            faction_card(item, fallback_mode, pid, items, fallback, loading, error)
                                        }).collect_view().into_any()
                                    }
                                }}
                            </div>
                        </div>
                    }.into_any()
                }
            }}
        </div>
    }
}

fn faction_card(
    item: FactionItem,
    fallback_mode: bool,
    pid: StoredValue<String>,
    items: RwSignal<Vec<FactionItem>>,
    fallback: RwSignal<bool>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) -> AnyView {
    let id = item.id;
    let name = item.name;
    let alignment = item.alignment;
    let appearances = item.appearances;
    let description = item.description;
    let goals = item.goals;
    let tags = item.tags;
    let id_for_delete = id.clone();
    let pid_value = pid.get_value();

    view! {
        <div class="space-y-1 rounded-lg border p-3">
            <div class="flex items-center justify-between gap-2">
                <span class="font-medium">{name}</span>
                <div class="flex items-center gap-2">
                    <span
                        class="rounded-full px-2 py-0.5 text-xs"
                        style="background:hsl(var(--mountain-pale));"
                    >
                        {alignment}
                    </span>
                    {if fallback_mode {
                        view! {}.into_any()
                    } else {
                        view! {
                            <button
                                type="button"
                                class="text-muted-foreground hover:text-destructive"
                                title="删除势力"
                                on:click=move |_| {
                                    spawn_local(delete_faction(
                                        pid_value.clone(),
                                        id_for_delete.clone(),
                                        items,
                                        fallback,
                                        loading,
                                        error,
                                    ));
                                }
                            >
                                <Icon name="trash-2" size=12/>
                            </button>
                        }.into_any()
                    }}
                </div>
            </div>
            <div class="text-xs opacity-60">{format!("出场 {appearances} 次")}</div>
            {if description.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <p class="text-xs text-muted-foreground">{description}</p>
                }.into_any()
            }}
            {if goals.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <div class="text-[11px] text-muted-foreground">
                        {format!("目标：{}", goals.join("、"))}
                    </div>
                }.into_any()
            }}
            {if tags.is_empty() {
                view! {}.into_any()
            } else {
                view! {
                    <div class="flex flex-wrap gap-1">
                        {tags.into_iter().map(|tag| {
                            view! {
                                <span class="rounded border border-border/60 px-1.5 py-0.5 text-[10px] text-muted-foreground">
                                    {tag}
                                </span>
                            }
                        }).collect_view()}
                    </div>
                }.into_any()
            }}
        </div>
    }
    .into_any()
}

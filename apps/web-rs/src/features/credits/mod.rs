//! 系统积分（对应 React 版 `knowledge/CreditLedger.tsx`）。
//!
//! 后端：`GET /api/credits/projects/:pid`、`POST /api/credits`、
//! `PUT/DELETE /api/credits/:id`。金额在后端是 JSON number，可能为小数。

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};
use crate::features::editor::CURRENT_CHAPTER_STORAGE_KEY;
use crate::features::writing::api::{chapter_option_label, list_chapters, ChapterTitleIndex};
use crate::services::{api_delete, api_get, api_post, set_current_project_id, ApiError};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credit {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub character_id: Option<String>,
    /// 解析后的章序；章节已删 / 找不到时后端可能返回 null。
    #[serde(default)]
    pub chapter: Option<i64>,
    /// 章节 id（新契约）：优先用它解析章节标题。
    #[serde(default)]
    pub chapter_id: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreditInput<'a> {
    project_id: &'a str,
    character_id: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    amount: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
    /// 兼容无章节项目的旧行为（固定记第 1 章）；有章节时只发 `chapterId`。
    #[serde(skip_serializing_if = "Option::is_none")]
    chapter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chapter_id: Option<&'a str>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CharacterRef {
    id: String,
    #[serde(default)]
    name: String,
}

async fn list(project_id: &str) -> Result<Vec<Credit>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/credits/projects/{project_id}")).await
}

async fn list_characters(project_id: &str) -> Result<Vec<CharacterRef>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/characters/projects/{project_id}")).await
}

#[component]
pub fn CreditsPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let refresh = RwSignal::new(0u32);
    let credits = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = project_id.get_value();
        async move { list(&pid).await }
    });

    let characters = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_characters(&pid).await }
    });

    // 章节列表变化（删除 / 还原 / 重排）后刷新，章节标题按最新数据解析。
    {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "nm:chapters-changed",
            move |_| {
                refresh.update(|n| *n += 1);
            },
        );
        on_cleanup(move || listener.remove());
    }

    let chapters = LocalResource::new(move || {
        let _ = refresh.get();
        let pid = project_id.get_value();
        async move { list_chapters(&pid).await }
    });

    let (kind, set_kind) = signal("gain".to_string());
    let (character_id, set_character_id) = signal(String::new());
    let (chapter_id, set_chapter_id) = signal(String::new());
    let (amount, set_amount) = signal(String::new());
    let (reason, set_reason) = signal(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    // 默认选中当前章节（项目页写入 localStorage 的 current-chapter），找不到时选第一项；
    // 章节列表刷新（删除 / 重排）后校验已选 id 是否仍存在，失效时显式改选，避免静默记到别的章。
    Effect::new(move |_| {
        if let Some(Ok(list)) = chapters.get() {
            let current_id = chapter_id.get_untracked();
            if list.is_empty() {
                if !current_id.is_empty() {
                    set_chapter_id.set(String::new());
                }
                return;
            }
            if !current_id.is_empty() && list.iter().any(|chapter| chapter.id == current_id) {
                return;
            }
            let stored = web_sys::window()
                .and_then(|window| window.local_storage().ok().flatten())
                .and_then(|storage| storage.get_item(CURRENT_CHAPTER_STORAGE_KEY).ok().flatten())
                .unwrap_or_default();
            let chosen = list
                .iter()
                .find(|chapter| chapter.id == stored)
                .unwrap_or(&list[0]);
            set_chapter_id.set(chosen.id.clone());
        }
    });

    // 只有章节列表明确加载成功才允许记一笔；加载中 / 失败时禁用提交并提示。
    let chapters_ready = move || matches!(chapters.get(), Some(Ok(_)));

    let submit = move |_| {
        let value: f64 = amount.get_untracked().trim().parse().unwrap_or(0.0);
        let holder = character_id.get_untracked();
        if holder.is_empty() {
            error.set(Some("请选择积分持有者".into()));
            return;
        }
        if value <= 0.0 || busy.get_untracked() {
            error.set(Some("请输入正数金额".into()));
            return;
        }
        // 章节列表加载中 / 加载失败时不能折叠成「没有章节」，否则会把流水静默记到第 1 章。
        let chapter_list = match chapters.get_untracked() {
            Some(Ok(list)) => list,
            Some(Err(err)) => {
                error.set(Some(format!("章节列表加载失败，暂时无法记录积分：{}", err.message)));
                return;
            }
            None => {
                error.set(Some("章节列表加载中，请稍候再记".into()));
                return;
            }
        };
        let selected_chapter_id = chapter_id.get_untracked().trim().to_string();
        // 有章节：提交 chapterId（后端校验活跃章节并写入当前章序）；
        // 项目没有章节：保留旧行为，固定记第 1 章。
        let selected_chapter = if chapter_list.is_empty() {
            None
        } else if selected_chapter_id.is_empty() {
            chapter_list.first()
        } else {
            chapter_list
                .iter()
                .find(|chapter| chapter.id == selected_chapter_id)
        };
        if !chapter_list.is_empty() && selected_chapter.is_none() {
            error.set(Some("所选章节已不存在，请重新选择".into()));
            return;
        }
        let selected_chapter_id_value = selected_chapter.map(|chapter| chapter.id.clone());
        // 同时带上当前章序：新后端以 chapterId 为准，旧后端只认 chapter 也能落库。
        let selected_chapter_order = selected_chapter.map(|chapter| chapter.order).unwrap_or(1);
        let pid = project_id.get_value();
        let kind_value = kind.get_untracked();
        let reason_value = reason.get_untracked();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let body = CreditInput {
                project_id: &pid,
                character_id: &holder,
                kind: &kind_value,
                amount: value,
                reason: (!reason_value.trim().is_empty()).then_some(reason_value.as_str()),
                chapter: Some(selected_chapter_order),
                chapter_id: selected_chapter_id_value.as_deref(),
            };
            match api_post::<serde_json::Value, _>("/credits", &body).await {
                Ok(_) => {
                    set_amount.set(String::new());
                    set_reason.set(String::new());
                    refresh.update(|n| *n += 1);
                }
                Err(err) => error.set(Some(format!("{}: {}", err.code, err.message))),
            }
            busy.set(false);
        });
    };

    let remove = move |id: String| {
        let pid = project_id.get_value();
        spawn_local(async move {
            set_current_project_id(Some(pid));
            if api_delete::<serde_json::Value>(&format!("/credits/{id}")).await.is_ok() {
                refresh.update(|n| *n += 1);
            }
        });
    };

    view! {
        <div class="space-y-4">
            <div class="nm-display-head">
                <h2 class="nm-display-title">"系统积分"</h2>
                <span class="nm-panel-count">
                    {move || match credits.get() {
                        Some(Ok(list)) => {
                            // 结余 = 获得 − 消耗；赠予不涉及积分（与 shared 的 deriveCreditBalance 同口径）。
                            let balance: f64 = list
                                .iter()
                                .map(|c| match c.kind.as_str() {
                                    "spend" => -c.amount,
                                    "gift" => 0.0,
                                    _ => c.amount,
                                })
                                .sum();
                            format!("{} 条 · 结余 {:.0}", list.len(), balance)
                        }
                        _ => String::new(),
                    }}
                </span>
            </div>

            <div class="flex flex-wrap items-end gap-2 rounded-xl border border-border bg-card p-3">
                <label class="block">
                    <span class="mb-1 block text-xs text-muted-foreground">"持有者"</span>
                    <select
                        class="rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        prop:value=move || character_id.get()
                        on:change=move |ev| set_character_id.set(event_target_value(&ev))
                    >
                        <option value="">"选择角色…"</option>
                        {move || characters.get().and_then(|r| r.ok()).unwrap_or_default().into_iter().map(|c| {
                            view! { <option value=c.id.clone()>{c.name.clone()}</option> }
                        }).collect_view()}
                    </select>
                </label>
                <label class="block">
                    <span class="mb-1 block text-xs text-muted-foreground">"章节"</span>
                    <select
                        class="max-w-52 rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        prop:value=move || chapter_id.get()
                        on:change=move |ev| set_chapter_id.set(event_target_value(&ev))
                    >
                        {move || match chapters.get() {
                            Some(Ok(list)) if !list.is_empty() => list
                                .into_iter()
                                .map(|chapter| {
                                    let id = chapter.id.clone();
                                    let label = chapter_option_label(chapter.order, &chapter.title);
                                    view! {
                                        <option value=id>{label}</option>
                                    }
                                })
                                .collect_view()
                                .into_any(),
                            Some(Ok(_)) => view! {
                                <option value="">"暂无章节"</option>
                            }
                            .into_any(),
                            Some(Err(_)) => view! {
                                <option value="">"章节加载失败"</option>
                            }
                            .into_any(),
                            None => view! {
                                <option value="">"加载章节中…"</option>
                            }
                            .into_any(),
                        }}
                    </select>
                </label>
                <label class="block">
                    <span class="mb-1 block text-xs text-muted-foreground">"类型"</span>
                    <select
                        class="rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        prop:value=move || kind.get()
                        on:change=move |ev| set_kind.set(event_target_value(&ev))
                    >
                        <option value="gain">"获得"</option>
                        <option value="spend">"消耗"</option>
                        <option value="gift">"赠予"</option>
                    </select>
                </label>
                <label class="block">
                    <span class="mb-1 block text-xs text-muted-foreground">"金额"</span>
                    <input
                        class="w-24 rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        type="number"
                        prop:value=move || amount.get()
                        on:input=move |ev| set_amount.set(event_target_value(&ev))
                    />
                </label>
                <label class="block flex-1">
                    <span class="mb-1 block text-xs text-muted-foreground">"备注"</span>
                    <input
                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        prop:value=move || reason.get()
                        on:input=move |ev| set_reason.set(event_target_value(&ev))
                    />
                </label>
                <button
                    class="rounded-md bg-primary px-3 py-1.5 text-sm text-primary-foreground disabled:opacity-50"
                    disabled=move || busy.get() || !chapters_ready()
                    on:click=submit
                >
                    {move || if busy.get() { "记录中…" } else { "记一笔" }}
                </button>
            </div>

            <Show when=move || chapters.get().is_none()>
                <div class="text-xs text-muted-foreground">"正在加载章节列表，加载完成后才能记录积分…"</div>
            </Show>
            <Show when=move || matches!(chapters.get(), Some(Err(_)))>
                <div class="text-xs text-destructive">"章节列表加载失败，暂时无法记录积分，请稍后重试。"</div>
            </Show>
            <Show when=move || matches!(chapters.get(), Some(Ok(ref list)) if list.is_empty())>
                <div class="text-xs text-muted-foreground">"尚未创建章节，暂记为第 1 章"</div>
            </Show>

            <Show when=move || error.get().is_some()>
                <div class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            {move || match credits.get() {
                None => view! { <Spinner/> }.into_any(),
                Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                Some(Ok(list)) if list.is_empty() => view! {
                    <EmptyState title="还没有积分记录".to_string() hint="在上方记第一笔".to_string()/>
                }.into_any(),
                Some(Ok(list)) => {
                    let chapter_index = ChapterTitleIndex::from_chapters(
                        &chapters.get().and_then(|result| result.ok()).unwrap_or_default(),
                    );
                    // 按解析后的当前章序（未命中 / 都没有用 i64::MAX，旧数字用其数字），
                    // 同章按记账时间重放流水，逐笔算出「变动后结余」；
                    // 中途透支（结余为负）直接标红，便于发现漏记 / 多记。
                    let mut ordered = list.clone();
                    ordered.sort_by_key(|c| {
                        let order = chapter_index
                            .resolved_order(c.chapter_id.as_deref(), c.chapter)
                            .unwrap_or(i64::MAX);
                        (order, c.created_at)
                    });
                    let mut running = 0.0_f64;
                    let rows: Vec<(Credit, f64)> = ordered
                        .into_iter()
                        .map(|c| {
                            running += match c.kind.as_str() {
                                "spend" => -c.amount,
                                "gift" => 0.0,
                                _ => c.amount,
                            };
                            (c, running)
                        })
                        .collect();
                    view! {
                        <div class="overflow-hidden rounded-xl border border-border">
                            <table class="w-full text-sm">
                                <thead class="bg-muted/50 text-left text-xs text-muted-foreground">
                                    <tr>
                                        <th class="px-3 py-2">"章节"</th>
                                        <th class="px-3 py-2">"类型"</th>
                                        <th class="px-3 py-2">"金额"</th>
                                        <th class="px-3 py-2">"结余"</th>
                                        <th class="px-3 py-2">"备注"</th>
                                        <th class="px-3 py-2"></th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {rows.into_iter().map(|(c, balance_after)| {
                                        let id = c.id.clone();
                                        let is_spend = c.kind == "spend";
                                        let is_gift = c.kind == "gift";
                                        let label = match c.kind.as_str() {
                                            "gain" => "获得".to_string(),
                                            "spend" => "消耗".to_string(),
                                            "gift" => "赠予".to_string(),
                                            other => other.to_string(),
                                        };
                                        let amount_cls = if is_spend {
                                            "px-3 py-2 text-destructive tabular-nums"
                                        } else if is_gift {
                                            "px-3 py-2 text-amber-600 tabular-nums"
                                        } else {
                                            "px-3 py-2 text-emerald-600 tabular-nums"
                                        };
                                        let amount_text = if is_gift {
                                            "0".to_string()
                                        } else {
                                            format!("{}{:.0}", if is_spend { "-" } else { "+" }, c.amount.abs())
                                        };
                                        let negative = balance_after < 0.0;
                                        let balance_cls = if negative {
                                            "px-3 py-2 font-semibold text-destructive tabular-nums"
                                        } else {
                                            "px-3 py-2 font-medium text-foreground tabular-nums"
                                        };
                                        let balance_text = if negative {
                                            format!("⚠ {:.0}", balance_after)
                                        } else {
                                            format!("{:.0}", balance_after)
                                        };
                                        let chapter_badge =
                                            chapter_index.badge(c.chapter_id.as_deref(), c.chapter);
                                        view! {
                                            <tr class="border-t border-border">
                                                <td class="px-3 py-2 whitespace-nowrap text-muted-foreground">
                                                    {chapter_badge
                                                        .map(|badge| view! {
                                                            <span class="yz-char-rel-badge">{badge}</span>
                                                        }.into_any())
                                                        .unwrap_or_else(|| view! { "—" }.into_any())}
                                                </td>
                                                <td class="px-3 py-2">{label}</td>
                                                <td class=amount_cls>{amount_text}</td>
                                                <td class=balance_cls>{balance_text}</td>
                                                <td class="px-3 py-2 text-muted-foreground">{c.reason.clone().unwrap_or_default()}</td>
                                                <td class="px-3 py-2 text-right">
                                                    <button
                                                        class="rounded px-2 py-1 text-xs text-muted-foreground hover:bg-muted"
                                                        on:click={
                                                            let remove = remove;
                                                            move |_| remove(id.clone())
                                                        }
                                                    >
                                                        "删除"
                                                    </button>
                                                </td>
                                            </tr>
                                        }
                                    }).collect_view()}
                                </tbody>
                            </table>
                        </div>
                    }.into_any()
                },
            }}
        </div>
    }
}

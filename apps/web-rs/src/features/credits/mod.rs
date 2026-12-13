//! 系统积分（对应 React 版 `knowledge/CreditLedger.tsx`）。
//!
//! 后端：`GET /api/credits/projects/:pid`、`POST /api/credits`、
//! `PUT/DELETE /api/credits/:id`。金额在后端是 JSON number，可能为小数。

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, ErrorBanner, Spinner};
use crate::services::{api_delete, api_get, api_post, set_current_project_id, ApiError};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Credit {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub character_id: Option<String>,
    #[serde(default)]
    pub chapter: i64,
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
    chapter: i64,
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

    let (kind, set_kind) = signal("gain".to_string());
    let (character_id, set_character_id) = signal(String::new());
    let (amount, set_amount) = signal(String::new());
    let (reason, set_reason) = signal(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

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
                chapter: 1,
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
            <div class="flex items-center gap-3">
                <h2 class="text-base font-semibold">"系统积分"</h2>
                <span class="text-xs text-muted-foreground">
                    {move || match credits.get() {
                        Some(Ok(list)) => {
                            let balance: f64 = list.iter().map(|c| c.amount).sum();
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
                    disabled=move || busy.get()
                    on:click=submit
                >
                    {move || if busy.get() { "记录中…" } else { "记一笔" }}
                </button>
            </div>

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
                Some(Ok(list)) => view! {
                    <div class="overflow-hidden rounded-xl border border-border">
                        <table class="w-full text-sm">
                            <thead class="bg-muted/50 text-left text-xs text-muted-foreground">
                                <tr>
                                    <th class="px-3 py-2">"类型"</th>
                                    <th class="px-3 py-2">"金额"</th>
                                    <th class="px-3 py-2">"备注"</th>
                                    <th class="px-3 py-2"></th>
                                </tr>
                            </thead>
                            <tbody>
                                {list.into_iter().map(|c| {
                                    let id = c.id.clone();
                                    let income = c.kind != "spend";
                                    let label = match c.kind.as_str() {
                                        "gain" => "获得".to_string(),
                                        "spend" => "消耗".to_string(),
                                        "gift" => "赠予".to_string(),
                                        other => other.to_string(),
                                    };
                                    view! {
                                        <tr class="border-t border-border">
                                            <td class="px-3 py-2">{label}</td>
                                            <td class=if income { "px-3 py-2 text-emerald-600" } else { "px-3 py-2 text-destructive" }>
                                                {format!("{}{:.0}", if income { "+" } else { "-" }, c.amount.abs())}
                                            </td>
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
                }.into_any(),
            }}
        </div>
    }
}

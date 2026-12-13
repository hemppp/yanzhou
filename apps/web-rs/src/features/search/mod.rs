//! 联网搜索（对应 React 版 AI 搜索工具；后端 `POST /api/search`）。
//!
//! 注意：这是**网络搜索**（后端转发搜索 API），不是本地章节全文检索。
//! 限流由后端处理（10 次/窗口，429 + `Retry-After`）。

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

use crate::components::{EmptyState, Spinner};
use crate::services::{api_post, ApiError};

#[derive(Debug, Clone, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchItem {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub content: String,
}

#[component]
pub fn SearchPanel() -> impl IntoView {
    let (query, set_query) = signal(String::new());
    let results = RwSignal::new(None::<Result<Vec<SearchItem>, ApiError>>);
    let loading = RwSignal::new(false);

    let run = move |_| {
        let q = query.get_untracked().trim().to_string();
        if q.is_empty() || loading.get_untracked() {
            return;
        }
        loading.set(true);
        results.set(None);
        spawn_local(async move {
            let body = json!({ "query": q, "maxResults": 5 });
            match api_post::<SearchResponse, _>("/search", &body).await {
                Ok(response) => results.set(Some(Ok(response.results))),
                Err(err) => results.set(Some(Err(err))),
            }
            loading.set(false);
        });
    };

    view! {
        <div class="space-y-4">
            <h2 class="text-base font-semibold">"联网搜索"</h2>
            <p class="text-xs text-muted-foreground">
                "用于查证资料、时代背景；不是本地章节全文检索。"
            </p>
            <div class="flex gap-2">
                <input
                    class="flex-1 rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                    placeholder="输入关键词…"
                    prop:value=move || query.get()
                    on:input=move |ev| set_query.set(event_target_value(&ev))
                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                        if ev.key() == "Enter" {
                            run(());
                        }
                    }
                />
                <button
                    class="rounded-md bg-primary px-3 py-2 text-sm text-primary-foreground disabled:opacity-50"
                    disabled=move || loading.get()
                    on:click=move |_| run(())
                >
                    {move || if loading.get() { "搜索中…" } else { "搜索" }}
                </button>
            </div>

            {move || match results.get() {
                None if loading.get() => view! { <Spinner/> }.into_any(),
                None => view! { <EmptyState title="输入关键词开始搜索".to_string() hint="结果来自联网搜索，注意核实来源".to_string()/> }.into_any(),
                Some(Err(err)) => view! {
                    <div class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                        {format!("{}: {}", err.code, err.message)}
                    </div>
                }.into_any(),
                Some(Ok(list)) if list.is_empty() => view! {
                    <div class="text-sm text-muted-foreground">"没有结果"</div>
                }.into_any(),
                Some(Ok(list)) => view! {
                    <ul class="space-y-2">
                        {list.into_iter().map(|item| view! {
                            <li class="rounded-lg border border-border bg-card px-3 py-2">
                                <a class="text-sm font-medium text-primary hover:underline" href=item.url.clone() target="_blank" rel="noopener noreferrer">
                                    {if item.title.is_empty() { item.url.clone() } else { item.title.clone() }}
                                </a>
                                <p class="mt-1 text-xs text-muted-foreground">{item.content}</p>
                            </li>
                        }).collect_view()}
                    </ul>
                }.into_any(),
            }}
        </div>
    }
}

//! 扫榜面板（对应 React 版 `BookScanDirectory.tsx`）。
//!
//! 数据走 Rust 侧 `/api/ai/bookscan/*`（不依赖 Bun sidecar）：
//!   - `GET /ai/bookscan/sources`   —— 书源 + 榜单清单；
//!   - `GET /ai/bookscan/rankings`  —— 某榜单的条目（30 分钟缓存）。
//!
//! 收藏 = 在参考书里建一条（`POST /references`），`source` 记下书目详情页 URL
//! 用于「已收藏」判定 —— 与 React 版同口径。
//!
//! 拆书不在这里：选中收藏的书后去「AI 对话」里拆（React 版同样如此）。

use leptos::prelude::*;
use serde::Deserialize;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, Icon, Spinner, ToastKind};
use crate::services::{api_get, ApiError};

use crate::features::writing::api::{create_reference, list_references, CreateReferenceBody};

// ============================================================
// 数据形状
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
struct SourcesData {
    #[serde(default)]
    sources: Vec<ScanSource>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ScanSource {
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    boards: Vec<ScanBoard>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ScanBoard {
    #[serde(default)]
    key: String,
    #[serde(default)]
    label: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RankingsData {
    #[serde(default)]
    items: Vec<ScanItem>,
    #[serde(default)]
    fetched_at: i64,
    #[serde(default)]
    stale: bool,
    #[serde(default)]
    warning: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanItem {
    #[serde(default)]
    rank: usize,
    #[serde(default)]
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    novel_id: String,
    #[serde(default)]
    intro: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    meta: Option<String>,
    #[serde(default)]
    url: String,
}

// ============================================================
// 面板
// ============================================================

#[component]
pub fn BookScanPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let refresh = RwSignal::new(0u32);
    let sources = LocalResource::new(move || {
        let _ = refresh.get();
        async move { api_get::<SourcesData>("/ai/bookscan/sources").await }
    });

    let source_id = RwSignal::new(String::new());
    let board_key = RwSignal::new(String::new());
    let rankings = RwSignal::new(None::<Result<RankingsData, ApiError>>);
    let loading = RwSignal::new(false);
    let collecting = RwSignal::new(None::<String>);
    let error = RwSignal::new(None::<String>);
    let expanded = RwSignal::new(None::<String>);

    // 已收藏集合：参考书 source 里含该书详情页 URL。
    let collected = LocalResource::new(move || {
        let pid = project_id.get_value();
        let _ = refresh.get();
        async move { list_references(&pid).await }
    });

    let is_collected = move |item: &ScanItem| -> bool {
        let Some(Ok(books)) = collected.get() else {
            return false;
        };
        books.iter().any(|book| {
            book.source
                .as_deref()
                .map(|source| !item.url.is_empty() && source.contains(&item.url))
                .unwrap_or(false)
        })
    };

    // 首次拿到书源：选第一个来源的第一个榜单。
    Effect::new(move |_| {
        if source_id.get_untracked().is_empty() {
            if let Some(Ok(data)) = sources.get() {
                if let Some(first) = data.sources.first() {
                    source_id.set(first.id.clone());
                    if let Some(board) = first.boards.first() {
                        board_key.set(board.key.clone());
                    }
                }
            }
        }
    });

    let fetch_rankings = move |source: String, board: String, force: bool| {
        if source.is_empty() || board.is_empty() || loading.get_untracked() {
            return;
        }
        loading.set(true);
        error.set(None);
        spawn_local(async move {
            let mut path = format!("/ai/bookscan/rankings?source={source}&board={board}");
            if force {
                path.push_str("&refresh=1");
            }
            let result = api_get::<RankingsData>(&path).await;
            rankings.set(Some(result));
            loading.set(false);
        });
    };

    // 切换来源 / 榜单自动抓取（首次进入也走这里）。
    Effect::new(move |_| {
        let source = source_id.get();
        let board = board_key.get();
        if !source.is_empty() && !board.is_empty() {
            fetch_rankings(source, board, false);
        }
    });

    let collect = move |item: ScanItem| {
        let pid = project_id.get_value();
        if pid.is_empty() {
            error.set(Some("缺少项目 id".into()));
            return;
        }
        if collecting.get_untracked().is_some() {
            return;
        }
        let label = format!("扫榜 {}", item.url);
        collecting.set(Some(item.novel_id.clone()));
        error.set(None);
        spawn_local(async move {
            let body = CreateReferenceBody {
                project_id: pid.clone(),
                title: item.title.clone(),
                author: (!item.author.is_empty()).then(|| item.author.clone()),
                content: if item.intro.is_empty() {
                    item.title.clone()
                } else {
                    item.intro.clone()
                },
                chapters: Vec::new(),
                current_chapter: 0,
                source: Some(label),
            };
            match create_reference(&pid, &body).await {
                Ok(_) => {
                    push_toast(
                        ToastKind::Success,
                        format!("《{}》已收藏进参考书，可在 AI 对话里拆书", item.title),
                    );
                    refresh.update(|count| *count += 1);
                }
                Err(err) => error.set(Some(err.message)),
            }
            collecting.set(None);
        });
    };

    view! {
        <div class="flex h-full min-h-0 flex-col">
            <div
                class="shrink-0 flex items-center gap-2 px-3.5 py-2.5"
                style="border-bottom:0.5px solid hsl(var(--border) / 0.6)"
            >
                <Icon name="book-marked" size=13 class="text-primary"/>
                <span class="text-[12.5px] font-medium" style="color:hsl(var(--foreground))">"扫榜"</span>
                <span class="text-[11px]" style="color:hsl(var(--muted-foreground))">
                    "晋江 · 番茄 · 七猫 · 起点"
                </span>
                <button
                    class="ml-auto rounded-lg border px-2 py-0.5 text-[10.5px] hover:bg-muted/60"
                    title="强制重新抓取"
                    on:click=move |_| fetch_rankings(source_id.get_untracked(), board_key.get_untracked(), true)
                >
                    "刷新"
                </button>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="mx-2 mt-2 rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            <div class="min-h-0 flex-1 overflow-y-auto p-2.5">
                {move || match sources.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => view! {
                        <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                            {format!("扫榜服务不可用：{}", err.message)}
                        </div>
                    }.into_any(),
                    Some(Ok(data)) => {
                        let list = data.sources;
                        if list.is_empty() {
                            return view! {
                                <p class="p-4 text-center text-[11px] text-muted-foreground">"没有可用的书源"</p>
                            }.into_any();
                        }
                        let current = source_id.get();
                        let boards = list
                            .iter()
                            .find(|source| source.id == current)
                            .map(|source| source.boards.clone())
                            .unwrap_or_default();
                        let active_board = board_key.get();
                        view! {
                            <div class="flex flex-col gap-2">
                                <div class="flex flex-wrap items-center gap-1">
                                    {list.into_iter().map(|source| {
                                        let id = source.id.clone();
                                        let active = current == source.id;
                                        let first_board = source.boards.first().map(|board| board.key.clone()).unwrap_or_default();
                                        view! {
                                            <button
                                                class="px-2.5 py-1 rounded-full text-[10.5px] font-medium transition-colors"
                                                style=if active {
                                                    "background:hsl(var(--primary));color:hsl(var(--primary-foreground))"
                                                } else {
                                                    "background:hsl(var(--muted) / 0.6);color:hsl(var(--muted-foreground))"
                                                }
                                                on:click=move |_| {
                                                    source_id.set(id.clone());
                                                    board_key.set(first_board.clone());
                                                }
                                            >
                                                {source.label}
                                            </button>
                                        }
                                    }).collect_view()}
                                </div>
                                <div class="flex flex-wrap items-center gap-1">
                                    {boards.into_iter().map(|board| {
                                        let key = board.key.clone();
                                        let active = active_board == board.key;
                                        view! {
                                            <button
                                                class="px-2 py-0.5 rounded-full text-[10px] transition-colors"
                                                aria-pressed=active.to_string()
                                                style=if active {
                                                    "background:hsl(var(--primary) / 0.14);color:hsl(var(--foreground));border:1px solid hsl(var(--primary) / 0.4)"
                                                } else {
                                                    "background:transparent;color:hsl(var(--muted-foreground));border:1px solid hsl(var(--border) / 0.7)"
                                                }
                                                on:click=move |_| board_key.set(key.clone())
                                            >
                                                {board.label}
                                            </button>
                                        }
                                    }).collect_view()}
                                </div>

                                <Show when=move || loading.get()>
                                    <div class="py-2"><Spinner/></div>
                                </Show>

                                {move || rankings.get().map(|result| match result {
                                    Err(err) => view! {
                                        <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                                            {format!("榜单抓取失败：{}", err.message)}
                                        </div>
                                    }.into_any(),
                                    Ok(data) => {
                                        let stale = data.stale;
                                        let warning = data.warning.clone();
                                        let items = data.items;
                                        if items.is_empty() {
                                            return view! {
                                                <p class="py-6 text-center text-[11px] text-muted-foreground">
                                                    "这个榜单没有抓到条目（站点结构可能已变化）"
                                                </p>
                                            }.into_any();
                                        }
                                        view! {
                                            <div class="flex flex-col gap-1.5">
                                                {stale.then(|| view! {
                                                    <div class="rounded-md border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-[10px] text-amber-700 dark:text-amber-300">
                                                        {warning.clone().unwrap_or_else(|| "缓存数据（站点抓取失败）".into())}
                                                    </div>
                                                })}
                                                {items.into_iter().map(|item| {
                                                    let collected = is_collected(&item);
                                                    let expanded_now = expanded.get().as_deref() == Some(item.novel_id.as_str());
                                                    let intro = item.intro.clone();
                                                    let has_intro = !intro.is_empty();
                                                    let novel_id = item.novel_id.clone();
                                                    let item_for_collect = item.clone();
                                                    let collecting_id = collecting.get();
                                                    let busy = collecting_id.as_deref() == Some(novel_id.as_str());
                                                    view! {
                                                        <div class="rounded-xl border px-2 py-1.5">
                                                            <div class="flex items-center gap-2">
                                                                <span class="text-[10px] tabular-nums" style="color:hsl(var(--muted-foreground))">
                                                                    {item.rank.to_string()}
                                                                </span>
                                                                <span class="min-w-0 flex-1 truncate text-[12px] font-medium">{item.title.clone()}</span>
                                                                <span class="shrink-0 text-[10px]" style="color:hsl(var(--muted-foreground))">
                                                                    {item.author.clone()}
                                                                </span>
                                                                <button
                                                                    class="shrink-0 rounded-lg px-2 py-0.5 text-[10px] disabled:opacity-50"
                                                                    style=if collected {
                                                                        "border:1px solid hsl(var(--border));color:hsl(var(--muted-foreground))"
                                                                    } else {
                                                                        "background:hsl(var(--primary));color:hsl(var(--primary-foreground))"
                                                                    }
                                                                    disabled=move || collected || busy
                                                                    on:click=move |_| collect(item_for_collect.clone())
                                                                >
                                                                    {if collected { "已收藏" } else if busy { "收藏中…" } else { "收藏" }}
                                                                </button>
                                                            </div>
                                                            <div class="mt-0.5 flex items-center gap-2 text-[10px]" style="color:hsl(var(--muted-foreground))">
                                                                <span>{item.category.clone()}</span>
                                                                {item.meta.clone().map(|meta| view! { <span>{meta}</span> })}
                                                                {has_intro.then(|| {
                                                                    let novel_id_toggle = item.novel_id.clone();
                                                                    view! {
                                                                        <button
                                                                            class="ml-auto hover:underline"
                                                                            on:click=move |_| {
                                                                                let id = novel_id_toggle.clone();
                                                                                expanded.update(|current| {
                                                                                    if current.as_deref() == Some(id.as_str()) {
                                                                                        *current = None;
                                                                                    } else {
                                                                                        *current = Some(id);
                                                                                    }
                                                                                });
                                                                            }
                                                                        >
                                                                            {if expanded_now { "收起文案" } else { "看文案" }}
                                                                        </button>
                                                                    }
                                                                })}
                                                            </div>
                                                            <Show when=move || expanded.get().as_deref() == Some(novel_id.as_str())>
                                                                <div class="mt-1 whitespace-pre-wrap text-[10.5px] leading-relaxed" style="color:hsl(var(--foreground) / 0.75)">
                                                                    {intro.clone()}
                                                                </div>
                                                            </Show>
                                                        </div>
                                                    }
                                                }).collect_view()}
                                            </div>
                                        }.into_any()
                                    }
                                })}
                            </div>
                        }.into_any()
                    }
                }}
            </div>
        </div>
    }
}

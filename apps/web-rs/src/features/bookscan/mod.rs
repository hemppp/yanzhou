//! 扫榜面板（对应 React 版 `BookScanDirectory.tsx`）。
//!
//! 数据走 Rust 侧 `/api/ai/bookscan/*`（不依赖 Bun sidecar）：
//!   - `GET /ai/bookscan/sources`   —— 书源 + 榜单清单；
//!   - `GET /ai/bookscan/rankings`  —— 某榜单的条目（30 分钟缓存）。
//!
//! 收藏：非番茄条目 = 在参考书里建一条（`POST /references`），`source` 记下书目
//! 详情页 URL 用于「已收藏」判定；番茄条目 = 加入「番茄藏书」书架并打开面板自动
//! 解析（下载由用户在番茄藏书里确认范围后点「开始下载」，不再自动整本下载）。
//!
//! 番茄条目还支持内联章节预览：拉取目录（`/api/fanqie/chapters`），
//! 点击章节按需拉取正文（`/api/fanqie/chapter`，仅内存缓存）。
//!
//! 拆书不在这里：选中收藏的书后去「AI 对话」里拆（React 版同样如此）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use leptos::prelude::*;
use serde::Deserialize;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, Icon, Spinner, ToastKind};
use crate::features::plugin_panels::plugin_request;
use crate::features::writing::api::{create_reference, list_references, CreateReferenceBody};
use crate::services::{api_get, ApiError};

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

// ---- 番茄章节预览（GET /api/fanqie/chapters?bookId=...） ----

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterPreview {
    #[serde(default)]
    book_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    chapter_count: i64,
    #[serde(default)]
    chapters: Vec<PreviewChapter>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
struct PreviewChapter {
    #[serde(default)]
    index: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    locked: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum PreviewState {
    Loading,
    Ready(ChapterPreview),
    Error(String),
}

// ---- 番茄章节正文（GET /api/fanqie/chapter?bookId=...&index=...） ----

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterContent {
    #[serde(default)]
    book_id: String,
    #[serde(default)]
    index: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    locked: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum ReaderState {
    Loading {
        index: i64,
        title: String,
    },
    Ready(ChapterContent),
    Error {
        index: i64,
        title: String,
        message: String,
    },
}

fn query_seg(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('&', "%26")
        .replace('=', "%3D")
        .replace('?', "%3F")
        .replace('#', "%23")
        .replace(' ', "%20")
}

/// 后端错误消息本身已是给用户看的付费/空正文原因时直接展示，不再加通用前缀。
fn is_paywall_or_empty_reason(message: &str) -> bool {
    let text = message.trim();
    [
        "付费", "会员", "VIP", "vip", "空正文", "正文为空", "无正文", "locked", "LOCKED",
    ]
    .iter()
    .any(|key| text.contains(key))
}

fn friendly_plugin_error(err: ApiError) -> String {
    let message = err.message.trim();
    match err.code.as_str() {
        "BUSY" => "已有番茄藏书下载任务在进行，请稍后再试".into(),
        "CAPTCHA_REQUIRED" => "触发平台风控验证，请稍后重试".into(),
        "RATE_LIMITED" => "请求过于频繁，请稍后重试".into(),
        "UPSTREAM_TIMEOUT" => "番茄接口超时，请稍后重试".into(),
        "UPSTREAM_ERROR" => {
            if message.is_empty() {
                "番茄接口异常，请稍后重试".into()
            } else if is_paywall_or_empty_reason(message) {
                message.to_string()
            } else {
                format!("番茄接口异常：{message}")
            }
        }
        "INVALID_INPUT" => {
            if message.is_empty() {
                "书号不合法".into()
            } else {
                message.to_string()
            }
        }
        "INVALID_RANGE" => {
            if message.is_empty() {
                "章节范围不合法".into()
            } else {
                message.to_string()
            }
        }
        "BOOK_NOT_FOUND" => {
            if message.is_empty() {
                "未找到这本书（可能已下架）".into()
            } else {
                message.to_string()
            }
        }
        _ if err.status == 429 => "请求过于频繁，请稍后重试".into(),
        _ if err.status == 503 => "番茄藏书服务暂不可用，请稍后重试".into(),
        _ if err.status == 404 && err.code == "NOT_FOUND" => {
            "番茄藏书服务暂不可用，请稍后重试".into()
        }
        _ if message.is_empty() => format!("请求失败（{}）", err.code),
        _ => message.to_string(),
    }
}

/// 扫榜 → 番茄藏书：打开面板并自动解析该书（事件 + pending 兜底见 tomatodl::request_open）。
fn open_in_tomatodl(item: &ScanItem) {
    let book_id = item.novel_id.trim();
    if book_id.is_empty() {
        return;
    }
    crate::features::tomatodl::request_open(book_id.to_string(), item.title.clone());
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
    let shelf_tick = RwSignal::new(0u32);
    let error = RwSignal::new(None::<String>);
    let expanded = RwSignal::new(None::<String>);
    // 番茄章节预览：同一时间只展开一个条目；preview_gen 用于作废过期请求。
    let preview_open = RwSignal::new(None::<String>);
    let preview = RwSignal::new(None::<PreviewState>);
    let preview_all = RwSignal::new(false);
    let preview_gen = StoredValue::new(Arc::new(AtomicU64::new(0)));
    let rankings_gen = StoredValue::new(Arc::new(AtomicU64::new(0)));
    // 章节正文阅读器：reader_index 为 None 时显示目录；reader_gen 作废过期正文请求。
    // 正文只做内存缓存（不持久化），切换书目/收起预览时清空。
    let reader_index = RwSignal::new(None::<i64>);
    let reader = RwSignal::new(None::<ReaderState>);
    let reader_gen = StoredValue::new(Arc::new(AtomicU64::new(0)));
    let chapter_cache = StoredValue::new(Arc::new(Mutex::new(HashMap::<i64, ChapterContent>::new())));

    // 面板卸载守卫：异步流程 await 之后不再写已销毁的信号。
    // 用 StoredValue 包一层保持 Copy，collect 闭包才能被多个点击回调复用。
    let alive = StoredValue::new(Arc::new(AtomicBool::new(true)));
    on_cleanup(move || alive.with_value(|flag| flag.store(false, Ordering::Relaxed)));

    // 收起阅读器并作废在途正文请求（切书 / 收起预览 / 刷新榜单时调用）。
    let invalidate_reader = move || {
        reader_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst));
        reader_index.set(None);
        reader.set(None);
        chapter_cache.with_value(|cache| {
            if let Ok(mut map) = cache.lock() {
                map.clear();
            }
        });
    };

    // 已收藏集合：番茄条目还额外看「番茄藏书」书架；非番茄条目看参考书 source。
    let collected = LocalResource::new(move || {
        let pid = project_id.get_value();
        let _ = refresh.get();
        async move { list_references(&pid).await }
    });

    let is_collected = move |item: &ScanItem| -> bool {
        if item.url.contains("fanqienovel.com") && !item.novel_id.trim().is_empty() {
            let _ = shelf_tick.get();
            let pid = project_id.get_value();
            let in_shelf = crate::features::tomatodl::shelf_books(&pid)
                .iter()
                .any(|book| book.book_id == item.novel_id.trim());
            if in_shelf {
                return true;
            }
        }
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

    // 首次拿到书源：默认选番茄小说（收藏时可直接用番茄藏书下载），否则取第一个来源。
    Effect::new(move |_| {
        if source_id.get_untracked().is_empty() {
            if let Some(Ok(data)) = sources.get() {
                let preferred = data
                    .sources
                    .iter()
                    .find(|source| source.id == "fanqie")
                    .or_else(|| data.sources.first());
                if let Some(first) = preferred {
                    source_id.set(first.id.clone());
                    if let Some(board) = first.boards.first() {
                        board_key.set(board.key.clone());
                    }
                }
            }
        }
    });

    let fetch_rankings = move |source: String, board: String, force: bool| {
        if source.is_empty() || board.is_empty() {
            return;
        }
        // 榜单请求代次：快速切源/刷新时旧响应自动作废；不靠 loading 阻塞新请求。
        let my_gen = rankings_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst) + 1);
        loading.set(true);
        error.set(None);
        // 榜单切换/刷新：收起旧预览并作废在途章节请求。
        preview_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst));
        preview_open.set(None);
        preview.set(None);
        preview_all.set(false);
        invalidate_reader();
        let alive = alive.with_value(Arc::clone);
        let gen = rankings_gen.with_value(Arc::clone);
        spawn_local(async move {
            let mut path = format!("/ai/bookscan/rankings?source={source}&board={board}");
            if force {
                path.push_str("&refresh=1");
            }
            let result = api_get::<RankingsData>(&path).await;
            if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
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
        // 番茄书源：收藏 = 加入「我的藏书」书架 + 打开番茄藏书面板并自动解析。
        // 不再自动整本下载；由用户在番茄藏书里确认下载范围后点「开始下载」。
        if item.url.contains("fanqienovel.com") && !item.novel_id.trim().is_empty() {
            crate::features::tomatodl::remember_shelf_book(
                &pid,
                &item.novel_id,
                &item.title,
                &item.author,
                0,
            );
            shelf_tick.update(|value| *value = value.wrapping_add(1));
            error.set(None);
            open_in_tomatodl(&item);
            push_toast(
                ToastKind::Success,
                format!(
                    "《{}》已加入番茄藏书书架，请在番茄藏书里点「开始下载」",
                    item.title
                ),
            );
            return;
        }
        if collecting.get_untracked().is_some() {
            return;
        }
        collecting.set(Some(item.novel_id.clone()));
        error.set(None);
        let alive = alive.with_value(Arc::clone);

        let label = format!("扫榜 {}", item.url);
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
            let result = create_reference(&pid, &body).await;
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            match result {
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

    // 拉取番茄章节目录：展开与失败重试共用；preview_gen 作废过期响应。
    let load_preview = move |book_id: String| {
        let book_id = book_id.trim().to_string();
        if book_id.is_empty() {
            return;
        }
        let my_gen = preview_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst) + 1);
        preview_all.set(false);
        preview.set(Some(PreviewState::Loading));
        invalidate_reader();
        let alive = alive.with_value(Arc::clone);
        let gen = preview_gen.with_value(Arc::clone);
        spawn_local(async move {
            let path = format!(
                "{}/chapters?bookId={}",
                crate::features::tomatodl::FANQIE_API,
                query_seg(&book_id)
            );
            let result: Result<ChapterPreview, ApiError> =
                plugin_request("GET", &path, "", None).await;
            if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            match result {
                Ok(data) => preview.set(Some(PreviewState::Ready(data))),
                Err(err) => preview.set(Some(PreviewState::Error(friendly_plugin_error(err)))),
            }
        });
    };

    // 番茄章节预览：展开/收起（展开时复用 load_preview 拉取目录）。
    let toggle_preview = move |item: ScanItem| {
        let book_id = item.novel_id.trim().to_string();
        if book_id.is_empty() {
            return;
        }
        if preview_open.get_untracked().as_deref() == Some(book_id.as_str()) {
            preview_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst));
            preview_open.set(None);
            preview.set(None);
            preview_all.set(false);
            invalidate_reader();
            return;
        }
        preview_open.set(Some(book_id.clone()));
        load_preview(book_id);
    };

    // 番茄章节正文：按需拉取 + 内存缓存；切章 / 收起 / 切换条目时用 reader_gen 作废过期响应。
    // 目录 locked 标记不作为短路条件：部分 locked 章节仍能取到正文，统一请求后按返回结果渲染。
    let open_reader = move |book_id: String, index: i64, title: String| {
        let book_id = book_id.trim().to_string();
        if book_id.is_empty() || index < 0 {
            return;
        }
        let my_gen = reader_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst) + 1);
        reader_index.set(Some(index));
        let cached = chapter_cache.with_value(|cache| {
            cache.lock().ok().and_then(|map| map.get(&index).cloned())
        });
        if let Some(data) = cached {
            reader.set(Some(ReaderState::Ready(data)));
            return;
        }
        reader.set(Some(ReaderState::Loading {
            index,
            title: title.clone(),
        }));
        let alive = alive.with_value(Arc::clone);
        let gen = reader_gen.with_value(Arc::clone);
        spawn_local(async move {
            let path = format!(
                "{}/chapter?bookId={}&index={}",
                crate::features::tomatodl::FANQIE_API,
                query_seg(&book_id),
                index
            );
            let result: Result<ChapterContent, ApiError> =
                plugin_request("GET", &path, "", None).await;
            if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            match result {
                Ok(data) => {
                    // 有正文就缓存（含 locked=true 但能取到正文的章节）；空正文不缓存。
                    if !data.content.trim().is_empty() {
                        chapter_cache.with_value(|cache| {
                            if let Ok(mut map) = cache.lock() {
                                map.insert(index, data.clone());
                            }
                        });
                    }
                    reader.set(Some(ReaderState::Ready(data)));
                }
                Err(err) => {
                    let locked_err = matches!(
                        err.code.as_str(),
                        "CHAPTER_LOCKED" | "LOCKED" | "PAID_CHAPTER" | "VIP_CHAPTER"
                    );
                    let message = if locked_err {
                        "该章为付费/会员章节，暂无法预览".to_string()
                    } else {
                        friendly_plugin_error(err)
                    };
                    reader.set(Some(ReaderState::Error { index, title, message }));
                }
            }
        });
    };

    view! {
        <div class="flex h-full min-h-0 flex-col">
            <div class="nm-panel-head">
                <Icon name="book-marked" size=14 class="text-muted-foreground"/>
                <span class="nm-panel-title">"扫榜"</span>
                <span class="nm-panel-hint">"晋江 · 番茄 · 七猫 · 起点"</span>
                <div class="nm-panel-actions">
                    <button
                        class="flex items-center gap-1 rounded-lg border px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
                        title="番茄藏书：粘贴番茄分享文案 / 链接 / 书号，拉取后自动存入参考书"
                        aria-label="打开番茄藏书"
                        on:click=move |_| crate::features::shell::open_panel("tomatodl")
                    >
                        <Icon name="download" size=12/>
                        "番茄藏书"
                    </button>
                    <button
                        class="rounded-lg border px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
                        title="强制重新抓取"
                        on:click=move |_| fetch_rankings(source_id.get_untracked(), board_key.get_untracked(), true)
                    >
                        "刷新"
                    </button>
                </div>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="mx-2 mt-2 rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-xs text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            <div class="min-h-0 flex-1 overflow-y-auto p-2.5">
                {move || match sources.get() {
                    None => view! { <Spinner/> }.into_any(),
                    Some(Err(err)) => view! {
                        <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-xs text-destructive">
                            {format!("扫榜服务不可用：{}", err.message)}
                        </div>
                    }.into_any(),
                    Some(Ok(data)) => {
                        let list = data.sources;
                        if list.is_empty() {
                            return view! {
                                <p class="p-4 text-center text-xs text-muted-foreground">"没有可用的书源"</p>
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
                                                class="px-2.5 py-1 rounded-full text-xs font-medium transition-colors"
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
                                                class="px-2 py-0.5 rounded-full text-xs transition-colors"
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
                                        <div class="rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-xs text-destructive">
                                            {format!("榜单抓取失败：{}", err.message)}
                                        </div>
                                    }.into_any(),
                                    Ok(data) => {
                                        let stale = data.stale;
                                        let warning = data.warning.clone();
                                        let items = data.items;
                                        if items.is_empty() {
                                            return view! {
                                                <p class="py-6 text-center text-xs text-muted-foreground">
                                                    "这个榜单没有抓到条目（站点结构可能已变化）"
                                                </p>
                                            }.into_any();
                                        }
                                        view! {
                                            <div class="flex flex-col gap-1.5">
                                                {stale.then(|| view! {
                                                    <div class="rounded-md border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-xs text-amber-700 dark:text-amber-300">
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
                                                    let is_fanqie_item = item.url.contains("fanqienovel.com");
                                                    let can_preview = is_fanqie_item && !item.novel_id.trim().is_empty();
                                                    let preview_expanded = can_preview
                                                        && preview_open.get().as_deref() == Some(novel_id.as_str());
                                                    let title_text = item.title.clone();
                                                    let preview_book_id = novel_id.clone();
                                                    let item_for_open_title = item.clone();
                                                    let item_for_preview_toggle = item.clone();
                                                    let item_for_preview_put = item.clone();
                                                    let preview_dom_id = format!("scan-preview-{}", novel_id);
                                                    let collect_label = if is_fanqie_item {
                                                        format!("收藏：加入番茄藏书并打开：{}", title_text)
                                                    } else {
                                                        format!("收藏到参考书：{}", title_text)
                                                    };
                                                    view! {
                                                        <div class="rounded-xl border px-2 py-1.5">
                                                            <div class="flex items-center gap-2">
                                                                <span class="text-xs tabular-nums" style="color:hsl(var(--muted-foreground))">
                                                                    {item.rank.to_string()}
                                                                </span>
                                                                {can_preview.then(|| {
                                                                    let item_open = item_for_open_title.clone();
                                                                    let label = format!("加入番茄藏书：{}", title_text);
                                                                    view! {
                                                                        <button
                                                                            type="button"
                                                                            class="yz-scan-title-btn"
                                                                            title="加入番茄藏书"
                                                                            aria-label=label
                                                                            on:click=move |_| open_in_tomatodl(&item_open)
                                                                        >
                                                                            {item.title.clone()}
                                                                        </button>
                                                                    }
                                                                })}
                                                                {(!can_preview).then(|| {
                                                                    view! {
                                                                        <span class="min-w-0 flex-1 truncate text-xs font-medium">
                                                                            {item.title.clone()}
                                                                        </span>
                                                                    }
                                                                })}
                                                                <span class="shrink-0 text-xs" style="color:hsl(var(--muted-foreground))">
                                                                    {item.author.clone()}
                                                                </span>
                                                                <button
                                                                    type="button"
                                                                    class="shrink-0 rounded-lg px-2 py-0.5 text-xs disabled:opacity-50"
                                                                    title=if is_fanqie_item { "收藏：加入番茄藏书并打开" } else { "收藏到参考书" }
                                                                    aria-label=collect_label
                                                                    style=if collected {
                                                                        "border:1px solid hsl(var(--border));color:hsl(var(--muted-foreground))"
                                                                    } else {
                                                                        "background:hsl(var(--primary));color:hsl(var(--primary-foreground))"
                                                                    }
                                                                    disabled=move || (!is_fanqie_item && collected) || busy
                                                                    on:click=move |_| collect(item_for_collect.clone())
                                                                >
                                                                    {if collected { "已收藏" } else if busy { "收藏中…" } else { "收藏" }}
                                                                </button>
                                                            </div>
                                                            <div class="mt-0.5 flex items-center gap-2 text-xs" style="color:hsl(var(--muted-foreground))">
                                                                <span>{item.category.clone()}</span>
                                                                {item.meta.clone().map(|meta| view! { <span>{meta}</span> })}
                                                                <span class="ml-auto flex items-center gap-2">
                                                                    {can_preview.then(|| {
                                                                        let item_toggle = item_for_preview_toggle.clone();
                                                                        let dom_id = preview_dom_id.clone();
                                                                        let label = format!("章节预览：{}", title_text);
                                                                        view! {
                                                                            <button
                                                                                type="button"
                                                                                class="yz-scan-inline-btn"
                                                                                aria-label=label
                                                                                aria-expanded=preview_expanded.to_string()
                                                                                aria-controls=dom_id
                                                                                on:click=move |_| toggle_preview(item_toggle.clone())
                                                                            >
                                                                                {if preview_expanded { "收起预览" } else { "章节预览" }}
                                                                            </button>
                                                                        }
                                                                    })}
                                                                    {has_intro.then(|| {
                                                                        let novel_id_toggle = item.novel_id.clone();
                                                                        let label = format!("查看文案：{}", title_text);
                                                                        view! {
                                                                            <button
                                                                                type="button"
                                                                                class="yz-scan-inline-btn"
                                                                                aria-label=label
                                                                                aria-expanded=expanded_now.to_string()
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
                                                                </span>
                                                            </div>
                                                            <Show when=move || expanded.get().as_deref() == Some(novel_id.as_str())>
                                                                <div class="mt-1 whitespace-pre-wrap text-xs leading-relaxed" style="color:hsl(var(--foreground) / 0.75)">
                                                                    {intro.clone()}
                                                                </div>
                                                            </Show>
                                                            {preview_expanded.then(|| {
                                                                let dom_id = preview_dom_id.clone();
                                                                let put_item = item_for_preview_put.clone();
                                                                let title_fallback = title_text.clone();
                                                                let title_for_put = title_text.clone();
                                                                let book_id_fallback = preview_book_id.clone();
                                                                view! {
                                                                    <div id=dom_id class="yz-scan-preview">
                                                                        {move || match preview.get() {
                                                                            None => view! { <></> }.into_any(),
                                                                            Some(PreviewState::Loading) => view! {
                                                                                <div class="yz-scan-preview-loading" role="status">
                                                                                    <span class="yz-scan-spinner" aria-hidden="true"></span>
                                                                                    <span>"正在加载章节…"</span>
                                                                                </div>
                                                                            }.into_any(),
                                                                            Some(PreviewState::Error(message)) => {
                                                                                let retry_book = book_id_fallback.clone();
                                                                                view! {
                                                                                    <div class="yz-scan-preview-error" role="alert">
                                                                                        <span class="yz-scan-preview-error-text">
                                                                                            {format!("章节预览失败：{message}")}
                                                                                        </span>
                                                                                        <button
                                                                                            type="button"
                                                                                            class="yz-scan-inline-btn yz-scan-preview-retry"
                                                                                            aria-label="重试加载章节预览"
                                                                                            on:click=move |_| load_preview(retry_book.clone())
                                                                                        >
                                                                                            "重试"
                                                                                        </button>
                                                                                    </div>
                                                                                }.into_any()
                                                                            }
                                                                            Some(PreviewState::Ready(data)) => {
                                                                                let total_count = if data.chapter_count > 0 {
                                                                                    data.chapter_count
                                                                                } else {
                                                                                    data.chapters.len() as i64
                                                                                };
                                                                                let data_title = if data.title.trim().is_empty() {
                                                                                    title_fallback.clone()
                                                                                } else {
                                                                                    data.title.trim().to_string()
                                                                                };
                                                                                let chapters = data.chapters;
                                                                                let reader_book_id = if data.book_id.trim().is_empty() {
                                                                                    book_id_fallback.clone()
                                                                                } else {
                                                                                    data.book_id.trim().to_string()
                                                                                };
                                                                                let put_item = put_item.clone();
                                                                                let put_label = format!("加入番茄藏书：{}", title_for_put.clone());
                                                                                view! {
                                                                                    <div class="yz-scan-preview-head">
                                                                                        <span class="yz-scan-preview-name" title=data_title.clone()>{data_title.clone()}</span>
                                                                                        <span class="yz-scan-preview-count">{format!("共 {total_count} 章")}</span>
                                                                                    </div>
                                                                                    {move || {
                                                                                        if let Some(current_index) = reader_index.get() {
                                                                                            let state = reader.get();
                                                                                            // 目录标了付费但正文非空：照常阅读，仅在标题旁加徽标提示。
                                                                                            let locked_badge = matches!(
                                                                                                &state,
                                                                                                Some(ReaderState::Ready(data))
                                                                                                    if data.locked && !data.content.trim().is_empty()
                                                                                            );
                                                                                            let pos = chapters.iter().position(|chapter| chapter.index == current_index);
                                                                                            let prev = pos.and_then(|p| p.checked_sub(1)).and_then(|p| chapters.get(p)).cloned();
                                                                                            let next = pos.and_then(|p| chapters.get(p + 1)).cloned();
                                                                                            let list_title = chapters
                                                                                                .iter()
                                                                                                .find(|chapter| chapter.index == current_index)
                                                                                                .map(|chapter| chapter.title.trim().to_string())
                                                                                                .unwrap_or_default();
                                                                                            let reader_title = if list_title.is_empty() {
                                                                                                format!("第 {current_index} 章")
                                                                                            } else {
                                                                                                format!("第 {current_index} 章 · {list_title}")
                                                                                            };
                                                                                            let book_for_nav = reader_book_id.clone();
                                                                                            let back_click = move |_| {
                                                                                                reader_gen.with_value(|gen| gen.fetch_add(1, Ordering::SeqCst));
                                                                                                reader_index.set(None);
                                                                                                reader.set(None);
                                                                                            };
                                                                                            view! {
                                                                                                <div class="yz-scan-reader">
                                                                                                    <div class="yz-scan-reader-head">
                                                                                                        <button
                                                                                                            type="button"
                                                                                                            class="yz-scan-inline-btn"
                                                                                                            aria-label="返回目录"
                                                                                                            on:click=back_click
                                                                                                        >
                                                                                                            "← 返回目录"
                                                                                                        </button>
                                                                                                        <span class="yz-scan-reader-title" title=reader_title.clone()>{reader_title.clone()}</span>
                                                                                                        {locked_badge.then(|| {
                                                                                                            view! {
                                                                                                                <span
                                                                                                                    class="yz-scan-reader-lock-badge"
                                                                                                                    title="该章在目录中标为付费，当前仍可预览正文"
                                                                                                                >
                                                                                                                    "付费章节"
                                                                                                                </span>
                                                                                                            }
                                                                                                        })}
                                                                                                    </div>
                                                                                                    <div class="yz-scan-reader-body">
                                                                                                        {match state {
                                                                                                            None => view! {
                                                                                                                <div class="yz-scan-reader-hint">"请选择章节"</div>
                                                                                                            }.into_any(),
                                                                                                            Some(ReaderState::Loading { index, .. }) => view! {
                                                                                                                <div class="yz-scan-preview-loading" role="status">
                                                                                                                    <span class="yz-scan-spinner" aria-hidden="true"></span>
                                                                                                                    <span>{format!("正在加载第 {index} 章正文…")}</span>
                                                                                                                </div>
                                                                                                            }.into_any(),
                                                                                                            Some(ReaderState::Error { index, message, .. }) => view! {
                                                                                                                <div class="yz-scan-preview-error" role="alert">
                                                                                                                    {if is_paywall_or_empty_reason(&message) {
                                                                                                                        message.clone()
                                                                                                                    } else {
                                                                                                                        format!("第 {index} 章正文加载失败：{message}")
                                                                                                                    }}
                                                                                                                </div>
                                                                                                            }.into_any(),
                                                                                                            Some(ReaderState::Ready(data)) => {
                                                                                                                if data.locked && data.content.trim().is_empty() {
                                                                                                                    view! {
                                                                                                                        <div class="yz-scan-reader-locked" role="note">
                                                                                                                            "该章为付费/会员章节，暂无法预览"
                                                                                                                        </div>
                                                                                                                    }.into_any()
                                                                                                                } else if data.content.trim().is_empty() {
                                                                                                                    view! {
                                                                                                                        <div class="yz-scan-reader-hint">"本章暂无正文内容"</div>
                                                                                                                    }.into_any()
                                                                                                                } else {
                                                                                                                    view! {
                                                                                                                        <div class="yz-scan-reader-content max-h-72 overflow-y-auto whitespace-pre-wrap">{data.content.clone()}</div>
                                                                                                                    }.into_any()
                                                                                                                }
                                                                                                            }
                                                                                                        }}
                                                                                                    </div>
                                                                                                    <div class="yz-scan-reader-nav">
                                                                                                        {match prev {
                                                                                                            Some(chapter) => {
                                                                                                                let book_prev = book_for_nav.clone();
                                                                                                                let prev_index = chapter.index;
                                                                                                                let prev_title = chapter.title.clone();
                                                                                                                view! {
                                                                                                                    <button
                                                                                                                        type="button"
                                                                                                                        class="yz-scan-inline-btn yz-scan-reader-nav-btn"
                                                                                                                        aria-label=format!("上一章：{prev_title}")
                                                                                                                        title=prev_title.clone()
                                                                                                                        on:click=move |_| open_reader(book_prev.clone(), prev_index, prev_title.clone())
                                                                                                                    >
                                                                                                                        "上一章"
                                                                                                                    </button>
                                                                                                                }.into_any()
                                                                                                            }
                                                                                                            None => view! {
                                                                                                                <button
                                                                                                                    type="button"
                                                                                                                    class="yz-scan-inline-btn yz-scan-reader-nav-btn"
                                                                                                                    disabled=true
                                                                                                                >
                                                                                                                    "上一章"
                                                                                                                </button>
                                                                                                            }.into_any(),
                                                                                                        }}
                                                                                                        {match next {
                                                                                                            Some(chapter) => {
                                                                                                                let book_next = book_for_nav.clone();
                                                                                                                let next_index = chapter.index;
                                                                                                                let next_title = chapter.title.clone();
                                                                                                                view! {
                                                                                                                    <button
                                                                                                                        type="button"
                                                                                                                        class="yz-scan-inline-btn yz-scan-reader-nav-btn"
                                                                                                                        aria-label=format!("下一章：{next_title}")
                                                                                                                        title=next_title.clone()
                                                                                                                        on:click=move |_| open_reader(book_next.clone(), next_index, next_title.clone())
                                                                                                                    >
                                                                                                                        "下一章"
                                                                                                                    </button>
                                                                                                                }.into_any()
                                                                                                            }
                                                                                                            None => view! {
                                                                                                                <button
                                                                                                                    type="button"
                                                                                                                    class="yz-scan-inline-btn yz-scan-reader-nav-btn"
                                                                                                                    disabled=true
                                                                                                                >
                                                                                                                    "下一章"
                                                                                                                </button>
                                                                                                            }.into_any(),
                                                                                                        }}
                                                                                                    </div>
                                                                                                </div>
                                                                                            }.into_any()
                                                                                        } else {
                                                                                            let show_all = preview_all.get();
                                                                                            let total_len = chapters.len();
                                                                                            let shown: Vec<PreviewChapter> = if show_all {
                                                                                                chapters.clone()
                                                                                            } else {
                                                                                                chapters.iter().take(50).cloned().collect()
                                                                                            };
                                                                                            let has_more = total_len > 50 && !show_all;
                                                                                            let can_collapse = total_len > 50 && show_all;
                                                                                            let put_item = put_item.clone();
                                                                                            let put_label = put_label.clone();
                                                                                            let reader_book_for_rows = reader_book_id.clone();
                                                                                            view! {
                                                                                                <div class="yz-scan-chapter-list max-h-56 overflow-y-auto">
                                                                                                    {shown.into_iter().map(|chapter| {
                                                                                                        let index = chapter.index;
                                                                                                        let locked = chapter.locked;
                                                                                                        let chapter_title = chapter.title;
                                                                                                        let row_book = reader_book_for_rows.clone();
                                                                                                        let row_title = chapter_title.clone();
                                                                                                        view! {
                                                                                                            <button
                                                                                                                type="button"
                                                                                                                class="yz-scan-chapter-row yz-scan-chapter-btn"
                                                                                                                aria-label=format!("阅读第 {index} 章：{chapter_title}")
                                                                                                                on:click=move |_| open_reader(row_book.clone(), index, row_title.clone())
                                                                                                            >
                                                                                                                <span class="yz-scan-chapter-index">{index.to_string()}</span>
                                                                                                                <span class="yz-scan-chapter-title" title=chapter_title.clone()>{chapter_title.clone()}</span>
                                                                                                                {locked.then(|| view! { <span class="yz-scan-chapter-lock">"付费"</span> })}
                                                                                                            </button>
                                                                                                        }
                                                                                                    }).collect_view()}
                                                                                                </div>
                                                                                                {has_more.then(|| {
                                                                                                    view! {
                                                                                                        <button
                                                                                                            type="button"
                                                                                                            class="yz-scan-inline-btn yz-scan-preview-more"
                                                                                                            aria-label=format!("展开全部章节（共 {total_count} 章）")
                                                                                                            on:click=move |_| preview_all.set(true)
                                                                                                        >
                                                                                                            {format!("展开全部（共 {total_count} 章）")}
                                                                                                        </button>
                                                                                                    }
                                                                                                })}
                                                                                                {can_collapse.then(|| {
                                                                                                    view! {
                                                                                                        <button
                                                                                                            type="button"
                                                                                                            class="yz-scan-inline-btn yz-scan-preview-more"
                                                                                                            aria-label="收起章节，仅看前 50 章"
                                                                                                            on:click=move |_| preview_all.set(false)
                                                                                                        >
                                                                                                            "收起，只看前 50 章"
                                                                                                        </button>
                                                                                                    }
                                                                                                })}
                                                                                                <div class="yz-scan-preview-foot">
                                                                                                    <span class="yz-scan-preview-hint">"点章节可试读正文；加入番茄藏书后可下载并存入参考书"</span>
                                                                                                    <button
                                                                                                        type="button"
                                                                                                        class="yz-scan-put-btn"
                                                                                                        aria-label=put_label
                                                                                                        on:click=move |_| open_in_tomatodl(&put_item)
                                                                                                    >
                                                                                                        "加入番茄藏书"
                                                                                                    </button>
                                                                                                </div>
                                                                                            }.into_any()
                                                                                        }
                                                                                    }}
                                                                                }.into_any()
                                                                            }
                                                                        }}
                                                                    </div>
                                                                }
                                                            })}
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

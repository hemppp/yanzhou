//! 番茄藏书面板（对应 Rust 内置模块 `/api/fanqie/*`）。
//!
//! 数据全部经 server-rs 内置的 `/api/fanqie/*` 路由（不带 `X-Project-Id`）：
//!   - `POST /parse`            分享文案 / 链接 / 书号 → 书籍元数据；
//!   - `POST /download`         提交后台下载任务（整本或 1-based 闭区间）；
//!   - `GET  /progress/:jobId`  轮询进度（不走 `api_get` 的 30s 缓存）；
//!   - `GET  /result/:jobId`    仅 done 时可取全书正文；
//!   - `POST /cancel/:jobId`    取消排队 / 运行中的任务。
//!
//! 下载完成后自动调用 `create_reference` 存入当前项目「参考书」，
//! 随后可去 AI 对话拆书或到参考书面板阅读。
//!
//! 安全约定：所有 `spawn_local` 在 `await` 之后写信号前，都要先检查
//! `alive`（组件是否仍挂载）与 `gen`（本次流程是否已被新的解析 / 取消 /
//! 重置取代），避免面板卸载后访问已销毁的 reactive 值导致 WASM panic。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, Icon, ToastKind};
use crate::features::plugin_panels::plugin_request;
use crate::features::shell::open_panel;
use crate::features::writing::api::{create_reference, CreateReferenceBody};
use crate::features::writing::models::ReferenceChapter;
use crate::services::ApiError;

/// 番茄藏书 Rust 内置模块的统一 API 前缀（扫榜章节预览/正文也走这里）。
pub(crate) const FANQIE_API: &str = "/api/fanqie";

// ============================================================
// 数据形状
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BookInfo {
    #[serde(default)]
    book_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    intro: String,
    #[serde(default)]
    cover_url: String,
    #[serde(default)]
    word_count: i64,
    #[serde(default)]
    chapter_count: i64,
    #[serde(default)]
    serial_status: String,
    #[serde(default)]
    category_tags: Vec<String>,
    #[serde(default)]
    reading_count_text: String,
    /// 仅章节数 ≤ 200 时返回，便于选择起止章节。
    #[serde(default)]
    chapter_titles: Vec<String>,
    /// 契约未强制评分字段；两种键名都兼容，后端有则展示。
    #[serde(default)]
    score: Option<serde_json::Value>,
    #[serde(default)]
    rating: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadAck {
    #[serde(default)]
    job_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JobError {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JobProgress {
    #[serde(default)]
    job_id: String,
    #[serde(default)]
    book_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    current: i64,
    #[serde(default)]
    total: i64,
    #[serde(default)]
    chapter_title: String,
    #[serde(default)]
    error: Option<JobError>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadChapter {
    #[serde(default)]
    title: String,
    #[serde(default)]
    content: String,
}

/// 契约完整形状；`job_id` / `intro` / `cover_url` 目前不入参考书，仅保留以稳定反序列化。
#[allow(dead_code)]
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadResult {
    #[serde(default)]
    job_id: String,
    #[serde(default)]
    book_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    intro: String,
    #[serde(default)]
    cover_url: String,
    #[serde(default)]
    source_url: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    chapters: Vec<DownloadChapter>,
}

// ============================================================
// 流程状态
// ============================================================

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Idle,
    /// `POST /download` 已发出，等待返回 jobId。
    Starting,
    /// 轮询中（queued / running）。
    Polling(JobProgress),
    /// 下载完成，正在取 result 并写入参考书。
    Importing { title: String },
    /// 已存入参考书。
    Done { title: String },
    /// 用户主动取消。
    Canceled,
    /// 下载 / 提交失败。
    Failed { message: String },
    /// 下载成功但写入参考书失败。
    ImportFailed { message: String, retryable: bool },
}

// ============================================================
// 小工具
// ============================================================

fn seg(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('#', "%23")
        .replace(' ', "%20")
}

fn format_word_count(count: i64) -> String {
    if count <= 0 {
        return String::new();
    }
    if count >= 10_000 {
        let wan = count as f64 / 10_000.0;
        let text = format!("{wan:.1}");
        let text = text.trim_end_matches(".0");
        format!("{text} 万字")
    } else {
        format!("{count} 字")
    }
}

fn rating_text(book: &BookInfo) -> Option<String> {
    let raw = book.score.as_ref().or(book.rating.as_ref())?;
    let text = match raw {
        serde_json::Value::String(value) => value.trim().to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        _ => String::new(),
    };
    (!text.is_empty()).then_some(text)
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

fn name_initial(title: &str) -> String {
    title
        .trim()
        .chars()
        .next()
        .map(|ch| ch.to_string())
        .unwrap_or_else(|| "书".to_string())
}

fn title_at(titles: &[String], number: i64) -> Option<String> {
    if number < 1 {
        return None;
    }
    let title = titles.get((number - 1) as usize)?.trim();
    (!title.is_empty()).then(|| title.to_string())
}

fn parse_range(
    full_book: bool,
    start_raw: &str,
    end_raw: &str,
    chapter_count: i64,
) -> Result<Option<(i64, i64)>, String> {
    if full_book {
        return Ok(None);
    }
    let start: i64 = start_raw
        .trim()
        .parse()
        .map_err(|_| "起始章需填写正整数".to_string())?;
    let end: i64 = end_raw
        .trim()
        .parse()
        .map_err(|_| "结束章需填写正整数".to_string())?;
    if start < 1 {
        return Err("起始章不能小于 1".into());
    }
    if end < start {
        return Err("结束章不能小于起始章".into());
    }
    if chapter_count > 0 && end > chapter_count {
        return Err(format!("结束章不能超过总章节数（{chapter_count}）"));
    }
    Ok(Some((start, end)))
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

fn friendly_code(code: &str, message: &str) -> String {
    let trimmed = message.trim();
    match code {
        "CAPTCHA_REQUIRED" => "触发平台风控验证，请稍后重试".to_string(),
        "BUSY" => "已有番茄藏书下载任务在进行，请稍后再试".to_string(),
        "RATE_LIMITED" => "请求过于频繁，请稍后再试".to_string(),
        "UPSTREAM_TIMEOUT" => "番茄接口超时，请稍后重试".to_string(),
        "UPSTREAM_ERROR" => {
            if trimmed.is_empty() {
                "番茄接口异常，请稍后重试".to_string()
            } else if is_paywall_or_empty_reason(trimmed) {
                trimmed.to_string()
            } else {
                format!("番茄接口异常：{trimmed}")
            }
        }
        "JOB_TIMEOUT" => "任务超过最长运行时间，已终止，请重试".to_string(),
        "JOB_NOT_FOUND" => "下载任务不存在或已过期，请重新下载".to_string(),
        "JOB_NOT_DONE" => {
            if trimmed.is_empty() {
                "下载尚未完成，请稍候".to_string()
            } else {
                trimmed.to_string()
            }
        }
        "CANCELED" => "已取消下载".to_string(),
        "INVALID_INPUT" => {
            if trimmed.is_empty() {
                "无法从输入中识别番茄书号".to_string()
            } else {
                trimmed.to_string()
            }
        }
        "INVALID_RANGE" => {
            if trimmed.is_empty() {
                "章节范围不合法".to_string()
            } else {
                trimmed.to_string()
            }
        }
        "BOOK_NOT_FOUND" => {
            if trimmed.is_empty() {
                "未找到这本书（可能已下架）".to_string()
            } else {
                trimmed.to_string()
            }
        }
        "SERVICE_UNAVAILABLE" | "PLUGIN_UNAVAILABLE" => {
            "番茄藏书服务暂不可用，请稍后重试".to_string()
        }
        "UNAUTHORIZED" => "登录状态已失效，请重新登录".to_string(),
        "NETWORK_ERROR" => "无法连接到服务，请确认本地服务已启动".to_string(),
        "INVALID_RESPONSE" => "服务返回内容异常，请稍后重试".to_string(),
        "INTERNAL_ERROR" => {
            if trimmed.is_empty() {
                "服务内部错误，请稍后重试".to_string()
            } else {
                format!("服务内部错误：{trimmed}")
            }
        }
        _ => {
            if trimmed.is_empty() {
                format!("操作失败（{code}）")
            } else {
                trimmed.to_string()
            }
        }
    }
}

fn friendly_error(err: &ApiError) -> String {
    if err.status == 503 && err.code != "SERVICE_UNAVAILABLE" {
        return "番茄藏书服务暂不可用，请稍后重试".to_string();
    }
    if err.status == 404 && err.code == "NOT_FOUND" {
        return "番茄藏书服务暂不可用，请稍后重试".to_string();
    }
    friendly_code(&err.code, &err.message)
}

fn download_button_label(stage: &Stage) -> &'static str {
    match stage {
        Stage::Idle => "开始下载",
        Stage::Starting => "正在提交…",
        Stage::Polling(_) => "下载中…",
        Stage::Importing { .. } => "正在存入参考书…",
        Stage::Done { .. } => "已存入参考书",
        Stage::Canceled | Stage::Failed { .. } | Stage::ImportFailed { .. } => "重新下载",
    }
}

/// 无 `gloo-timers` 依赖的异步延时；面板卸载后由 `alive` / `gen` 守卫兜底。
async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

// ============================================================
// 跨面板打开请求（扫榜 → 番茄藏书）
// ============================================================

const OPEN_EVENT: &str = "nm:tomatodl-open";

#[derive(Clone, Debug)]
struct OpenRequest {
    book_id: String,
    title: String,
}

thread_local! {
    /// 面板尚未挂载时的待处理请求（避免 open_panel 后监听器还没注册导致事件丢失）。
    static PENDING_OPEN: RefCell<Option<OpenRequest>> = const { RefCell::new(None) };
    /// 当前已挂载的番茄藏书面板数量；> 0 时直接派发事件即可。
    static MOUNTED_PANELS: Cell<u32> = const { Cell::new(0) };
    static OPEN_LISTENERS: RefCell<
        HashMap<u64, wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>,
    > = RefCell::new(HashMap::new());
    static NEXT_OPEN_LISTENER_ID: Cell<u64> = const { Cell::new(1) };
}

/// 扫榜等入口请求把某本番茄小说放入番茄藏书：打开面板并自动解析。
///
/// 面板已挂载时直接派发 `nm:tomatodl-open`；尚未挂载时先登记 pending，
/// 由面板挂载时消费（随后 `open_panel`）。两条路径都不会丢请求。
pub(crate) fn request_open(book_id: String, title: String) {
    let book_id = book_id.trim().to_string();
    if book_id.is_empty() {
        return;
    }
    let title = title.trim().to_string();
    let mounted = MOUNTED_PANELS.with(|count| count.get());
    if mounted == 0 {
        PENDING_OPEN.with(|slot| {
            *slot.borrow_mut() = Some(OpenRequest {
                book_id,
                title,
            });
        });
        crate::features::shell::open_panel("tomatodl");
    } else {
        crate::features::shell::open_panel("tomatodl");
        dispatch_open_event(&book_id, &title);
    }
}

fn dispatch_open_event(book_id: &str, title: &str) {
    let detail = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &detail,
        &JsValue::from_str("bookId"),
        &JsValue::from_str(book_id),
    );
    let _ = js_sys::Reflect::set(
        &detail,
        &JsValue::from_str("title"),
        &JsValue::from_str(title),
    );
    crate::features::editor::dispatch_custom_event(OPEN_EVENT, detail.as_ref());
}

fn take_pending_open() -> Option<OpenRequest> {
    PENDING_OPEN.with(|slot| slot.borrow_mut().take())
}

// ============================================================
// 我的藏书（按项目持久化到 localStorage）
// ============================================================

const SHELF_LIMIT: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfBook {
    pub book_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub chapter_count: i64,
    #[serde(default)]
    pub updated_at: i64,
}

fn shelf_key(project_id: &str) -> String {
    format!("nm:tomatodl:shelf:{}", project_id.trim())
}

fn now_ms() -> i64 {
    js_sys::Date::now() as i64
}

fn read_shelf(project_id: &str) -> Vec<ShelfBook> {
    let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return Vec::new();
    };
    let Ok(Some(raw)) = storage.get_item(&shelf_key(project_id)) else {
        return Vec::new();
    };
    let mut books: Vec<ShelfBook> = serde_json::from_str(&raw).unwrap_or_default();
    books.retain(|book| !book.book_id.trim().is_empty());
    books.truncate(SHELF_LIMIT);
    books
}

fn write_shelf(project_id: &str, books: &[ShelfBook]) {
    let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return;
    };
    if let Ok(raw) = serde_json::to_string(books) {
        let _ = storage.set_item(&shelf_key(project_id), &raw);
    }
}

/// 列出项目「我的藏书」（最近更新的在前，最多 50 本）。
pub fn shelf_books(project_id: &str) -> Vec<ShelfBook> {
    read_shelf(project_id)
}

/// 记住一本书：同 bookId 去重并置顶，最多保留 50 本；缺省字段沿用已有记录。
/// localStorage 不可用时静默失败，不影响主流程。
pub fn remember_shelf_book(
    project_id: &str,
    book_id: &str,
    title: &str,
    author: &str,
    chapter_count: i64,
) {
    let book_id = book_id.trim();
    if book_id.is_empty() || project_id.trim().is_empty() {
        return;
    }
    let mut books = read_shelf(project_id);
    let existing = books
        .iter()
        .find(|book| book.book_id == book_id)
        .cloned();
    books.retain(|book| book.book_id != book_id);
    let title = title.trim();
    let author = author.trim();
    let entry = ShelfBook {
        book_id: book_id.to_string(),
        title: if title.is_empty() {
            existing
                .as_ref()
                .map(|book| book.title.clone())
                .unwrap_or_default()
        } else {
            title.to_string()
        },
        author: if author.is_empty() {
            existing
                .as_ref()
                .map(|book| book.author.clone())
                .unwrap_or_default()
        } else {
            author.to_string()
        },
        chapter_count: if chapter_count > 0 {
            chapter_count
        } else {
            existing.as_ref().map(|book| book.chapter_count).unwrap_or(0)
        },
        updated_at: now_ms(),
    };
    books.insert(0, entry);
    books.truncate(SHELF_LIMIT);
    write_shelf(project_id, &books);
}

/// 从项目「我的藏书」移除一本书。
pub fn remove_shelf_book(project_id: &str, book_id: &str) {
    let book_id = book_id.trim();
    if book_id.is_empty() || project_id.trim().is_empty() {
        return;
    }
    let mut books = read_shelf(project_id);
    let before = books.len();
    books.retain(|book| book.book_id != book_id);
    if books.len() != before {
        write_shelf(project_id, &books);
    }
}

// ============================================================
// 面板
// ============================================================

#[component]
pub fn TomatoDlPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);

    // 生命周期守卫：组件卸载后置 false / 递增代次，阻止所有挂起任务写信号。
    let alive = Arc::new(AtomicBool::new(true));
    let gen = Arc::new(AtomicU64::new(0));
    {
        let alive_cleanup = Arc::clone(&alive);
        let gen_cleanup = Arc::clone(&gen);
        on_cleanup(move || {
            alive_cleanup.store(false, Ordering::Relaxed);
            gen_cleanup.fetch_add(1, Ordering::SeqCst);
        });
    }

    // 输入与解析结果
    let input = RwSignal::new(String::new());
    let parsing = RwSignal::new(false);
    let parse_error = RwSignal::new(None::<String>);
    let book_sig = RwSignal::new(None::<BookInfo>);
    let cover_failed = RwSignal::new(false);
    let intro_open = RwSignal::new(false);
    // 我的藏书（localStorage 持久化；挂载时读取，增删后刷新）
    let shelf = RwSignal::new(shelf_books(&project_id.get_value()));

    // 下载范围
    let full_book = RwSignal::new(true);
    let start_chapter = RwSignal::new("1".to_string());
    let end_chapter = RwSignal::new(String::new());
    let range_error = RwSignal::new(None::<String>);

    // 任务进度 / 取消 / 入库
    let stage = RwSignal::new(Stage::Idle);
    let cancel_busy = RwSignal::new(false);
    let cancel_requested = RwSignal::new(false);
    let cancel_error = RwSignal::new(None::<String>);
    let last_job_id = StoredValue::new(String::new());
    let job_title = StoredValue::new(String::new());

    let busy = move || {
        matches!(
            stage.get(),
            Stage::Starting | Stage::Polling(_) | Stage::Importing { .. }
        )
    };

    let gen_reset = Arc::clone(&gen);
    let reset_flow = move || {
        gen_reset.fetch_add(1, Ordering::SeqCst);
        last_job_id.set_value(String::new());
        job_title.set_value(String::new());
        cancel_busy.set(false);
        cancel_requested.set(false);
        cancel_error.set(None);
        range_error.set(None);
        stage.set(Stage::Idle);
    };

    let reset_flow_for_all = reset_flow.clone();
    let reset_all = move || {
        reset_flow_for_all();
        input.set(String::new());
        parse_error.set(None);
        book_sig.set(None);
        cover_failed.set(false);
        intro_open.set(false);
        full_book.set(true);
        start_chapter.set("1".to_string());
        end_chapter.set(String::new());
    };

    // 取 /result 并存入参考书。完成后可重试（仅当下载结果仍在 30 分钟 TTL 内）。
    let alive_import = Arc::clone(&alive);
    let gen_import = Arc::clone(&gen);
    let start_import = move |job_id: String| {
        if job_id.trim().is_empty() {
            stage.set(Stage::ImportFailed {
                message: "缺少任务号，无法存入参考书".into(),
                retryable: false,
            });
            return;
        }
        let pid = project_id.get_value();
        if pid.trim().is_empty() {
            stage.set(Stage::ImportFailed {
                message: "缺少项目信息，无法存入参考书".into(),
                retryable: false,
            });
            return;
        }
        let fallback_title = job_title.get_value();
        let my_gen = gen_import.fetch_add(1, Ordering::SeqCst) + 1;
        stage.set(Stage::Importing {
            title: fallback_title.clone(),
        });
        let alive = Arc::clone(&alive_import);
        let gen = Arc::clone(&gen_import);
        spawn_local(async move {
            let path = format!("{FANQIE_API}/result/{}", seg(&job_id));
            let result: Result<DownloadResult, ApiError> =
                plugin_request("GET", &path, "", None).await;
            if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            let data = match result {
                Ok(data) => data,
                Err(err) => {
                    let retryable = !(err.status == 404
                        || err.code == "JOB_NOT_FOUND"
                        || err.code == "JOB_NOT_DONE");
                    stage.set(Stage::ImportFailed {
                        message: friendly_error(&err),
                        retryable,
                    });
                    return;
                }
            };

            let book_title = if data.title.trim().is_empty() {
                if fallback_title.trim().is_empty() {
                    "未命名参考书".to_string()
                } else {
                    fallback_title.trim().to_string()
                }
            } else {
                data.title.trim().to_string()
            };
            let author = data.author.trim().to_string();
            let source = {
                let url = data.source_url.trim();
                if url.is_empty() {
                    format!("番茄藏书 {}", data.book_id)
                } else {
                    format!("番茄藏书 {url}")
                }
            };
            let mut chapters: Vec<ReferenceChapter> = data
                .chapters
                .into_iter()
                .map(|chapter| ReferenceChapter {
                    title: chapter.title,
                    content: chapter.content,
                })
                .collect();
            // 契约约定 content 为全书拼接文本；若缺失则本地兜底拼接。
            let content = if data.content.trim().is_empty() {
                chapters
                    .iter()
                    .map(|chapter| format!("{}\n\n{}", chapter.title, chapter.content))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            } else {
                data.content
            };
            if chapters.is_empty() && !content.trim().is_empty() {
                chapters.push(ReferenceChapter {
                    title: book_title.clone(),
                    content: content.clone(),
                });
            }

            let body = CreateReferenceBody {
                project_id: pid.clone(),
                title: book_title.clone(),
                author: (!author.is_empty()).then_some(author),
                content,
                chapters,
                current_chapter: 0,
                source: Some(source),
            };
            match create_reference(&pid, &body).await {
                Ok(saved) => {
                    if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    let saved_title = if saved.title.trim().is_empty() {
                        book_title
                    } else {
                        saved.title
                    };
                    stage.set(Stage::Done {
                        title: saved_title.clone(),
                    });
                    push_toast(
                        ToastKind::Success,
                        format!("《{saved_title}》已存入参考书，可去 AI 对话拆书"),
                    );
                }
                Err(err) => {
                    if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    stage.set(Stage::ImportFailed {
                        message: format!("存入参考书失败：{}", err.message),
                        retryable: true,
                    });
                }
            }
        });
    };

    let alive_cancel = Arc::clone(&alive);
    let cancel_download = move || {
        if cancel_busy.get_untracked() || cancel_requested.get_untracked() {
            return;
        }
        let job_id = last_job_id.get_value();
        if job_id.is_empty() {
            return;
        }
        // 不做乐观取消：保持轮询，等后端把任务置为 CANCELED 再收尾；
        // 取消请求失败时提示错误并恢复可重试（进度轮询会继续对齐状态）。
        cancel_busy.set(true);
        cancel_error.set(None);
        let alive = Arc::clone(&alive_cancel);
        spawn_local(async move {
            let path = format!("{FANQIE_API}/cancel/{}", seg(&job_id));
            let result: Result<serde_json::Value, ApiError> =
                plugin_request("POST", &path, "", None).await;
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            cancel_busy.set(false);
            // 任务可能已在取消请求返回前结束（done / error），只更新仍在轮询的界面。
            if !matches!(stage.get_untracked(), Stage::Polling(_)) {
                return;
            }
            match result {
                Ok(_) => cancel_requested.set(true),
                Err(err) => {
                    cancel_requested.set(false);
                    cancel_error.set(Some(friendly_error(&err)));
                }
            }
        });
    };

    let alive_parse = Arc::clone(&alive);
    let gen_parse = Arc::clone(&gen);
    let reset_flow_for_parse = reset_flow.clone();
    // 解析入口：可被按钮、输入框快捷键与扫榜事件复用；新请求会递增代次，
    // 让仍在途的旧解析结果自动作废（同一本书重复派发事件也能重新解析）。
    let start_parse = move |raw_text: String| {
        let text = raw_text.trim().to_string();
        if text.is_empty() {
            parse_error.set(Some("请先粘贴番茄小说分享文案、链接或书号".into()));
            return;
        }
        if text.chars().count() > 2048 {
            parse_error.set(Some("输入过长（最多 2048 字）".into()));
            return;
        }
        parsing.set(true);
        parse_error.set(None);
        reset_flow_for_parse();
        let my_gen = gen_parse.load(Ordering::SeqCst);
        let alive = Arc::clone(&alive_parse);
        let gen = Arc::clone(&gen_parse);
        let pid_parse = project_id.get_value();
        let shelf_parse = shelf;
        spawn_local(async move {
            let body = json!({ "input": text });
            let result: Result<BookInfo, ApiError> = plugin_request(
                "POST",
                &format!("{FANQIE_API}/parse"),
                "",
                Some(&body),
            )
            .await;
            if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            parsing.set(false);
            match result {
                Ok(book) => {
                    let total = book.chapter_count.max(0);
                    // 解析成功：自动记入「我的藏书」（同书去重置顶，补齐章节数）。
                    let shelf_book_id = book.book_id.trim().to_string();
                    if !shelf_book_id.is_empty() {
                        remember_shelf_book(
                            &pid_parse,
                            &shelf_book_id,
                            &book.title,
                            &book.author,
                            total,
                        );
                        shelf_parse.set(shelf_books(&pid_parse));
                    }
                    cover_failed.set(false);
                    intro_open.set(false);
                    full_book.set(true);
                    start_chapter.set("1".to_string());
                    end_chapter.set(if total > 0 { total.to_string() } else { String::new() });
                    range_error.set(None);
                    book_sig.set(Some(book));
                }
                Err(err) => parse_error.set(Some(friendly_error(&err))),
            }
        });
    };
    let do_parse = {
        let start_parse_click = start_parse.clone();
        move || start_parse_click(input.get_untracked())
    };

    let alive_download = Arc::clone(&alive);
    let gen_download = Arc::clone(&gen);
    let start_import_for_download = start_import.clone();
    let start_download = move || {
        if matches!(
            stage.get_untracked(),
            Stage::Starting | Stage::Polling(_) | Stage::Importing { .. } | Stage::Done { .. }
        ) {
            return;
        }
        let Some(book) = book_sig.get_untracked() else {
            return;
        };
        let total = book.chapter_count.max(0);
        let range = match parse_range(
            full_book.get_untracked(),
            &start_chapter.get_untracked(),
            &end_chapter.get_untracked(),
            total,
        ) {
            Ok(range) => range,
            Err(message) => {
                range_error.set(Some(message));
                return;
            }
        };
        range_error.set(None);
        let mut body = json!({ "bookId": book.book_id });
        if let Some((start, end)) = range {
            body["startChapter"] = json!(start);
            body["endChapter"] = json!(end);
        }
        let my_gen = gen_download.fetch_add(1, Ordering::SeqCst) + 1;
        let title = if book.title.trim().is_empty() {
            "未命名书籍".to_string()
        } else {
            book.title.trim().to_string()
        };
        last_job_id.set_value(String::new());
        job_title.set_value(title);
        cancel_busy.set(false);
        cancel_requested.set(false);
        cancel_error.set(None);
        stage.set(Stage::Starting);

        let alive = Arc::clone(&alive_download);
        let gen = Arc::clone(&gen_download);
        let import = start_import_for_download.clone();
        spawn_local(async move {
            let resp: Result<DownloadAck, ApiError> = plugin_request(
                "POST",
                &format!("{FANQIE_API}/download"),
                "",
                Some(&body),
            )
            .await;
            if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            let job_id = match resp {
                Ok(ack) => ack.job_id,
                Err(err) => {
                    stage.set(Stage::Failed {
                        message: friendly_error(&err),
                    });
                    return;
                }
            };
            if job_id.trim().is_empty() {
                stage.set(Stage::Failed {
                    message: "下载任务未返回任务号，请重试".into(),
                });
                return;
            }
            last_job_id.set_value(job_id.clone());

            let mut failures = 0u32;
            loop {
                if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                let path = format!("{FANQIE_API}/progress/{}", seg(&job_id));
                let progress: Result<JobProgress, ApiError> =
                    plugin_request("GET", &path, "", None).await;
                if !alive.load(Ordering::Relaxed) || gen.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                match progress {
                    Ok(p) => {
                        failures = 0;
                        if !p.title.trim().is_empty() {
                            job_title.set_value(p.title.clone());
                        }
                        match p.status.as_str() {
                            "done" => {
                                cancel_requested.set(false);
                                cancel_error.set(None);
                                import(job_id.clone());
                                break;
                            }
                            "error" => {
                                let (code, message) = p
                                    .error
                                    .clone()
                                    .map(|err| (err.code, err.message))
                                    .unwrap_or_default();
                                cancel_requested.set(false);
                                cancel_error.set(None);
                                if code == "CANCELED" {
                                    stage.set(Stage::Canceled);
                                } else {
                                    stage.set(Stage::Failed {
                                        message: friendly_code(&code, &message),
                                    });
                                }
                                break;
                            }
                            _ => stage.set(Stage::Polling(p)),
                        }
                    }
                    Err(err) => {
                        if err.code == "JOB_NOT_FOUND" {
                            cancel_requested.set(false);
                            cancel_error.set(None);
                            stage.set(Stage::Failed {
                                message: friendly_error(&err),
                            });
                            break;
                        }
                        failures += 1;
                        if failures >= 3 {
                            cancel_requested.set(false);
                            cancel_error.set(None);
                            stage.set(Stage::Failed {
                                message: friendly_error(&err),
                            });
                            break;
                        }
                    }
                }
                sleep_ms(800).await;
            }
        });
    };

    // 交互闭包副本（供重渲染闭包内多次 clone 使用）。
    let parse_for_click = do_parse.clone();
    let parse_for_key = do_parse.clone();
    let reset_all_for_stage = reset_all.clone();
    let import_for_stage = start_import.clone();
    let cancel_for_stage = cancel_download.clone();

    // 扫榜等入口的跨面板事件：nm:tomatodl-open { bookId, title } → 重置并自动解析。
    let handle_open = {
        let alive_open = Arc::clone(&alive);
        let reset_all_open = reset_all.clone();
        let start_parse_open = start_parse.clone();
        move |book_id: String, title: String| {
            if !alive_open.load(Ordering::Relaxed) {
                return;
            }
            let book_id = book_id.trim().to_string();
            let title = title.trim().to_string();
            let text = if !book_id.is_empty() { book_id } else { title };
            if text.is_empty() {
                return;
            }
            if busy() {
                // 下载任务进行中：不打断当前任务，提示用户稍后再试。
                push_toast(ToastKind::Info, "已有番茄藏书下载任务在进行，请稍后再试");
                return;
            }
            // 其他入口（扫榜收藏）可能已先写入书架，这里同步一次面板内书架状态。
            let pid = project_id.get_value();
            shelf.set(shelf_books(&pid));
            reset_all_open();
            input.set(text.clone());
            start_parse_open(text);
        }
    };

    // 我的藏书：打开 = 复用自动解析；移除 = 写 localStorage 并刷新列表。
    let open_from_shelf = handle_open.clone();
    let remove_from_shelf = move |book_id: String| {
        let pid = project_id.get_value();
        remove_shelf_book(&pid, &book_id);
        shelf.set(shelf_books(&pid));
    };

    let open_listener_id = NEXT_OPEN_LISTENER_ID.with(|cell| {
        let id = cell.get();
        cell.set(id.wrapping_add(1));
        id
    });
    {
        let handle_event = handle_open.clone();
        let alive_event = Arc::clone(&alive);
        let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |event: web_sys::Event| {
                if !alive_event.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(event) = event.dyn_into::<web_sys::CustomEvent>() else {
                    return;
                };
                let detail = event.detail();
                let book_id = js_sys::Reflect::get(&detail, &JsValue::from_str("bookId"))
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_default();
                let title = js_sys::Reflect::get(&detail, &JsValue::from_str("title"))
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_default();
                handle_event(book_id, title);
            },
        );
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                OPEN_EVENT,
                handler.as_ref().unchecked_ref(),
            );
        }
        OPEN_LISTENERS.with(|listeners| {
            listeners.borrow_mut().insert(open_listener_id, handler);
        });
    }
    on_cleanup(move || {
        MOUNTED_PANELS.with(|count| count.set(count.get().saturating_sub(1)));
        if let Some(handler) =
            OPEN_LISTENERS.with(|listeners| listeners.borrow_mut().remove(&open_listener_id))
        {
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    OPEN_EVENT,
                    handler.as_ref().unchecked_ref(),
                );
            }
            drop(handler);
        }
    });
    MOUNTED_PANELS.with(|count| count.set(count.get() + 1));
    // 面板挂载时消费此前排队的打开请求（open_panel 后监听器尚未注册时的兜底）。
    if let Some(request) = take_pending_open() {
        handle_open(request.book_id, request.title);
    }

    // 书籍卡片
    let book_card = move || {
        let book = book_sig.get()?;
        let title = if book.title.trim().is_empty() {
            "未命名书籍".to_string()
        } else {
            book.title.trim().to_string()
        };
        let author = book.author.trim().to_string();
        let intro = book.intro.trim().to_string();
        let intro_long = intro.chars().count() > 110;
        let expanded = intro_open.get();
        let intro_text = if intro_long && !expanded {
            truncate_chars(&intro, 110)
        } else {
            intro.clone()
        };
        let cover_url = book.cover_url.trim().to_string();
        let show_cover = !cover_url.is_empty() && !cover_failed.get();
        let status = book.serial_status.trim().to_string();
        let status_is_done = status.contains("完结");
        let word_text = format_word_count(book.word_count);
        let rating = rating_text(&book);
        let tags: Vec<String> = book
            .category_tags
            .iter()
            .filter_map(|tag| {
                let tag = tag.trim();
                (!tag.is_empty()).then(|| tag.to_string())
            })
            .collect();
        let reading = book.reading_count_text.trim().to_string();
        let chapter_count = book.chapter_count.max(0);
        let book_id = book.book_id.clone();
        let cover_alt = format!("《{}》封面", title);
        let initial = name_initial(&title);
        Some(
            view! {
                <section class="yz-td-book">
                    <div class="yz-td-cover-box">
                        {if show_cover {
                            view! {
                                <img
                                    class="yz-td-cover"
                                    src=cover_url
                                    alt=cover_alt
                                    loading="lazy"
                                    referrerpolicy="no-referrer"
                                    on:error=move |_| cover_failed.set(true)
                                />
                            }
                                .into_any()
                        } else {
                            view! {
                                <div class="yz-td-cover yz-td-cover-fallback" aria-hidden="true">
                                    <span class="yz-td-cover-glyph">{initial}</span>
                                    <span class="yz-td-cover-caption">"番茄藏书"</span>
                                </div>
                            }
                                .into_any()
                        }}
                    </div>
                    <div class="yz-td-book-main">
                        <div class="yz-td-book-head">
                            <h2 class="yz-td-book-title">{title.clone()}</h2>
                            {(!status.is_empty()).then(|| {
                                view! {
                                    <span class=if status_is_done {
                                        "yz-td-status is-done"
                                    } else {
                                        "yz-td-status"
                                    }>{status.clone()}</span>
                                }
                            })}
                        </div>
                        {(!author.is_empty()).then(|| {
                            view! { <div class="yz-td-book-author">{author.clone()}</div> }
                        })}
                        <div class="yz-td-meta">
                            {(!word_text.is_empty()).then(|| {
                                view! { <span class="mc-num">{word_text.clone()}</span> }
                            })}
                            {(chapter_count > 0).then(|| {
                                view! { <span class="mc-num">{format!("{chapter_count} 章")}</span> }
                            })}
                            {(!reading.is_empty()).then(|| {
                                view! { <span class="mc-num">{reading.clone()}</span> }
                            })}
                            {rating.clone().map(|score| {
                                view! { <span class="mc-num">{format!("评分 {score}")}</span> }
                            })}
                        </div>
                        {(!tags.is_empty()).then(|| {
                            view! {
                                <div class="yz-td-tags">
                                    {tags
                                        .clone()
                                        .into_iter()
                                        .map(|tag| view! { <span class="yz-td-tag">{tag}</span> })
                                        .collect_view()}
                                </div>
                            }
                        })}
                        {(!intro.is_empty()).then(|| {
                            view! {
                                <div class="yz-td-intro-wrap">
                                    <div class="yz-td-intro-label">"简介"</div>
                                    <p class="yz-td-intro">{intro_text.clone()}</p>
                                    {intro_long.then(|| {
                                        view! {
                                            <button
                                                type="button"
                                                class="yz-td-link"
                                                aria-expanded=expanded.to_string()
                                                on:click=move |_| intro_open.update(|open| *open = !*open)
                                            >
                                                {if expanded { "收起简介" } else { "展开全部" }}
                                            </button>
                                        }
                                    })}
                                </div>
                            }
                        })}
                        <div class="yz-td-book-id">
                            "书号 "
                            <span class="mc-num">{book_id.clone()}</span>
                        </div>
                    </div>
                </section>
            }
            .into_any(),
        )
    };

    // 下载范围
    let range_section = move || {
        let book = book_sig.get()?;
        let stage_now = stage.get();
        if matches!(&stage_now, Stage::Done { .. }) {
            return None;
        }
        let busy_now = parsing.get()
            || matches!(
                &stage_now,
                Stage::Starting | Stage::Polling(_) | Stage::Importing { .. }
            );
        let chapter_count = book.chapter_count.max(0);
        let full = full_book.get();
        let range_ok = parse_range(
            full,
            &start_chapter.get(),
            &end_chapter.get(),
            chapter_count,
        );
        let summary = match &range_ok {
            Ok(None) => {
                if chapter_count > 0 {
                    format!("整本 · 共 {chapter_count} 章")
                } else {
                    "整本下载".to_string()
                }
            }
            Ok(Some((start, end))) => {
                format!("第 {start}–{end} 章 · 共 {} 章", end - start + 1)
            }
            Err(_) => "请填写有效章节范围".to_string(),
        };
        let titles = book.chapter_titles.clone();
        let start_preview = match &range_ok {
            Ok(Some((start, _))) => title_at(&titles, *start).map(|title| (*start, title)),
            _ => None,
        };
        let end_preview = match &range_ok {
            Ok(Some((_, end))) => title_at(&titles, *end).map(|title| (*end, title)),
            _ => None,
        };
        let start_click = start_download.clone();
        let error_now = range_error.get();
        let range_valid = range_ok.is_ok();
        Some(
            view! {
                <section class="yz-td-card yz-td-range">
                    <div class="yz-td-range-head">
                        <span class="yz-td-label">"下载范围"</span>
                        <span class=if range_valid {
                            "yz-td-range-summary mc-num"
                        } else {
                            "yz-td-range-summary is-invalid mc-num"
                        }>{summary}</span>
                    </div>
                    <div class="yz-td-seg" role="group" aria-label="下载范围">
                        <button
                            type="button"
                            class=if full { "yz-td-seg-btn is-active" } else { "yz-td-seg-btn" }
                            aria-pressed=full.to_string()
                            disabled=busy_now
                            on:click=move |_| {
                                full_book.set(true);
                                range_error.set(None);
                            }
                        >
                            "整本下载"
                        </button>
                        <button
                            type="button"
                            class=if !full { "yz-td-seg-btn is-active" } else { "yz-td-seg-btn" }
                            aria-pressed=(!full).to_string()
                            disabled=busy_now
                            on:click=move |_| {
                                full_book.set(false);
                                range_error.set(None);
                                if start_chapter.get_untracked().trim().is_empty() {
                                    start_chapter.set("1".to_string());
                                }
                                let total = book_sig
                                    .get_untracked()
                                    .map(|book| book.chapter_count)
                                    .unwrap_or(0);
                                if end_chapter.get_untracked().trim().is_empty() && total > 0 {
                                    end_chapter.set(total.to_string());
                                }
                            }
                        >
                            "自选章节"
                        </button>
                    </div>
                    {(!full).then(|| {
                        view! {
                            <div class="yz-td-range-inputs">
                                <label class="yz-td-field">
                                    <span class="yz-td-field-label">"起始章"</span>
                                    <input
                                        type="number"
                                        inputmode="numeric"
                                        min="1"
                                        class="yz-td-number mc-num"
                                        prop:value=move || start_chapter.get()
                                        on:input=move |ev| {
                                            start_chapter.set(event_target_value(&ev));
                                            range_error.set(None);
                                        }
                                        disabled=busy_now
                                    />
                                </label>
                                <span class="yz-td-range-dash" aria-hidden="true">"—"</span>
                                <label class="yz-td-field">
                                    <span class="yz-td-field-label">"结束章"</span>
                                    <input
                                        type="number"
                                        inputmode="numeric"
                                        min="1"
                                        class="yz-td-number mc-num"
                                        prop:value=move || end_chapter.get()
                                        on:input=move |ev| {
                                            end_chapter.set(event_target_value(&ev));
                                            range_error.set(None);
                                        }
                                        disabled=busy_now
                                    />
                                </label>
                                {(chapter_count > 0).then(|| {
                                    view! {
                                        <span class="yz-td-range-total mc-num">
                                            {format!("共 {chapter_count} 章")}
                                        </span>
                                    }
                                })}
                            </div>
                        }
                    })}
                    {start_preview.map(|(number, chapter_title)| {
                        view! {
                            <div class="yz-td-range-preview">
                                <span class="yz-td-range-num mc-num">{format!("第 {number} 章")}</span>
                                <span class="yz-td-range-name">{chapter_title}</span>
                            </div>
                        }
                    })}
                    {end_preview.map(|(number, chapter_title)| {
                        view! {
                            <div class="yz-td-range-preview">
                                <span class="yz-td-range-num mc-num">{format!("第 {number} 章")}</span>
                                <span class="yz-td-range-name">{chapter_title}</span>
                            </div>
                        }
                    })}
                    {error_now.map(|message| {
                        view! {
                            <div class="yz-td-banner yz-td-banner-error" role="alert">
                                {message}
                            </div>
                        }
                    })}
                    <div class="yz-td-actions">
                        <span class="yz-td-actions-hint">
                            "下载完成后自动存入参考书；整本导入耗时较长，请耐心等待。"
                        </span>
                        <button
                            type="button"
                            class="yz-td-btn yz-td-btn-primary"
                            disabled=move || {
                                matches!(
                                    stage.get(),
                                    Stage::Starting
                                        | Stage::Polling(_)
                                        | Stage::Importing { .. }
                                        | Stage::Done { .. }
                                ) || parsing.get()
                            }
                            on:click=move |_| start_click()
                        >
                            {move || download_button_label(&stage.get())}
                        </button>
                    </div>
                </section>
            }
            .into_any(),
        )
    };

    // 进度 / 结果状态卡片
    let stage_panel = move || -> Option<AnyView> {
        match stage.get() {
            Stage::Idle => None,
            Stage::Starting => Some(
                view! {
                    <section class="yz-td-progress" aria-live="polite">
                        <div class="yz-td-progress-head">
                            <div class="yz-td-progress-heading">
                                <span class="yz-td-progress-title">"正在提交下载任务"</span>
                                <span class="yz-td-progress-status">"请稍候"</span>
                            </div>
                        </div>
                        <div
                            class="yz-td-bar"
                            role="progressbar"
                            aria-label="下载进度"
                            aria-valuemin="0"
                            aria-valuemax="100"
                            aria-valuenow="0"
                        >
                            <div class="yz-td-bar-fill is-queued" style="width: 20%"></div>
                        </div>
                        <div class="yz-td-progress-hint">
                            "任务进入队列后会自动开始；同一时间只执行一个下载任务。"
                        </div>
                    </section>
                }
                    .into_any(),
            ),
            Stage::Polling(job) => {
                let total = job.total.max(0);
                let current = job.current.max(0);
                let has_total = total > 0;
                let is_queued = job.status == "queued";
                let percent = if has_total {
                    ((current * 100) / total).clamp(0, 100)
                } else {
                    0
                };
                let status_text = if is_queued { "排队中" } else { "下载中" };
                let title = if job.title.trim().is_empty() {
                    job_title.get_value()
                } else {
                    job.title.trim().to_string()
                };
                let heading = if title.is_empty() {
                    "正在下载".to_string()
                } else {
                    format!("《{title}》")
                };
                let chapter_title = job.chapter_title.trim().to_string();
                let count_text = if has_total {
                    format!("{current} / {total} 章")
                } else {
                    format!("{current} 章")
                };
                let show_cancel = matches!(job.status.as_str(), "queued" | "running");
                let cancel_busy_now = cancel_busy.get();
                let cancel_requested_now = cancel_requested.get();
                let cancel_error_now = cancel_error.get();
                let cancel_disabled = cancel_busy_now || cancel_requested_now;
                let cancel_label = if cancel_busy_now {
                    "取消中…"
                } else if cancel_requested_now {
                    "等待停止…"
                } else {
                    "取消下载"
                };
                let cancel_click = cancel_for_stage.clone();
                Some(
                    view! {
                        <section class="yz-td-progress" aria-live="polite">
                            <div class="yz-td-progress-head">
                                <div class="yz-td-progress-heading">
                                    <span class="yz-td-progress-title">{heading}</span>
                                    <span class="yz-td-progress-status">{status_text}</span>
                                </div>
                                <span class="yz-td-progress-count mc-num">{count_text.clone()}</span>
                            </div>
                            <div
                                class="yz-td-bar"
                                role="progressbar"
                                aria-label="下载进度"
                                aria-valuemin="0"
                                aria-valuemax="100"
                                aria-valuenow=percent.to_string()
                                aria-valuetext=count_text
                            >
                                <div
                                    class=if is_queued {
                                        "yz-td-bar-fill is-queued"
                                    } else {
                                        "yz-td-bar-fill"
                                    }
                                    style=format!("width: {percent}%")
                                ></div>
                            </div>
                            <div class="yz-td-progress-foot">
                                <span class="yz-td-progress-chapter">
                                    {if is_queued {
                                        "等待当前任务结束后开始…".to_string()
                                    } else if chapter_title.is_empty() {
                                        "正在抓取章节…".to_string()
                                    } else {
                                        format!("当前：{chapter_title}")
                                    }}
                                </span>
                                {show_cancel.then(|| {
                                    view! {
                                        <button
                                            type="button"
                                            class="yz-td-btn yz-td-btn-danger"
                                            disabled=cancel_disabled
                                            on:click=move |_| cancel_click()
                                        >
                                            {cancel_label}
                                        </button>
                                    }
                                })}
                            </div>
                            {cancel_error_now.map(|message| {
                                view! {
                                    <div class="yz-td-banner yz-td-banner-error" role="alert">
                                        <div class="yz-td-banner-title">"取消失败"</div>
                                        <div>{message}</div>
                                    </div>
                                }
                            })}
                            <div class="yz-td-progress-hint">
                                {if cancel_requested_now && !cancel_busy_now {
                                    "已请求取消，等待当前批次结束…".to_string()
                                } else {
                                    "番茄接口按每批最多 30 章、间隔约 6 秒抓取；下载完成后自动存入参考书。"
                                        .to_string()
                                }}
                            </div>
                        </section>
                    }
                        .into_any(),
                )
            }
            Stage::Importing { title } => {
                let display = if title.trim().is_empty() {
                    job_title.get_value()
                } else {
                    title
                };
                let heading = if display.is_empty() {
                    "下载完成".to_string()
                } else {
                    format!("《{display}》下载完成")
                };
                Some(
                    view! {
                        <section class="yz-td-progress is-importing" aria-live="polite">
                            <div class="yz-td-progress-head">
                                <div class="yz-td-progress-heading">
                                    <span class="yz-td-progress-title">{heading}</span>
                                    <span class="yz-td-progress-status is-success">
                                        "正在存入参考书"
                                    </span>
                                </div>
                                <span class="yz-td-spin" aria-hidden="true"></span>
                            </div>
                            <div class="yz-td-progress-hint">
                                "正在把章节写入本项目的参考书，请稍候…"
                            </div>
                        </section>
                    }
                        .into_any(),
                )
            }
            Stage::Done { title } => {
                let reset_click = reset_all_for_stage.clone();
                Some(
                    view! {
                        <section class="yz-td-done" aria-live="polite">
                            <div class="yz-td-done-head">
                                <span class="yz-td-done-stamp" aria-hidden="true">"藏"</span>
                                <div class="yz-td-done-text">
                                    <div class="yz-td-done-title">
                                        {format!("《{title}》已存入参考书")}
                                    </div>
                                    <div class="yz-td-done-hint">
                                        "可以到 AI 对话里选中这本书开始拆书，或到参考书面板阅读。"
                                    </div>
                                </div>
                            </div>
                            <div class="yz-td-done-actions">
                                <button
                                    type="button"
                                    class="yz-td-btn yz-td-btn-primary"
                                    on:click=move |_| open_panel("ai-chat")
                                >
                                    <Icon name="sparkles" size=14/>
                                    "去 AI 对话拆书"
                                </button>
                                <button
                                    type="button"
                                    class="yz-td-btn"
                                    on:click=move |_| open_panel("reference")
                                >
                                    "查看参考书"
                                </button>
                                <button
                                    type="button"
                                    class="yz-td-btn yz-td-btn-ghost"
                                    on:click=move |_| reset_click()
                                >
                                    "再导一本"
                                </button>
                            </div>
                        </section>
                    }
                        .into_any(),
                )
            }
            Stage::Canceled => Some(
                view! {
                    <section class="yz-td-banner yz-td-banner-info" role="status">
                        <span>"已取消下载。可调整章节范围后重新下载。"</span>
                    </section>
                }
                    .into_any(),
            ),
            Stage::Failed { message } => Some(
                view! {
                    <section class="yz-td-banner yz-td-banner-error" role="alert">
                        <div class="yz-td-banner-title">"下载未完成"</div>
                        <div>{message}</div>
                    </section>
                }
                    .into_any(),
            ),
            Stage::ImportFailed { message, retryable } => {
                let retry_import = import_for_stage.clone();
                Some(
                    view! {
                        <section class="yz-td-banner yz-td-banner-error" role="alert">
                            <div class="yz-td-banner-title">"存入参考书失败"</div>
                            <div>{message}</div>
                            {retryable.then(|| {
                                view! {
                                    <div class="yz-td-banner-actions">
                                        <button
                                            type="button"
                                            class="yz-td-btn"
                                            on:click=move |_| {
                                                let id = last_job_id.get_value();
                                                retry_import(id);
                                            }
                                        >
                                            "重试导入"
                                        </button>
                                        <span class="yz-td-banner-hint">
                                            "下载结果保留 30 分钟"
                                        </span>
                                    </div>
                                }
                            })}
                        </section>
                    }
                        .into_any(),
                )
            }
        }
    };

    // 我的藏书：有记录时才显示；打开走 handle_open 自动解析，移除即时生效。
    let shelf_section = move || -> Option<AnyView> {
        let books = shelf.get();
        if books.is_empty() {
            return None;
        }
        let open_base = open_from_shelf.clone();
        let remove_base = remove_from_shelf;
        let count_text = format!("共 {} 本 · 点「打开」自动解析", books.len());
        Some(
            view! {
                <section class="yz-td-card yz-td-shelf" aria-label="我的藏书">
                    <div class="yz-td-shelf-head">
                        <span class="yz-td-label">"我的藏书"</span>
                        <span class="yz-td-shelf-hint">{count_text}</span>
                    </div>
                    <div class="yz-td-shelf-list">
                        {books
                            .into_iter()
                            .map(|book| {
                                let open_click = open_base.clone();
                                let remove_click = remove_base.clone();
                                let book_id_open = book.book_id.clone();
                                let title_open = book.title.clone();
                                let book_id_remove = book.book_id.clone();
                                let name_text = if book.title.trim().is_empty() {
                                    format!("书号 {}", book.book_id)
                                } else {
                                    book.title.trim().to_string()
                                };
                                let name_attr = name_text.clone();
                                let open_label = format!("打开：{name_text}");
                                let remove_label = format!("从我的藏书移除：{name_text}");
                                let chapter_text = if book.chapter_count > 0 {
                                    format!("{} 章", book.chapter_count)
                                } else {
                                    String::new()
                                };
                                let author = book.author.trim().to_string();
                                view! {
                                    <div class="yz-td-shelf-row">
                                        <div class="yz-td-shelf-info">
                                            <span class="yz-td-shelf-name" title=name_attr>{name_text}</span>
                                            <span class="yz-td-shelf-meta">
                                                {(!author.is_empty()).then(|| {
                                                    view! { <span class="yz-td-shelf-author">{author.clone()}</span> }
                                                })}
                                                {(!chapter_text.is_empty()).then(|| {
                                                    view! { <span class="yz-td-shelf-count mc-num">{chapter_text.clone()}</span> }
                                                })}
                                            </span>
                                        </div>
                                        <div class="yz-td-shelf-actions">
                                            <button
                                                type="button"
                                                class="yz-td-btn yz-td-btn-ghost yz-td-shelf-btn"
                                                aria-label=open_label
                                                on:click=move |_| open_click(book_id_open.clone(), title_open.clone())
                                            >
                                                "打开"
                                            </button>
                                            <button
                                                type="button"
                                                class="yz-td-btn yz-td-btn-ghost yz-td-shelf-btn"
                                                aria-label=remove_label
                                                on:click=move |_| remove_click(book_id_remove.clone())
                                            >
                                                "移除"
                                            </button>
                                        </div>
                                    </div>
                                }
                            })
                            .collect_view()}
                    </div>
                </section>
            }
                .into_any(),
        )
    };

    view! {
        <div class="yz-td h-full min-h-0">
            <div class="nm-panel-head">
                <Icon name="download" size=14 class="text-muted-foreground"/>
                <span class="nm-panel-title">"番茄藏书"</span>
                <span class="nm-panel-hint">"分享文案 / 链接 / 书号 · 存入参考书后可拆书"</span>
            </div>

            <div class="yz-td-scroll">
                <div class="yz-td-inner">
                    <div class="yz-td-disclaimer" role="note">
                        <span class="yz-td-disclaimer-label">"版权提示"</span>
                        <span>
                            "仅供个人学习研究使用，请勿传播或用于商业用途，请支持正版。"
                        </span>
                    </div>

                    {move || shelf_section()}

                    <section class="yz-td-card">
                        <label class="yz-td-label" for="yz-td-input">
                            "番茄小说分享文案 / 链接 / 书号"
                        </label>
                        <textarea
                            id="yz-td-input"
                            class="yz-td-textarea"
                            rows="3"
                            maxlength="2048"
                            placeholder="粘贴番茄小说 App 的分享文案、短链、PC 链接，或直接输入纯数字书号"
                            prop:value=move || input.get()
                            on:input=move |ev| {
                                input.set(event_target_value(&ev));
                                parse_error.set(None);
                            }
                            on:keydown=move |ev| {
                                if (ev.ctrl_key() || ev.meta_key()) && ev.key() == "Enter" {
                                    ev.prevent_default();
                                    parse_for_key();
                                }
                            }
                            disabled=move || parsing.get() || busy()
                        ></textarea>
                        <div class="yz-td-input-row">
                            <span class="yz-td-input-hint">
                                "支持分享文案、短链、PC 链接与纯数字书号（Ctrl/⌘ + Enter 解析）"
                            </span>
                            <button
                                type="button"
                                class="yz-td-btn yz-td-btn-primary"
                                disabled=move || parsing.get() || busy()
                                on:click=move |_| parse_for_click()
                            >
                                {move || if parsing.get() { "解析中…" } else { "解析" }}
                            </button>
                        </div>
                        {move || {
                            parsing.get().then(|| {
                                view! {
                                    <div class="yz-td-parse-status" role="status">
                                        <span class="yz-td-spin" aria-hidden="true"></span>
                                        <span>"正在解析…"</span>
                                    </div>
                                }
                            })
                        }}
                    </section>

                    {move || {
                        parse_error.get().map(|message| {
                            view! {
                                <div class="yz-td-banner yz-td-banner-error" role="alert">
                                    {message}
                                </div>
                            }
                        })
                    }}

                    {move || book_card()}

                    {move || range_section()}

                    {move || stage_panel()}
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_range_full_book_ignores_bounds() {
        assert_eq!(parse_range(true, "", "", 0), Ok(None));
        assert_eq!(parse_range(true, "abc", "", 100), Ok(None));
    }

    #[test]
    fn parse_range_accepts_closed_interval() {
        assert_eq!(parse_range(false, " 1 ", "3", 100), Ok(Some((1, 3))));
        assert_eq!(parse_range(false, "3", "3", 3), Ok(Some((3, 3))));
    }

    #[test]
    fn parse_range_rejects_bad_input() {
        assert!(parse_range(false, "", "3", 100).is_err());
        assert!(parse_range(false, "0", "3", 100).is_err());
        assert!(parse_range(false, "5", "3", 100).is_err());
        assert!(parse_range(false, "1", "101", 100).is_err());
        // 章节数未知（0）时交给后端校验，前端不拦。
        assert_eq!(parse_range(false, "1", "999", 0), Ok(Some((1, 999))));
    }

    #[test]
    fn format_word_count_handles_units() {
        assert_eq!(format_word_count(0), "");
        assert_eq!(format_word_count(850), "850 字");
        assert_eq!(format_word_count(10_000), "1 万字");
        assert_eq!(format_word_count(123_456), "12.3 万字");
    }

    #[test]
    fn truncate_chars_respects_char_boundaries() {
        assert_eq!(truncate_chars("一二三四", 2), "一二…");
        assert_eq!(truncate_chars("一二", 2), "一二");
    }

    #[test]
    fn friendly_code_maps_key_errors() {
        assert_eq!(friendly_code("CAPTCHA_REQUIRED", "boom"), "触发平台风控验证，请稍后重试");
        assert_eq!(
            friendly_code("BUSY", "job running"),
            "已有番茄藏书下载任务在进行，请稍后再试"
        );
        assert_eq!(friendly_code("INVALID_RANGE", "范围非法"), "范围非法");
        assert_eq!(friendly_code("UNKNOWN_X", ""), "操作失败（UNKNOWN_X）");
    }

    #[test]
    fn upstream_error_keeps_paywall_or_empty_reason() {
        assert_eq!(
            friendly_code("UPSTREAM_ERROR", "该章为付费/会员章节，暂无法预览"),
            "该章为付费/会员章节，暂无法预览"
        );
        assert_eq!(
            friendly_code("UPSTREAM_ERROR", "正文为空"),
            "正文为空"
        );
        assert_eq!(
            friendly_code("UPSTREAM_ERROR", "HTTP 500"),
            "番茄接口异常：HTTP 500"
        );
        assert_eq!(friendly_code("UPSTREAM_ERROR", ""), "番茄接口异常，请稍后重试");
        assert_eq!(
            friendly_code("UPSTREAM_TIMEOUT", "timeout"),
            "番茄接口超时，请稍后重试"
        );
        assert_eq!(
            friendly_code("SERVICE_UNAVAILABLE", ""),
            "番茄藏书服务暂不可用，请稍后重试"
        );
        let not_found = ApiError {
            status: 404,
            code: "NOT_FOUND".into(),
            message: String::new(),
        };
        assert_eq!(
            friendly_error(&not_found),
            "番茄藏书服务暂不可用，请稍后重试"
        );
        let unavailable = ApiError {
            status: 503,
            code: "SERVICE_UNAVAILABLE".into(),
            message: String::new(),
        };
        assert_eq!(
            friendly_error(&unavailable),
            "番茄藏书服务暂不可用，请稍后重试"
        );
    }
}

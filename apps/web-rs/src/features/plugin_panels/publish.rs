//! 发布中心（React `apps/plugins/manual/publish/web/PublishPanel.tsx` 的移植）。
//!
//! 数据全部经插件 REST 路由 `/api/plugins/publish/*`：
//! - `GET  /platforms` 平台清单 + 默认平台/后台地址配置
//! - `GET  /preview`   章节预检（`{data: ...}`）
//! - `POST /package`   生成发布包（书信息 / 清单 / 整本正文）
//! - `GET/POST/DELETE /records` 发布记录
//!
//! 这里**没有伪造任何发布行为**：与 React 版一样，只生成可粘贴的发布包，
//! 并记录「已发布」进度；真正的上架动作由用户在平台作者后台完成。

use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};

use crate::components::{push_toast, EmptyState, Icon, Spinner, ToastKind};
use crate::services::ApiError;

use super::plugin_request;

// ============================================================
// 数据合同（与 apps/plugins/manual/publish/web/api.ts 对齐）
// ============================================================

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PlatformInfo {
    id: String,
    label: String,
    console_url: String,
    notes: String,
    requires_volume: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PublishConfig {
    default_platform: Option<String>,
    pen_name_override: Option<String>,
    console_urls: Option<HashMap<String, String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct PlatformsResponse {
    #[serde(default)]
    platforms: Vec<PlatformInfo>,
    #[serde(default)]
    config: PublishConfig,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PreviewProject {
    id: String,
    name: String,
    pen_name: Option<String>,
    description: Option<String>,
    genre: Option<String>,
    current_word_count: i64,
    target_word_count: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PreviewChapter {
    id: String,
    order: i64,
    title: String,
    label: Option<String>,
    status: String,
    word_count: i64,
    text: String,
    char_count: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PreviewIssue {
    level: String,
    code: String,
    message: String,
    chapter_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PreviewStats {
    chapter_count: i64,
    total_chars: i64,
    volumes: Vec<String>,
    error_count: i64,
    warn_count: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PreviewData {
    project: Option<PreviewProject>,
    chapters: Vec<PreviewChapter>,
    issues: Vec<PreviewIssue>,
    stats: PreviewStats,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackagePlatform {
    id: String,
    label: String,
    console_url: String,
    notes: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackageChapter {
    id: String,
    order: i64,
    title: String,
    label: Option<String>,
    char_count: i64,
    text: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackageStats {
    chapter_count: i64,
    total_chars: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackageData {
    platform: PackagePlatform,
    book_info: String,
    checklist: String,
    chapters: Vec<PackageChapter>,
    full_text: String,
    stats: PackageStats,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RecordChapter {
    id: String,
    order: i64,
    title: String,
    platform_chapter_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PublishRecord {
    id: String,
    at: f64,
    platform: String,
    platform_book_id: Option<String>,
    note: Option<String>,
    chapters: Vec<RecordChapter>,
}

// ============================================================
// 网络
// ============================================================

async fn fetch_platforms(pid: &str) -> Result<PlatformsResponse, ApiError> {
    plugin_request("GET", "/api/plugins/publish/platforms", pid, None).await
}

async fn fetch_preview(pid: &str) -> Result<PreviewData, ApiError> {
    plugin_request("GET", "/api/plugins/publish/preview", pid, None).await
}

async fn fetch_records(pid: &str) -> Result<Vec<PublishRecord>, ApiError> {
    plugin_request("GET", "/api/plugins/publish/records", pid, None).await
}

async fn load_publish_data(
    pid: String,
    platforms: RwSignal<Vec<PlatformInfo>>,
    platform_id: RwSignal<String>,
    preview: RwSignal<Option<PreviewData>>,
    selected: RwSignal<HashSet<String>>,
    records: RwSignal<Vec<PublishRecord>>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) {
    loading.set(true);
    error.set(None);
    let mut messages: Vec<String> = Vec::new();

    match fetch_platforms(&pid).await {
        Ok(response) => {
            let default = response.config.default_platform.unwrap_or_default();
            let list = response.platforms;
            platforms.set(list.clone());
            platform_id.update(move |current| {
                let valid = !current.is_empty() && list.iter().any(|p| p.id == *current);
                if !valid {
                    *current = if !default.is_empty() {
                        default.clone()
                    } else if list.iter().any(|p| p.id == "qidian") {
                        "qidian".to_string()
                    } else {
                        list.first().map(|p| p.id.clone()).unwrap_or_default()
                    };
                }
            });
        }
        Err(err) => messages.push(format!("平台列表：{}", err.message)),
    }

    match fetch_preview(&pid).await {
        Ok(data) => {
            selected.set(
                data.chapters
                    .iter()
                    .filter(|ch| ch.status != "archived" && ch.char_count > 0)
                    .map(|ch| ch.id.clone())
                    .collect(),
            );
            preview.set(Some(data));
        }
        Err(err) => messages.push(format!("章节预览：{}", err.message)),
    }

    match fetch_records(&pid).await {
        Ok(list) => records.set(list),
        Err(err) => messages.push(format!("发布记录：{}", err.message)),
    }

    if !messages.is_empty() {
        error.set(Some(messages.join("；")));
    }
    loading.set(false);
}

fn start_load(
    pid: StoredValue<String>,
    platforms: RwSignal<Vec<PlatformInfo>>,
    platform_id: RwSignal<String>,
    preview: RwSignal<Option<PreviewData>>,
    selected: RwSignal<HashSet<String>>,
    records: RwSignal<Vec<PublishRecord>>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
) {
    let pid_v = pid.get_value();
    if pid_v.trim().is_empty() {
        error.set(Some("缺少项目 id".into()));
        return;
    }
    spawn_local(load_publish_data(
        pid_v, platforms, platform_id, preview, selected, records, loading, error,
    ));
}

async fn do_build_package(
    pid: String,
    platform: String,
    chapter_ids: Vec<String>,
    building: RwSignal<bool>,
    package: RwSignal<Option<PackageData>>,
    error: RwSignal<Option<String>>,
) {
    building.set(true);
    error.set(None);
    let body = json!({ "platform": platform, "chapterIds": chapter_ids });
    match plugin_request::<PackageData>(
        "POST",
        "/api/plugins/publish/package",
        &pid,
        Some(&body),
    )
    .await
    {
        Ok(data) => {
            push_toast(
                ToastKind::Success,
                format!(
                    "已生成发布包：{} 章 / {} 字",
                    data.stats.chapter_count, data.stats.total_chars
                ),
            );
            package.set(Some(data));
        }
        Err(err) => {
            let message = format!("生成发布包失败：{}", err.message);
            error.set(Some(message.clone()));
            push_toast(ToastKind::Error, message);
        }
    }
    building.set(false);
}

async fn do_mark_published(
    pid: String,
    platform: String,
    chapter_ids: Vec<String>,
    note_text: String,
    note: RwSignal<String>,
    records: RwSignal<Vec<PublishRecord>>,
    error: RwSignal<Option<String>>,
) {
    let mut body = json!({ "platform": platform, "chapterIds": chapter_ids });
    let note_text = note_text.trim().to_string();
    if !note_text.is_empty() {
        body["note"] = Value::String(note_text);
    }
    match plugin_request::<PublishRecord>(
        "POST",
        "/api/plugins/publish/records",
        &pid,
        Some(&body),
    )
    .await
    {
        Ok(_) => {
            note.set(String::new());
            match fetch_records(&pid).await {
                Ok(list) => records.set(list),
                Err(err) => error.set(Some(format!("刷新发布记录失败：{}", err.message))),
            }
            push_toast(ToastKind::Success, "已记录发布进度");
        }
        Err(err) => {
            let message = format!("记录发布失败：{}", err.message);
            error.set(Some(message.clone()));
            push_toast(ToastKind::Error, message);
        }
    }
}

async fn do_delete_record(
    pid: String,
    record_id: String,
    records: RwSignal<Vec<PublishRecord>>,
    error: RwSignal<Option<String>>,
) {
    let path = format!("/api/plugins/publish/records/{record_id}");
    match plugin_request::<Value>("DELETE", &path, &pid, None).await {
        Ok(_) => {
            match fetch_records(&pid).await {
                Ok(list) => records.set(list),
                Err(err) => error.set(Some(format!("刷新发布记录失败：{}", err.message))),
            }
            push_toast(ToastKind::Success, "已删除记录");
        }
        Err(err) => {
            let message = format!("删除记录失败：{}", err.message);
            error.set(Some(message.clone()));
            push_toast(ToastKind::Error, message);
        }
    }
}

// ============================================================
// 浏览器工具：剪贴板 / 打开后台 / 时间
// ============================================================

fn copy_with_toast(text: String, label: &'static str) {
    spawn_local(async move {
        match copy_text(&text).await {
            Ok(()) => push_toast(ToastKind::Success, label),
            Err(err) => push_toast(ToastKind::Error, format!("复制失败：{err}")),
        }
    });
}

async fn copy_text(text: &str) -> Result<(), String> {
    if let Some(window) = web_sys::window() {
        let navigator = window.navigator();
        if let Ok(clipboard) = js_sys::Reflect::get(&navigator, &JsValue::from_str("clipboard")) {
            if !clipboard.is_undefined() && !clipboard.is_null() {
                if let Ok(write) =
                    js_sys::Reflect::get(&clipboard, &JsValue::from_str("writeText"))
                {
                    if let Some(write) = write.dyn_ref::<js_sys::Function>() {
                        if let Ok(promise) = write.call1(&clipboard, &JsValue::from_str(text)) {
                            if let Ok(promise) = promise.dyn_into::<js_sys::Promise>() {
                                if JsFuture::from(promise).await.is_ok() {
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    fallback_copy(text)
}

/// 剪贴板 API 在非安全上下文/无权限时不可用，退回 `document.execCommand('copy')`。
fn fallback_copy(text: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or("缺少 window")?;
    let document = window.document().ok_or("缺少 document")?;
    let area = document
        .create_element("textarea")
        .map_err(|_| "创建 textarea 失败".to_string())?;
    let area = area
        .dyn_into::<web_sys::HtmlTextAreaElement>()
        .map_err(|_| "textarea 类型错误".to_string())?;
    area.set_value(text);
    let _ = area.set_attribute(
        "style",
        "position:fixed;left:-9999px;top:0;opacity:0;pointer-events:none;",
    );
    let body = document
        .query_selector("body")
        .ok()
        .flatten()
        .ok_or("缺少 body")?;
    let _ = body.append_child(&area);
    area.select();
    let copied = js_sys::Reflect::get(&document, &JsValue::from_str("execCommand"))
        .ok()
        .and_then(|func| func.dyn_into::<js_sys::Function>().ok())
        .and_then(|func| {
            func.call2(&document, &JsValue::from_str("copy"), &JsValue::FALSE)
                .ok()
        })
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let _ = body.remove_child(&area);
    if copied {
        Ok(())
    } else {
        Err("浏览器拒绝了剪贴板写入".into())
    }
}

fn open_console(url: String) {
    if url.trim().is_empty() {
        push_toast(
            ToastKind::Info,
            "这个平台还没有作者后台地址，可在发布设置里补充",
        );
        return;
    }
    if let Some(window) = web_sys::window() {
        if let Err(err) =
            window.open_with_url_and_target_and_features(&url, "_blank", "noopener,noreferrer")
        {
            push_toast(ToastKind::Error, format!("打开作者后台失败：{:?}", err));
        }
    }
}

fn format_time(ms: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(ms));
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes()
    )
}

fn status_label(status: &str) -> &'static str {
    match status {
        "draft" => "草稿",
        "revised" => "修订",
        "final" => "定稿",
        "archived" => "归档",
        _ => "未标注",
    }
}

fn status_badge_class(status: &str) -> &'static str {
    match status {
        "final" => "rounded border border-emerald-500/40 px-1.5 py-0.5 text-[10px] text-emerald-500",
        "archived" => {
            "rounded border border-border px-1.5 py-0.5 text-[10px] text-muted-foreground"
        }
        _ => "rounded border border-amber-500/40 px-1.5 py-0.5 text-[10px] text-amber-500",
    }
}

// ============================================================
// 面板
// ============================================================

#[component]
pub fn PublishPanel(project_id: String) -> impl IntoView {
    let pid = StoredValue::new(project_id);
    let platforms = RwSignal::new(Vec::<PlatformInfo>::new());
    let platform_id = RwSignal::new(String::new());
    let preview = RwSignal::new(None::<PreviewData>);
    let selected = RwSignal::new(HashSet::<String>::new());
    let records = RwSignal::new(Vec::<PublishRecord>::new());
    let package = RwSignal::new(None::<PackageData>);
    let note = RwSignal::new(String::new());
    let loading = RwSignal::new(false);
    let building = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    start_load(
        pid, platforms, platform_id, preview, selected, records, loading, error,
    );

    let project_name = Signal::derive(move || {
        preview
            .get()
            .and_then(|data| data.project)
            .map(|project| project.name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "未命名作品".to_string())
    });

    let refresh_click = move |_| {
        start_load(
            pid, platforms, platform_id, preview, selected, records, loading, error,
        );
    };

    let open_console_click = move |_| {
        let active = platform_id.get_untracked();
        let url = platforms
            .get_untracked()
            .into_iter()
            .find(|platform| platform.id == active)
            .map(|platform| platform.console_url)
            .unwrap_or_default();
        open_console(url);
    };

    let build_click = move |_| {
        let platform = platform_id.get_untracked();
        let ids: Vec<String> = selected.get_untracked().into_iter().collect();
        if platform.is_empty() {
            push_toast(ToastKind::Info, "请先选择发布平台");
            return;
        }
        if ids.is_empty() {
            push_toast(ToastKind::Info, "请先选择要发布的章节");
            return;
        }
        spawn_local(do_build_package(
            pid.get_value(),
            platform,
            ids,
            building,
            package,
            error,
        ));
    };

    let mark_click = move |_| {
        let platform = platform_id.get_untracked();
        let ids: Vec<String> = selected.get_untracked().into_iter().collect();
        if platform.is_empty() {
            push_toast(ToastKind::Info, "请先选择发布平台");
            return;
        }
        if ids.is_empty() {
            push_toast(ToastKind::Info, "请先选择要标记的章节");
            return;
        }
        spawn_local(do_mark_published(
            pid.get_value(),
            platform,
            ids,
            note.get_untracked(),
            note,
            records,
            error,
        ));
    };

    view! {
        <div class="mc-modal mc-scrollbar flex h-full flex-col gap-3 overflow-y-auto p-4">
            <header class="flex flex-wrap items-center gap-2">
                <h2 class="mc-title flex items-center gap-2">
                    <Icon name="send" size=18/>
                    "发布中心"
                </h2>
                <span class="text-xs text-muted-foreground">{move || project_name.get()}</span>
                <div class="ml-auto flex items-center gap-2">
                    <select
                        class="mc-hotbar-btn px-2 py-1 text-xs"
                        prop:value=move || platform_id.get()
                        on:change=move |ev| {
                            platform_id.set(event_target_value(&ev));
                            package.set(None);
                        }
                    >
                        {move || platforms.get().into_iter().map(|platform| {
                            view! { <option value=platform.id.clone()>{platform.label.clone()}</option> }
                        }).collect_view()}
                    </select>
                    <button
                        type="button"
                        class="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
                        on:click=refresh_click
                        disabled=move || loading.get()
                    >
                        <Icon name="activity" size=13/>
                        "刷新"
                    </button>
                    <button
                        type="button"
                        class="mc-hotbar-btn flex items-center gap-1 px-2 py-1 text-xs"
                        on:click=open_console_click
                    >
                        <Icon name="send" size=13/>
                        "作者后台"
                    </button>
                </div>
            </header>

            <Show when=move || error.get().is_some()>
                <div class="rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            {move || {
                if loading.get() && preview.get().is_none() {
                    view! { <Spinner/> }.into_any()
                } else if preview.get().is_none() {
                    view! {
                        <EmptyState
                            title="还没有章节数据".to_string()
                            hint="点击右上角「刷新」重试，或先在创作台创建章节。".to_string()
                        />
                    }
                    .into_any()
                } else {
                    view! {
                        <div class="flex flex-col gap-3">
                            {stats_section(preview)}
                            {issues_section(preview)}
                            {platforms_section(platforms, records, platform_id)}
                            {chapters_section(preview, selected, package)}

                            <div class="flex flex-wrap items-center gap-2">
                                <button
                                    type="button"
                                    class="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
                                    disabled=move || building.get() || selected.get().is_empty()
                                    on:click=build_click
                                >
                                    <Icon name="book-open-text" size=13/>
                                    {move || if building.get() { "生成中…" } else { "生成发布包" }}
                                </button>
                                <button
                                    type="button"
                                    class="mc-hotbar-btn flex items-center gap-1 px-3 py-1.5 text-xs disabled:opacity-50"
                                    disabled=move || selected.get().is_empty()
                                    on:click=mark_click
                                >
                                    <Icon name="shield-check" size=13/>
                                    "标记已发布"
                                </button>
                                <input
                                    class="mc-hotbar-btn min-w-40 flex-1 px-2 py-1.5 text-xs"
                                    placeholder="发布备注（可选，如平台书号）"
                                    prop:value=move || note.get()
                                    on:input=move |ev| note.set(event_target_value(&ev))
                                />
                            </div>

                            {package_section(package)}
                            {records_section(pid, records, platforms, error)}
                        </div>
                    }
                    .into_any()
                }
            }}
        </div>
    }
}

fn stats_section(preview: RwSignal<Option<PreviewData>>) -> AnyView {
    let stats = Signal::derive(move || preview.get().map(|data| data.stats).unwrap_or_default());
    view! {
        <div class="grid grid-cols-4 gap-2 text-center">
            <div class="rounded border border-border/60 px-2 py-1.5">
                <div class="text-[10px] text-muted-foreground">"章节"</div>
                <div class="text-sm font-medium">{move || stats.get().chapter_count.to_string()}</div>
            </div>
            <div class="rounded border border-border/60 px-2 py-1.5">
                <div class="text-[10px] text-muted-foreground">"总字数"</div>
                <div class="text-sm font-medium">{move || stats.get().total_chars.to_string()}</div>
            </div>
            <div class="rounded border border-border/60 px-2 py-1.5">
                <div class="text-[10px] text-muted-foreground">"错误"</div>
                <div class="text-sm font-medium">{move || stats.get().error_count.to_string()}</div>
            </div>
            <div class="rounded border border-border/60 px-2 py-1.5">
                <div class="text-[10px] text-muted-foreground">"提醒"</div>
                <div class="text-sm font-medium">{move || stats.get().warn_count.to_string()}</div>
            </div>
        </div>
    }
    .into_any()
}

fn issues_section(preview: RwSignal<Option<PreviewData>>) -> AnyView {
    let issues = Signal::derive(move || preview.get().map(|data| data.issues).unwrap_or_default());
    view! {
        <Show when=move || !issues.get().is_empty()>
            <div class="rounded border border-border/60 p-2">
                <div class="mb-1 flex items-center gap-1 text-xs font-medium">
                    <Icon name="shield-check" size=13/>
                    "预检"
                </div>
                <ul class="space-y-1">
                    {move || issues.get().into_iter().map(|issue| {
                        let class = if issue.level == "error" {
                            "flex items-start gap-2 text-xs text-destructive"
                        } else {
                            "flex items-start gap-2 text-xs text-amber-500"
                        };
                        view! {
                            <li class=class>
                                <Icon name="shield-check" size=13/>
                                <span>{issue.message}</span>
                            </li>
                        }
                    }).collect_view()}
                </ul>
            </div>
        </Show>
    }
    .into_any()
}

fn platforms_section(
    platforms: RwSignal<Vec<PlatformInfo>>,
    records: RwSignal<Vec<PublishRecord>>,
    platform_id: RwSignal<String>,
) -> AnyView {
    view! {
        <div class="rounded border border-border/60">
            <div class="border-b border-border/60 px-2 py-1.5 text-xs font-medium">"平台与发布状态"</div>
            <div class="mc-scrollbar max-h-56 overflow-y-auto">
                {move || {
                    let active = platform_id.get();
                    let list = platforms.get();
                    let record_list = records.get();
                    if list.is_empty() {
                        return view! {
                            <div class="px-3 py-4 text-center text-xs text-muted-foreground">
                                "没有可用的平台配置"
                            </div>
                        }.into_any();
                    }
                    list.into_iter().map(|platform| {
                        let is_active = platform.id == active;
                        let id_select = platform.id.clone();
                        let label = platform.label.clone();
                        let console = platform.console_url.clone();
                        let latest = record_list.iter().find(|record| record.platform == platform.id);
                        let status = match latest {
                            Some(record) => format!(
                                "最近发布 {} · {} 章",
                                format_time(record.at),
                                record.chapters.len()
                            ),
                            None => "尚未发布".to_string(),
                        };
                        let note = platform.notes.clone();
                        let note_title = note.clone();
                        let requires_volume = platform.requires_volume;
                        view! {
                            <div class="flex flex-wrap items-center gap-2 border-b border-border/40 px-2 py-1.5 text-xs last:border-b-0">
                                <button
                                    type="button"
                                    class=if is_active {
                                        "mc-hotbar-btn px-2 py-0.5 text-xs border border-primary/50 text-primary"
                                    } else {
                                        "mc-hotbar-btn px-2 py-0.5 text-xs text-muted-foreground"
                                    }
                                    on:click=move |_| platform_id.set(id_select.clone())
                                >
                                    {label}
                                </button>
                                {if requires_volume {
                                    view! {
                                        <span class="rounded border border-amber-500/40 px-1.5 py-0.5 text-[10px] text-amber-500">
                                            "需分卷"
                                        </span>
                                    }.into_any()
                                } else {
                                    view! {}.into_any()
                                }}
                                <span class="text-muted-foreground">{status}</span>
                                <span class="ml-auto max-w-64 truncate text-muted-foreground" title=note_title>
                                    {note}
                                </span>
                                <button
                                    type="button"
                                    class="mc-hotbar-btn flex items-center gap-1 px-2 py-0.5 text-xs"
                                    on:click=move |_| open_console(console.clone())
                                >
                                    <Icon name="send" size=12/>
                                    "作者后台"
                                </button>
                            </div>
                        }
                    }).collect_view().into_any()
                }}
            </div>
        </div>
    }
    .into_any()
}

fn chapters_section(
    preview: RwSignal<Option<PreviewData>>,
    selected: RwSignal<HashSet<String>>,
    package: RwSignal<Option<PackageData>>,
) -> AnyView {
    let chapters = Signal::derive(move || {
        preview
            .get()
            .map(|data| data.chapters)
            .unwrap_or_default()
    });
    let selected_chars = Signal::derive(move || {
        let chosen = selected.get();
        chapters
            .get()
            .iter()
            .filter(|chapter| chosen.contains(&chapter.id))
            .map(|chapter| chapter.char_count)
            .sum::<i64>()
    });
    let selected_count = Signal::derive(move || selected.get().len());

    view! {
        <div class="rounded border border-border/60">
            <div class="flex items-center gap-2 border-b border-border/60 px-2 py-1.5 text-xs">
                <Icon name="book-open-text" size=13/>
                "章节"
                <span class="text-muted-foreground">
                    {move || format!("已选 {} 章 / {} 字", selected_count.get(), selected_chars.get())}
                </span>
                <button
                    type="button"
                    class="ml-auto text-xs text-muted-foreground hover:text-foreground"
                    on:click=move |_| {
                        let all = chapters
                            .get_untracked()
                            .into_iter()
                            .filter(|chapter| chapter.status != "archived")
                            .map(|chapter| chapter.id)
                            .collect();
                        selected.set(all);
                        package.set(None);
                    }
                >
                    "全选"
                </button>
                <button
                    type="button"
                    class="text-xs text-muted-foreground hover:text-foreground"
                    on:click=move |_| {
                        selected.set(HashSet::new());
                        package.set(None);
                    }
                >
                    "清空"
                </button>
            </div>
            <div class="mc-scrollbar max-h-64 overflow-y-auto">
                {move || chapters.get().into_iter().map(|chapter| {
                    chapter_row(chapter, selected, package)
                }).collect_view()}
                {move || if chapters.get().is_empty() {
                    view! {
                        <div class="px-3 py-6 text-center text-xs text-muted-foreground">
                            "还没有章节"
                        </div>
                    }.into_any()
                } else {
                    view! {}.into_any()
                }}
            </div>
        </div>
    }
    .into_any()
}

fn chapter_row(
    chapter: PreviewChapter,
    selected: RwSignal<HashSet<String>>,
    package: RwSignal<Option<PackageData>>,
) -> AnyView {
    let id_check = chapter.id.clone();
    let id_change = chapter.id.clone();
    let order = chapter.order;
    let title = chapter.title.clone();
    let label = chapter.label.clone().unwrap_or_default();
    let status = chapter.status.clone();
    let status_text = status_label(&status);
    let badge_class = status_badge_class(&status);
    let archived = status == "archived";
    let char_count = chapter.char_count;
    let copy_text_value = format!("{}\n\n{}", chapter.title, chapter.text);

    view! {
        <div class="flex items-center gap-2 border-b border-border/40 px-2 py-1.5 text-xs last:border-b-0">
            <input
                type="checkbox"
                prop:checked=move || selected.get().contains(&id_check)
                disabled=archived
                on:change=move |_| {
                    selected.update(|set| {
                        if !set.remove(&id_change) {
                            set.insert(id_change.clone());
                        }
                    });
                    package.set(None);
                }
            />
            <span class="w-12 shrink-0 text-muted-foreground">{format!("#{order}")}</span>
            <span class="min-w-0 flex-1 truncate">
                {if label.is_empty() {
                    view! {}.into_any()
                } else {
                    view! {
                        <span class="mr-1 text-[10px] text-muted-foreground">
                            {format!("[{label}]")}
                        </span>
                    }.into_any()
                }}
                {title}
            </span>
            <span class=badge_class>{status_text}</span>
            <span class="w-14 shrink-0 text-right text-muted-foreground">
                {format!("{char_count} 字")}
            </span>
            <button
                type="button"
                class="text-muted-foreground hover:text-foreground"
                title="复制本章"
                on:click=move |_| copy_with_toast(copy_text_value.clone(), "已复制本章")
            >
                <Icon name="book-open" size=13/>
            </button>
        </div>
    }
    .into_any()
}

fn package_section(package: RwSignal<Option<PackageData>>) -> AnyView {
    view! {
        <Show when=move || package.get().is_some()>
            {move || {
                package
                    .get()
                    .map(package_card)
                    .unwrap_or_else(|| view! {}.into_any())
            }}
        </Show>
    }
    .into_any()
}

fn package_card(package: PackageData) -> AnyView {
    let PackageData {
        platform,
        book_info,
        checklist,
        chapters,
        full_text,
        stats,
    } = package;
    let title = format!("{} 发布包", platform.label);
    let summary = format!("{} 章 / {} 字", stats.chapter_count, stats.total_chars);

    view! {
        <div class="rounded border border-border/60 p-2">
            <div class="mb-2 flex flex-wrap items-center gap-2 text-xs">
                <span class="font-medium">{title}</span>
                <span class="text-muted-foreground">{summary}</span>
                <div class="ml-auto flex flex-wrap gap-2">
                    <button
                        type="button"
                        class="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                        on:click=move |_| copy_with_toast(book_info.clone(), "已复制发布信息")
                    >
                        <Icon name="book-open" size=12/>
                        "发布信息"
                    </button>
                    <button
                        type="button"
                        class="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                        on:click=move |_| copy_with_toast(checklist.clone(), "已复制发布清单")
                    >
                        <Icon name="clipboard-list" size=12/>
                        "清单"
                    </button>
                    <button
                        type="button"
                        class="mc-hotbar-btn flex items-center gap-1 px-2 py-1"
                        on:click=move |_| copy_with_toast(full_text.clone(), "已复制整本正文")
                    >
                        <Icon name="book-open-text" size=12/>
                        "整本"
                    </button>
                </div>
            </div>
            <div class="mc-scrollbar max-h-48 space-y-1 overflow-y-auto">
                {chapters.into_iter().map(|chapter| {
                    let order = chapter.order;
                    let title = chapter.title.clone();
                    let char_count = chapter.char_count;
                    let text = format!("{}\n\n{}", chapter.title, chapter.text);
                    view! {
                        <div class="flex items-center gap-2 text-xs">
                            <span class="w-12 shrink-0 text-muted-foreground">
                                {format!("#{order}")}
                            </span>
                            <span class="min-w-0 flex-1 truncate">{title}</span>
                            <span class="text-muted-foreground">{format!("{char_count} 字")}</span>
                            <button
                                type="button"
                                class="text-muted-foreground hover:text-foreground"
                                on:click=move |_| copy_with_toast(text.clone(), "已复制本章")
                            >
                                <Icon name="book-open" size=12/>
                            </button>
                        </div>
                    }
                }).collect_view()}
            </div>
            <p class="mt-2 text-[11px] text-muted-foreground">{platform.notes}</p>
        </div>
    }
    .into_any()
}

fn records_section(
    pid: StoredValue<String>,
    records: RwSignal<Vec<PublishRecord>>,
    platforms: RwSignal<Vec<PlatformInfo>>,
    error: RwSignal<Option<String>>,
) -> AnyView {
    view! {
        <div class="rounded border border-border/60">
            <div class="border-b border-border/60 px-2 py-1.5 text-xs font-medium">"发布记录"</div>
            <div class="mc-scrollbar max-h-40 overflow-y-auto">
                {move || {
                    let list = records.get();
                    if list.is_empty() {
                        return view! {
                            <div class="px-3 py-4 text-center text-xs text-muted-foreground">
                                "还没有发布记录"
                            </div>
                        }.into_any();
                    }
                    list.into_iter().map(|record| {
                        let platform_label = platforms
                            .get()
                            .into_iter()
                            .find(|platform| platform.id == record.platform)
                            .map(|platform| platform.label)
                            .unwrap_or_else(|| record.platform.clone());
                        let when = format_time(record.at);
                        let chapter_summary = if record.chapters.is_empty() {
                            format!("{} 章", record.chapters.len())
                        } else {
                            format!(
                                "{} 章：{}",
                                record.chapters.len(),
                                record
                                    .chapters
                                    .iter()
                                    .map(|chapter| chapter.title.clone())
                                    .collect::<Vec<_>>()
                                    .join("、")
                            )
                        };
                        let note = record.note.clone().unwrap_or_default();
                        let record_id = record.id.clone();
                        let pid_value = pid.get_value();
                        view! {
                            <div class="flex items-center gap-2 border-b border-border/40 px-2 py-1.5 text-xs last:border-b-0">
                                <span class="w-28 shrink-0 text-muted-foreground">{when}</span>
                                <span class="w-24 shrink-0 truncate">{platform_label}</span>
                                <span class="min-w-0 flex-1 truncate">{chapter_summary}</span>
                                {if note.is_empty() {
                                    view! {}.into_any()
                                } else {
                                    view! {
                                        <span class="max-w-32 truncate text-muted-foreground">{note}</span>
                                    }.into_any()
                                }}
                                <button
                                    type="button"
                                    class="text-muted-foreground hover:text-destructive"
                                    title="删除记录"
                                    on:click=move |_| {
                                        spawn_local(do_delete_record(
                                            pid_value.clone(),
                                            record_id.clone(),
                                            records,
                                            error,
                                        ));
                                    }
                                >
                                    <Icon name="trash-2" size=12/>
                                </button>
                            </div>
                        }
                    }).collect_view().into_any()
                }}
            </div>
        </div>
    }
    .into_any()
}

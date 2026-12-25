//! 参考书面板：列表 / 创建 / 上传 / 编辑 / 删除。
//!
//! 对照阅读界面由 editor 模块负责；这里管理参考书元数据与正文。
//! 上传入口对齐旧版 React 参考书阅读器：`.txt` / `.md`、最大 10MB、支持拖拽，
//! 标题默认取文件名，并按「第X章 / Chapter N / 序章 / 尾声」等标题自动分章。

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, EmptyState, ErrorBanner, Spinner, ToastKind};

use super::api::{
    create_reference, delete_reference, list_references, update_reference, CreateReferenceBody,
    UpdateReferenceBody,
};
use super::models::ReferenceChapter;
use super::ui::{parse_i64_or, trim_opt, InlineError};

/// 单个上传文件大小上限（与旧版 React `MAX_FILE_SIZE` 一致）。
const MAX_UPLOAD_BYTES: f64 = 10.0 * 1024.0 * 1024.0;

#[component]
pub fn ReferencesPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let books = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { list_references(&pid).await }
    });

    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let uploading = RwSignal::new(false);
    let drag_over = RwSignal::new(false);

    let (new_title, set_new_title) = signal(String::new());
    let (new_author, set_new_author) = signal(String::new());
    let (new_source, set_new_source) = signal(String::new());
    let (new_content, set_new_content) = signal(String::new());

    // 上传：读文本 → 自动分章 → POST /references（标题取文件名，去掉扩展名）。
    let handle_file = move |file: web_sys::File| {
        if busy.get_untracked() || uploading.get_untracked() {
            return;
        }
        let size = file.size();
        if size > MAX_UPLOAD_BYTES {
            error.set(Some(format!(
                "文件过大：{}，请上传 10MB 以下的文件",
                format_size(size)
            )));
            return;
        }
        let raw_name = file.name();
        let lower = raw_name.to_ascii_lowercase();
        if !(lower.ends_with(".txt") || lower.ends_with(".md")) {
            error.set(Some("仅支持上传 .txt 或 .md 文本文件".into()));
            return;
        }
        let title = upload_title(&raw_name);
        let pid = project_id.get_value();
        uploading.set(true);
        error.set(None);
        let on_done = move |result: Result<String, String>| match result {
            Ok(text) => {
                let chapters = split_chapters(&text);
                let body = CreateReferenceBody {
                    project_id: pid.clone(),
                    title,
                    author: None,
                    content: text,
                    chapters,
                    current_chapter: 0,
                    source: None,
                };
                spawn_local(async move {
                    match create_reference(&pid, &body).await {
                        Ok(book) => {
                            push_toast(
                                ToastKind::Success,
                                format!("已添加参考书「{}」（{} 章）", book.title, book.chapters.len()),
                            );
                            books.refetch();
                        }
                        Err(err) => error.set(Some(err.to_string())),
                    }
                    uploading.set(false);
                });
            }
            Err(message) => {
                error.set(Some(format!("读取文件失败：{message}")));
                uploading.set(false);
            }
        };
        read_file_text(&file, on_done);
    };

    let submit_create = move |_| {
        let title = new_title.get_untracked().trim().to_string();
        if title.is_empty() {
            error.set(Some("参考书标题不能为空".into()));
            return;
        }
        if busy.get_untracked() {
            return;
        }
        let pid = project_id.get_value();
        let body = CreateReferenceBody {
            project_id: pid.clone(),
            title,
            author: trim_opt(&new_author.get_untracked()),
            content: new_content.get_untracked(),
            chapters: Vec::new(),
            current_chapter: 0,
            source: trim_opt(&new_source.get_untracked()),
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match create_reference(&pid, &body).await {
                Ok(_) => {
                    set_new_title.set(String::new());
                    set_new_author.set(String::new());
                    set_new_source.set(String::new());
                    set_new_content.set(String::new());
                    books.refetch();
                }
                Err(err) => error.set(Some(err.to_string())),
            }
            busy.set(false);
        });
    };

    let editing_id = RwSignal::new(None::<String>);
    let edit_title = RwSignal::new(String::new());
    let edit_author = RwSignal::new(String::new());
    let edit_source = RwSignal::new(String::new());
    let edit_content = RwSignal::new(String::new());
    let edit_current_chapter = RwSignal::new(String::new());

    // 阅读器：点开某本参考书后展示章节目录与正文（番茄藏书下载的书按章存放）。
    let reading_id = RwSignal::new(None::<String>);
    let reading_chapter = RwSignal::new(0usize);

    view! {
        <div
            class="h-full flex flex-col"
            on:dragover=move |ev| {
                ev.prevent_default();
                drag_over.set(true);
            }
            on:dragleave=move |ev| {
                ev.prevent_default();
                drag_over.set(false);
            }
            on:drop=move |ev: web_sys::DragEvent| {
                ev.prevent_default();
                drag_over.set(false);
                let file = ev
                    .data_transfer()
                    .and_then(|dt| dt.files())
                    .and_then(|files| files.get(0));
                if let Some(file) = file {
                    handle_file(file);
                }
            }
        >
            <div class="nm-panel-head">
                <span class="nm-panel-title">"参考书"</span>
                <span class="nm-panel-count">
                    {move || match books.get() {
                        Some(Ok(list)) => format!("{} 本", list.len()),
                        _ => "…".to_string(),
                    }}
                </span>
            </div>

            <InlineError message=error/>

            <div class="flex-1 overflow-y-auto">
                <div class="max-w-3xl mx-auto px-6 py-5 space-y-4">
                    <div
                        class="rounded-2xl border border-border bg-card p-4 space-y-2"
                        style=move || {
                            if drag_over.get() {
                                "border-color: hsl(var(--primary)); background: hsl(var(--primary) / 0.06);"
                            } else {
                                ""
                            }
                        }
                    >
                        <div class="flex flex-wrap items-center gap-2">
                            <label class="inline-flex cursor-pointer items-center rounded-md border border-input bg-background px-3 py-1.5 text-xs hover:bg-muted">
                                {move || if uploading.get() { "读取中…" } else { "上传 .txt / .md" }}
                                <input
                                    type="file"
                                    accept=".txt,.md,text/plain,text/markdown"
                                    class="hidden"
                                    prop:disabled=move || uploading.get() || busy.get()
                                    on:change=move |ev| {
                                        let Some(input) = ev
                                            .target()
                                            .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
                                        else {
                                            return;
                                        };
                                        let file = input.files().and_then(|files| files.get(0));
                                        // 清空 value，允许再次选择同一个文件。
                                        input.set_value("");
                                        if let Some(file) = file {
                                            handle_file(file);
                                        }
                                    }
                                />
                            </label>
                            <span class="text-xs text-muted-foreground">
                                "也可把文件拖到本面板 · 最大 10MB · 自动按章节标题拆分"
                            </span>
                        </div>
                        <div class="flex flex-wrap items-center gap-2">
                            <input
                                class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-3 py-1.5 text-sm outline-none focus:ring-2 focus:ring-ring"
                                placeholder="参考书标题 *"
                                prop:value=move || new_title.get()
                                on:input=move |ev| set_new_title.set(event_target_value(&ev))
                            />
                            <input
                                class="w-36 rounded-md border border-input bg-background px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="作者"
                                prop:value=move || new_author.get()
                                on:input=move |ev| set_new_author.set(event_target_value(&ev))
                            />
                            <input
                                class="w-36 rounded-md border border-input bg-background px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                placeholder="来源 / 平台"
                                prop:value=move || new_source.get()
                                on:input=move |ev| set_new_source.set(event_target_value(&ev))
                            />
                        </div>
                        <textarea
                            class="w-full rounded-md border border-input bg-background px-3 py-2 text-sm outline-none focus:ring-2 focus:ring-ring"
                            rows="4"
                            placeholder="或粘贴参考书正文（可留空，后续导入）"
                            prop:value=move || new_content.get()
                            on:input=move |ev| set_new_content.set(event_target_value(&ev))
                        ></textarea>
                        <div class="flex justify-end">
                            <button
                                class="nm-btn-apple nm-btn-apple-primary text-xs px-3 py-1.5 disabled:opacity-40"
                                disabled=move || busy.get()
                                on:click=move |_| submit_create(())
                            >
                                {move || if busy.get() { "保存中…" } else { "添加参考书" }}
                            </button>
                        </div>
                    </div>

                    {move || match books.get() {
                        None => view! { <Spinner/> }.into_any(),
                        Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                        Some(Ok(list)) if list.is_empty() => view! {
                            <EmptyState
                                title="书架还没有参考书".to_string()
                                hint="添加一本参考书，写作时对照阅读".to_string()
                            />
                        }.into_any(),
                        Some(Ok(list)) => view! {
                            <div class="space-y-2">
                                {list.into_iter().map(|book| {
                                    let id_edit = book.id.clone();
                                    let id_show = book.id.clone();
                                    let id_save = book.id.clone();
                                    let id_delete = book.id.clone();
                                    let book_title = book.title.clone();
                                    let book_author = book.author.clone().unwrap_or_default();
                                    let book_source = book.source.clone().unwrap_or_default();
                                    let book_content = book.content.clone();
                                    let book_current = book.current_chapter;
                                    let chapter_count = book.chapters.len();
                                    let id_read = book.id.clone();
                                    let book_chapters = book.chapters.clone();
                                    let book_content_full = book.content.clone();
                                    let has_reader =
                                        !book.chapters.is_empty() || !book.content.trim().is_empty();

                                    view! {
                                        <div class="rounded-2xl border border-border bg-card p-3">
                                            <Show
                                                when=move || editing_id.get().as_deref() == Some(id_show.as_str())
                                                fallback=move || {
                                                    let author = book_author.clone();
                                                    let source = book_source.clone();
                                                    let content = book_content.clone();
                                                    let preview: String = content.chars().take(240).collect();
                                                    let preview_show = preview.clone();
                                                    let preview_view = preview.clone();
                                                    let start_edit = {
                                                        let book_title = book_title.clone();
                                                        let book_author = book_author.clone();
                                                        let book_source = book_source.clone();
                                                        let book_content = book_content.clone();
                                                        let id_edit = id_edit.clone();
                                                        move |ev: web_sys::MouseEvent| {
                                                            ev.stop_propagation();
                                                            edit_title.set(book_title.clone());
                                                            edit_author.set(book_author.clone());
                                                            edit_source.set(book_source.clone());
                                                            edit_content.set(book_content.clone());
                                                            edit_current_chapter.set(book_current.to_string());
                                                            editing_id.set(Some(id_edit.clone()));
                                                        }
                                                    };
                                                    if reading_id.get().as_deref() == Some(id_read.as_str()) {
                                                        return render_reader(
                                                            book_title.clone(),
                                                            book_chapters.clone(),
                                                            book_content_full.clone(),
                                                            reading_id,
                                                            reading_chapter,
                                                        );
                                                    }
                                                    view! {
                                                        <div class="flex items-start gap-2">
                                                            <div class="min-w-0 flex-1">
                                                                <div class="flex flex-wrap items-center gap-2">
                                                                    {if has_reader {
                                                                        let id_open = id_read.clone();
                                                                        view! {
                                                                            <button
                                                                                class="truncate text-left text-sm font-semibold text-foreground hover:underline"
                                                                                title="打开阅读"
                                                                                on:click=move |_| {
                                                                                    reading_chapter.set(0);
                                                                                    reading_id.set(Some(id_open.clone()));
                                                                                }
                                                                            >
                                                                                {book_title.clone()}
                                                                            </button>
                                                                        }
                                                                            .into_any()
                                                                    } else {
                                                                        view! { <span class="truncate text-sm font-semibold text-foreground">{book_title.clone()}</span> }
                                                                            .into_any()
                                                                    }}
                                                                    {(!author.is_empty()).then(|| view! { <span class="text-xs text-muted-foreground">{author.clone()}</span> })}
                                                                    {(!source.is_empty()).then(|| view! { <span class="rounded px-1.5 py-0.5 text-xs bg-muted text-muted-foreground">{source.clone()}</span> })}
                                                                </div>
                                                                <div class="mt-1 flex items-center gap-3 text-xs text-muted-foreground">
                                                                    <span>{format!("{} 章", chapter_count)}</span>
                                                                    <span>{format!("已读到第 {} 章", book_current + 1)}</span>
                                                                    <span>{format!("{} 字", content.chars().count())}</span>
                                                                </div>
                                                                <Show when=move || !preview_show.is_empty()>
                                                                    <p class="mt-1 whitespace-pre-wrap text-xs text-muted-foreground line-clamp-3">{preview_view.clone()}</p>
                                                                </Show>
                                                            </div>
                                                            <div class="flex shrink-0 items-center gap-1">
                                                                {has_reader.then(|| {
                                                                    let id_open = id_read.clone();
                                                                    view! {
                                                                        <button
                                                                            class="rounded px-1.5 py-0.5 text-xs hover:bg-muted"
                                                                            title="阅读章节"
                                                                            on:click=move |_| {
                                                                                reading_chapter.set(0);
                                                                                reading_id.set(Some(id_open.clone()));
                                                                            }
                                                                        >
                                                                            "阅读"
                                                                        </button>
                                                                    }
                                                                })}
                                                                <button class="rounded px-1.5 py-0.5 text-xs hover:bg-muted" title="编辑" on:click=start_edit>
                                                                    "编辑"
                                                                </button>
                                                                <button
                                                                    class="rounded px-1.5 py-0.5 text-xs text-destructive hover:bg-destructive/10 disabled:opacity-40"
                                                                    title="删除"
                                                                    disabled=move || busy.get()
                                                                    on:click={
                                                                        let id = id_delete.clone();
                                                                        move |_| {
                                                                            let pid = project_id.get_value();
                                                                            let id = id.clone();
                                                                            busy.set(true);
                                                                            error.set(None);
                                                                            spawn_local(async move {
                                                                                match delete_reference(&pid, &id).await {
                                                                                    Ok(_) => books.refetch(),
                                                                                    Err(err) => error.set(Some(err.to_string())),
                                                                                }
                                                                                busy.set(false);
                                                                            });
                                                                        }
                                                                    }
                                                                >
                                                                    "删除"
                                                                </button>
                                                            </div>
                                                        </div>
                                                    }.into_any()
                                                }
                                            >
                                                <div class="space-y-2">
                                                    <div class="flex flex-wrap items-center gap-2">
                                                        <input
                                                            class="flex-1 min-w-[180px] rounded-md border border-input bg-background px-2 py-1 text-sm outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="参考书标题"
                                                            prop:value=move || edit_title.get()
                                                            on:input=move |ev| edit_title.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-32 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="作者"
                                                            prop:value=move || edit_author.get()
                                                            on:input=move |ev| edit_author.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-32 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="来源"
                                                            prop:value=move || edit_source.get()
                                                            on:input=move |ev| edit_source.set(event_target_value(&ev))
                                                        />
                                                        <input
                                                            class="w-28 rounded-md border border-input bg-background px-2 py-1 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                            placeholder="读到第几章"
                                                            inputmode="numeric"
                                                            prop:value=move || edit_current_chapter.get()
                                                            on:input=move |ev| edit_current_chapter.set(event_target_value(&ev))
                                                        />
                                                    </div>
                                                    <textarea
                                                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-xs outline-none focus:ring-2 focus:ring-ring"
                                                        rows="4"
                                                        placeholder="参考书正文"
                                                        prop:value=move || edit_content.get()
                                                        on:input=move |ev| edit_content.set(event_target_value(&ev))
                                                    ></textarea>
                                                    <div class="flex justify-end gap-2">
                                                        <button class="rounded border border-border px-2 py-1 text-xs" on:click=move |_| editing_id.set(None)>
                                                            "取消"
                                                        </button>
                                                        <button
                                                            class="rounded bg-primary px-2 py-1 text-xs text-primary-foreground disabled:opacity-40"
                                                            disabled=move || busy.get()
                                                            on:click={
                                                                let id = id_save.clone();
                                                                move |_| {
                                                                    let title = edit_title.get_untracked().trim().to_string();
                                                                    if title.is_empty() {
                                                                        error.set(Some("参考书标题不能为空".into()));
                                                                        return;
                                                                    }
                                                                    let pid = project_id.get_value();
                                                                    let id = id.clone();
                                                                    let body = UpdateReferenceBody {
                                                                        title: Some(title),
                                                                        author: Some(edit_author.get_untracked()),
                                                                        source: Some(edit_source.get_untracked()),
                                                                        content: Some(edit_content.get_untracked()),
                                                                        current_chapter: Some(parse_i64_or(&edit_current_chapter.get_untracked(), 0).max(0)),
                                                                        ..Default::default()
                                                                    };
                                                                    busy.set(true);
                                                                    error.set(None);
                                                                    spawn_local(async move {
                                                                        match update_reference(&pid, &id, &body).await {
                                                                            Ok(_) => {
                                                                                editing_id.set(None);
                                                                                books.refetch();
                                                                            }
                                                                            Err(err) => error.set(Some(err.to_string())),
                                                                        }
                                                                        busy.set(false);
                                                                    });
                                                                }
                                                            }
                                                        >
                                                            "保存"
                                                        </button>
                                                    </div>
                                                </div>
                                            </Show>
                                        </div>
                                    }
                                }).collect_view()}
                            </div>
                        }.into_any(),
                    }}
                </div>
            </div>
        </div>
    }
}

// ---------------------------------------------------------------------------
// 阅读器
// ---------------------------------------------------------------------------

/// 参考书阅读器：左侧章节目录，右侧当前章正文；无分章时把整本正文当作「全文」。
fn render_reader(
    title: String,
    chapters: Vec<ReferenceChapter>,
    fallback_content: String,
    reading_id: RwSignal<Option<String>>,
    reading_chapter: RwSignal<usize>,
) -> AnyView {
    let mut list = chapters;
    if list.is_empty() {
        list.push(ReferenceChapter {
            title: "全文".to_string(),
            content: fallback_content,
        });
    }
    let total = list.len().max(1);
    let chapters_sv = StoredValue::new(list);
    let title_sv = StoredValue::new(title);
    let buttons = chapters_sv.with_value(|list| {
        list.iter()
            .enumerate()
            .map(|(idx, chapter)| {
                let label = if chapter.title.trim().is_empty() {
                    format!("第 {} 章", idx + 1)
                } else {
                    chapter.title.clone()
                };
                let label_title = label.clone();
                view! {
                    <button
                        type="button"
                        class=move || if reading_chapter.get() == idx {
                            "block w-full truncate rounded px-1.5 py-1 text-left text-xs bg-muted text-foreground"
                        } else {
                            "block w-full truncate rounded px-1.5 py-1 text-left text-xs text-muted-foreground hover:bg-muted/60"
                        }
                        title=label_title
                        on:click=move |_| reading_chapter.set(idx)
                    >
                        {label}
                    </button>
                }
            })
            .collect_view()
    });
    view! {
        <div class="space-y-2">
            <div class="flex items-center gap-2">
                <button
                    type="button"
                    class="rounded border border-border px-2 py-0.5 text-xs hover:bg-muted"
                    on:click=move |_| reading_id.set(None)
                >
                    "← 返回"
                </button>
                <span class="min-w-0 flex-1 truncate text-sm font-semibold text-foreground">
                    {title_sv.get_value()}
                </span>
                <span class="shrink-0 text-xs text-muted-foreground">{format!("共 {total} 章")}</span>
            </div>
            <div class="flex gap-2">
                <div class="w-40 shrink-0 max-h-80 overflow-y-auto rounded-lg border border-border p-1">
                    {buttons}
                </div>
                <div class="min-w-0 flex-1 max-h-80 overflow-y-auto rounded-lg border border-border p-2">
                    <div class="mb-1 text-xs font-medium text-foreground">
                        {move || chapters_sv.with_value(|list| {
                            list.get(reading_chapter.get())
                                .map(|c| {
                                    if c.title.trim().is_empty() {
                                        format!("第 {} 章", reading_chapter.get() + 1)
                                    } else {
                                        c.title.clone()
                                    }
                                })
                                .unwrap_or_default()
                        })}
                    </div>
                    <div class="whitespace-pre-wrap text-xs leading-relaxed text-foreground/80">
                        {move || chapters_sv.with_value(|list| {
                            list.get(reading_chapter.get())
                                .map(|c| c.content.clone())
                                .unwrap_or_default()
                        })}
                    </div>
                    <div class="mt-2 flex items-center justify-between gap-2">
                        <button
                            type="button"
                            class="rounded border border-border px-2 py-0.5 text-xs hover:bg-muted disabled:opacity-40"
                            disabled=move || reading_chapter.get() == 0
                            on:click=move |_| reading_chapter.update(|i| *i = i.saturating_sub(1))
                        >
                            "上一章"
                        </button>
                        <span class="text-xs text-muted-foreground">
                            {move || format!("{}/{}", reading_chapter.get().min(total - 1) + 1, total)}
                        </span>
                        <button
                            type="button"
                            class="rounded border border-border px-2 py-0.5 text-xs hover:bg-muted disabled:opacity-40"
                            disabled=move || reading_chapter.get() + 1 >= total
                            on:click=move |_| {
                                reading_chapter.update(|i| {
                                    if *i + 1 < total {
                                        *i += 1;
                                    }
                                })
                            }
                        >
                            "下一章"
                        </button>
                    </div>
                </div>
            </div>
        </div>
    }
        .into_any()
}

// ---------------------------------------------------------------------------
// 文件上传辅助
// ---------------------------------------------------------------------------

/// 上传文件的默认书名：去掉 `.txt` / `.md` 扩展名；为空时回落「未命名参考书」。
fn upload_title(file_name: &str) -> String {
    let name = file_name.trim();
    let cut = name
        .rfind('.')
        .filter(|&i| matches!(name[i + 1..].to_ascii_lowercase().as_str(), "txt" | "md"))
        .unwrap_or(name.len());
    let title = name[..cut].trim();
    if title.is_empty() {
        "未命名参考书".to_string()
    } else {
        title.to_string()
    }
}

fn format_size(bytes: f64) -> String {
    if bytes >= 1024.0 * 1024.0 {
        format!("{:.1} MB", bytes / (1024.0 * 1024.0))
    } else if bytes >= 1024.0 {
        format!("{:.1} KB", bytes / 1024.0)
    } else {
        format!("{} B", bytes as i64)
    }
}

/// 与旧版 React `splitChapters` 同口径：按章节标题行切分，找不到标题时整本作为「全文」。
fn split_chapters(text: &str) -> Vec<ReferenceChapter> {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut chapters: Vec<ReferenceChapter> = Vec::new();
    let mut current: Option<ReferenceChapter> = None;
    for line in &lines {
        let trimmed = line.trim();
        if is_chapter_heading(trimmed) {
            if let Some(chapter) = current.take() {
                chapters.push(chapter);
            }
            current = Some(ReferenceChapter {
                title: trimmed.to_string(),
                content: String::new(),
            });
        } else if let Some(chapter) = current.as_mut() {
            if !chapter.content.is_empty() {
                chapter.content.push('\n');
            }
            chapter.content.push_str(line);
        }
    }
    if let Some(chapter) = current.take() {
        chapters.push(chapter);
    }
    if chapters.is_empty() {
        chapters.push(ReferenceChapter {
            title: "全文".to_string(),
            content: lines.join("\n"),
        });
    }
    chapters
}

/// 对齐旧版正则 `^(第[一二三四五六七八九十百千\d]+[章节部]|Chapter\s+\d+|Volume\s+\d+|序[章言]|尾声)`，
/// 且标题行长度 < 50 字。
fn is_chapter_heading(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.chars().count() >= 50 {
        return false;
    }
    if trimmed.starts_with("序章") || trimmed.starts_with("序言") || trimmed.starts_with("尾声") {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix('第') {
        let mut end = 0usize;
        for (idx, ch) in rest.char_indices() {
            if is_cn_numeral_or_digit(ch) {
                end = idx + ch.len_utf8();
            } else {
                break;
            }
        }
        if end > 0 {
            let tail = &rest[end..];
            if tail.starts_with('章') || tail.starts_with('节') || tail.starts_with('部') {
                return true;
            }
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["chapter", "volume"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let ws_len = rest.len() - rest.trim_start().len();
            if ws_len > 0 && rest[ws_len..].starts_with(|c: char| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn is_cn_numeral_or_digit(ch: char) -> bool {
    matches!(
        ch,
        '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千'
    ) || ch.is_ascii_digit()
}

/// 把 `<input type="file">` / 拖拽得到的文件读成 UTF-8 文本（与技能上传同实现）。
fn read_file_text(file: &web_sys::File, on_done: impl FnOnce(Result<String, String>) + 'static) {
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
    // FileReader 必须用 `new` 构造；`Function::call0` 等价于普通调用，会抛 Illegal constructor。
    let Ok(reader) = js_sys::Reflect::construct(&ctor, &js_sys::Array::new()) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_title_strips_known_extension() {
        assert_eq!(upload_title("诡秘之主.txt"), "诡秘之主");
        assert_eq!(upload_title("notes.MD"), "notes");
        assert_eq!(upload_title("a.b.txt"), "a.b");
        assert_eq!(upload_title(".txt"), "未命名参考书");
        assert_eq!(upload_title("无扩展名"), "无扩展名");
    }

    #[test]
    fn split_chapters_detects_headings_and_fallback() {
        let text = "前言被丢弃\n第一章 开端\n甲\n乙\n第二章 转折\n丙\nChapter 3 End\n丁\n尾声\n戊";
        let chapters = split_chapters(text);
        let titles: Vec<&str> = chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["第一章 开端", "第二章 转折", "Chapter 3 End", "尾声"]
        );
        assert_eq!(chapters[0].content, "甲\n乙");
        assert_eq!(chapters[1].content, "丙");
        assert_eq!(chapters[3].content, "戊");

        let plain = split_chapters("没有任何标题的\n一整篇文本");
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].title, "全文");
        assert_eq!(plain[0].content, "没有任何标题的\n一整篇文本");
    }

    #[test]
    fn chapter_heading_length_limit() {
        let long = format!("第一章 {}", "很长的标题".repeat(10));
        assert!(!is_chapter_heading(&long));
        assert!(is_chapter_heading("第12节 小节"));
        assert!(!is_chapter_heading("第一人称叙述"));
        assert!(!is_chapter_heading("Chapter One"));
    }
}

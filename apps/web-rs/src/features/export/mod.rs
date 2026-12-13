//! 导出书稿 / 项目整包（对应 React 版 `export/ExportDialog.tsx` +
//! `exportService.ts` + `projectExportService.ts`）。
//!
//! 数据来自各项目级列表接口（脚本 / 资料 / 大纲 / 时间线 / 笔记 / 参考书），
//! 在浏览器本地生成文件并下载；不经过服务端。
//!
//! 两种形态：
//! - **整本单文件**（`formats.rs`）：六种格式合成一个文件，适合通读 / 投稿；
//! - **按章文件夹**（`folder.rs`）：打包成 ZIP，解压后是 `书名/第一章 xxx.md`
//!   这样的目录，每章一个文件，适合逐章修改。
//!
//! PDF 走隐藏 iframe 打印；EPUB 与 React 版同口径（实际产物是可阅读的 HTML）。

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::{ErrorBanner, Spinner};

pub mod formats;
pub mod folder;
mod package;

use formats::{Book, Format};
use folder::FolderFormat;

/// 把复选框的 change 事件读成 bool。
fn checkbox_checked(event: &web_sys::Event) -> bool {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.checked())
        .unwrap_or(true)
}

#[component]
pub fn ExportPanel(project_id: String) -> impl IntoView {
    let project_id = StoredValue::new(project_id);
    let (format, set_format) = signal(Format::Markdown);
    let (folder_format, set_folder_format) = signal(FolderFormat::Markdown);
    let (include_title, set_include_title) = signal(true);
    let (strip_tags, set_strip_tags) = signal(true);
    let message = RwSignal::new(None::<String>);
    let error = RwSignal::new(None::<String>);
    // 按章导出的提示独立一份：共用信号会让结果显示在另一个按钮下方，容易看错。
    let folder_message = RwSignal::new(None::<String>);
    let folder_error = RwSignal::new(None::<String>);

    // 一次拉齐整包数据：既用于导出前的「章节数 / 实体数」，也复用给两种导出。
    let sources = LocalResource::new(move || {
        let pid = project_id.get_value();
        async move { package::load(&pid).await }
    });

    let do_export = move |_| {
        let Some(state) = sources.get_untracked() else {
            message.set(None);
            error.set(Some("项目数据尚未加载完成，请稍候重试".into()));
            return;
        };
        let Ok(data) = state else {
            message.set(None);
            error.set(Some("项目数据读取失败，无法导出".into()));
            return;
        };
        let selected = format.get_untracked();
        let title = if data.project.name.trim().is_empty() {
            "未命名项目"
        } else {
            data.project.name.as_str()
        };
        let book = Book {
            title,
            author: data.project.pen_name.as_deref(),
            chapters: &data.chapters,
            include_chapter_titles: include_title.get_untracked(),
            strip_tags: strip_tags.get_untracked(),
        };
        match formats::export_book(selected, &book) {
            Ok(summary) => {
                error.set(None);
                message.set(Some(summary));
            }
            Err(err) => {
                message.set(None);
                error.set(Some(err));
            }
        }
    };

    // 按章文件夹导出：整本书 → ZIP → 解压得到「书名/第一章 xxx.md」目录。
    let do_folder = move |_| {
        let Some(state) = sources.get_untracked() else {
            folder_message.set(None);
            folder_error.set(Some("项目数据尚未加载完成，请稍候重试".into()));
            return;
        };
        let Ok(data) = state else {
            folder_message.set(None);
            folder_error.set(Some("项目数据读取失败，无法按章导出".into()));
            return;
        };
        let title = if data.project.name.trim().is_empty() {
            "未命名项目"
        } else {
            data.project.name.as_str()
        };
        match folder::export_folder(
            folder_format.get_untracked(),
            title,
            &data.chapters,
            include_title.get_untracked(),
        ) {
            Ok(summary) => {
                folder_error.set(None);
                folder_message.set(Some(summary));
            }
            Err(err) => {
                folder_message.set(None);
                folder_error.set(Some(err));
            }
        }
    };

    let do_package = move |_| {
        let Some(state) = sources.get_untracked() else {
            message.set(None);
            error.set(Some("项目数据尚未加载完成，请稍候重试".into()));
            return;
        };
        let Ok(data) = state else {
            message.set(None);
            error.set(Some("项目数据读取失败，无法导出整包".into()));
            return;
        };
        match package::export_package(&data) {
            Ok((_filename, summary)) => {
                error.set(None);
                message.set(Some(summary));
            }
            Err(err) => {
                message.set(None);
                error.set(Some(err));
            }
        }
    };

    view! {
        <div class="max-w-xl space-y-4">
            <h2 class="text-base font-semibold">"导出作品"</h2>
            <p class="text-sm text-muted-foreground">
                "在本地生成文件并下载，不会上传到服务器。"
            </p>

            <div class="space-y-3 rounded-xl border border-border bg-card p-4">
                <label class="block">
                    <span class="mb-1 block text-xs text-muted-foreground">"格式"</span>
                    <select
                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        on:change=move |ev| {
                            set_format.set(Format::from_value(&event_target_value(&ev)));
                        }
                    >
                        <option value="md">"Markdown"</option>
                        <option value="html">"HTML"</option>
                        <option value="txt">"纯文本"</option>
                        <option value="pdf">"PDF"</option>
                        <option value="docx">"DOCX"</option>
                        <option value="epub">"EPUB"</option>
                    </select>
                </label>
                <p class="text-xs text-muted-foreground">{move || format.get().hint()}</p>

                <label class="flex items-center gap-2 text-sm">
                    <input
                        type="checkbox"
                        checked=true
                        on:change=move |ev| set_include_title.set(checkbox_checked(&ev))
                    />
                    "包含章节标题"
                </label>
                <label class="flex items-center gap-2 text-sm">
                    <input
                        type="checkbox"
                        checked=true
                        disabled=move || !matches!(format.get(), Format::Markdown | Format::Text)
                        on:change=move |ev| set_strip_tags.set(checkbox_checked(&ev))
                    />
                    "去除 HTML 标签"
                    <span class="text-xs text-muted-foreground">"（仅 Markdown / 纯文本）"</span>
                </label>

                <div class="text-xs text-muted-foreground">
                    {move || match sources.get() {
                        None => "读取项目数据中…".to_string(),
                        Some(Ok(data)) => data.summary(),
                        Some(Err(_)) => "项目数据读取失败".to_string(),
                    }}
                </div>

                <button
                    class="w-full rounded-md bg-primary px-3 py-1.5 text-sm text-primary-foreground disabled:opacity-50"
                    disabled=move || !matches!(sources.get(), Some(Ok(_)))
                    on:click=do_export
                >
                    {move || if format.get() == Format::Pdf { "打印 / 导出 PDF" } else { "导出并下载" }}
                </button>

                <Show when=move || message.get().is_some()>
                    <div class="text-xs text-emerald-600">{move || message.get().unwrap_or_default()}</div>
                </Show>
                <Show when=move || error.get().is_some()>
                    <div class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                        {move || error.get().unwrap_or_default()}
                    </div>
                </Show>
            </div>

            <div class="space-y-3 rounded-xl border border-border bg-card p-4">
                <div class="text-sm font-medium">"按章导出为文件夹"</div>
                <p class="text-xs text-muted-foreground">
                    "整本书打成一个 ZIP，解压后是「书名」文件夹，里面按顺序放着
                    第一章、第二章……每章一个文件。"
                </p>
                <label class="block">
                    <span class="mb-1 block text-xs text-muted-foreground">"文件格式"</span>
                    <select
                        class="w-full rounded-md border border-input bg-background px-2 py-1.5 text-sm"
                        on:change=move |ev| {
                            set_folder_format.set(FolderFormat::from_value(&event_target_value(&ev)));
                        }
                    >
                        <option value="md">"Markdown"</option>
                        <option value="txt">"纯文本"</option>
                        <option value="html">"HTML"</option>
                    </select>
                </label>
                <div class="text-xs text-muted-foreground">
                    {move || match sources.get() {
                        Some(Ok(data)) => {
                            let ext = folder_format.get().extension();
                            format!(
                                "将导出 {} 章：书名/第一章 xxx.{ext}、第二章 xxx.{ext} …",
                                data.chapters.len()
                            )
                        }
                        _ => String::new(),
                    }}
                </div>
                <button
                    class="w-full rounded-md border border-primary px-3 py-1.5 text-sm text-primary disabled:opacity-50"
                    disabled=move || !matches!(sources.get(), Some(Ok(_)))
                    on:click=do_folder
                >
                    "按章导出（.zip 文件夹）"
                </button>

                <Show when=move || folder_message.get().is_some()>
                    <div class="text-xs text-emerald-600">{move || folder_message.get().unwrap_or_default()}</div>
                </Show>
                <Show when=move || folder_error.get().is_some()>
                    <div class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
                        {move || folder_error.get().unwrap_or_default()}
                    </div>
                </Show>
            </div>

            <div class="space-y-2 rounded-xl border border-border bg-card p-4">
                <div class="text-sm font-medium">"完整项目数据"</div>
                <p class="text-xs text-muted-foreground">
                    "包含项目、章节、角色、物品、地点、事件、伏笔、书角标记、大纲、时间线、笔记与参考书。"
                </p>
                <button
                    class="w-full rounded-md border border-primary px-3 py-1.5 text-sm text-primary disabled:opacity-50"
                    disabled=move || !matches!(sources.get(), Some(Ok(_)))
                    on:click=do_package
                >
                    "导出整包（.yanzhou.json）"
                </button>
            </div>

            {move || match sources.get() {
                Some(Err(err)) => view! { <ErrorBanner error=err/> }.into_any(),
                None => view! { <Spinner/> }.into_any(),
                _ => ().into_any(),
            }}
        </div>
    }
}

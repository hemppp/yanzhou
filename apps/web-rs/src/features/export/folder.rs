//! 整书按章导出为文件夹（ZIP）。
//!
//! 浏览器不能直接往磁盘写目录，所以产物是一个 ZIP：解压后就是
//! `书名/第一章 夜雨.md`、`书名/第二章 晴.md` 这样的文件夹 + 逐章文件。
//!
//! 与 `formats.rs` 的单文件导出并存：单文件适合整本通读 / 投稿，
//! 文件夹适合逐章修改、交给外部工具处理。
//!
//! 压缩与下载都在 JS 引擎（`apps/web-rs/js/download.ts`）里做：
//! 整本书正文有几 MB，走 `data:` URL 会被浏览器长度限制截断，必须用 Blob。

use wasm_bindgen::{JsCast, JsValue};

use super::formats::{sanitize_filename, Format};
use crate::features::writing::models::Chapter;

/// 分章导出支持的格式（PDF 是一次性打印，没有「按章落盘」的语义）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderFormat {
    Markdown,
    Text,
    Html,
}

impl FolderFormat {
    pub fn from_value(value: &str) -> Self {
        match value {
            "txt" => Self::Text,
            "html" => Self::Html,
            _ => Self::Markdown,
        }
    }

    pub fn from_format(format: Format) -> Self {
        match format {
            Format::Text => Self::Text,
            Format::Html | Format::Epub | Format::Docx => Self::Html,
            _ => Self::Markdown,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Text => "txt",
            Self::Html => "html",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Text => "纯文本",
            Self::Html => "HTML",
        }
    }
}

/// 单章渲染成文件正文。
///
/// 每个文件都自带标题，因为拆成文件后读者打开的就是单章，
/// 不写标题会不知道这是第几章。`include_title = false` 时只输出正文。
fn render_chapter(format: FolderFormat, chapter: &Chapter, include_title: bool) -> String {
    let title = if chapter.title.trim().is_empty() {
        "未命名章节"
    } else {
        chapter.title.trim()
    };
    let body = chapter.content.as_str();

    match format {
        FolderFormat::Markdown => {
            let text = html_to_text(body);
            if include_title {
                format!("# {title}\n\n{}\n", text.trim())
            } else {
                format!("{}\n", text.trim())
            }
        }
        FolderFormat::Text => {
            let text = html_to_text(body);
            if include_title {
                format!("{title}\n{}\n\n{}\n", "=".repeat(40), text.trim())
            } else {
                format!("{}\n", text.trim())
            }
        }
        FolderFormat::Html => {
            let heading = if include_title {
                format!("  <h1>{}</h1>\n", escape_html(title))
            } else {
                String::new()
            };
            format!(
                r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="UTF-8">
  <title>{title}</title>
  <style>
    body {{ max-width: 800px; margin: 0 auto; padding: 40px 20px; line-height: 1.8; }}
    h1 {{ text-align: center; margin-bottom: 2em; }}
    p {{ text-indent: 2em; margin: 0.5em 0; }}
    blockquote {{ border-left: 3px solid #ccc; padding-left: 1em; color: #666; }}
  </style>
</head>
<body>
{heading}  <div>{body}</div>
</body>
</html>"#,
                title = escape_html(title),
                heading = heading,
                body = body,
            )
        }
    }
}

/// 章序号前缀，与后端自动命名同口径（`第N章`，1–10 用中文数字，11 起用阿拉伯数字）。
///
/// 后端 `chapters.rs` 新建章节时就是这么命名的，导出时保持一致，
/// 用户看到「第二章 晴」而不是「第2章 晴」。
fn chapter_prefix(order: usize) -> String {
    const CHINESE: [&str; 11] = [
        "零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十",
    ];
    if order >= 1 && order <= 10 {
        format!("第{}章", CHINESE[order])
    } else {
        format!("第 {order} 章")
    }
}

/// 章节文件名：`第一章 夜雨`。
///
/// 标题本身已经以「第」开头时原样用（库里的标题就是 `第一章 夜雨`）；
/// 否则补上 `第N章` 前缀，保证文件夹里按名字排序就是阅读顺序。
/// 用零填充的序号做前缀会打乱「第一章」这种中文习惯，所以只在缺前缀时补。
fn chapter_filename(chapter: &Chapter, index: usize, format: FolderFormat) -> String {
    let raw = chapter.title.trim();
    let base = if raw.is_empty() {
        chapter_prefix(index + 1)
    } else if raw.starts_with('第') {
        raw.to_string()
    } else {
        format!("{} {raw}", chapter_prefix(index + 1))
    };
    format!("{}.{}", sanitize_filename(&base), format.extension())
}

/// 打包成 ZIP 并触发下载。返回给 UI 展示的结果文案。
pub fn export_folder(
    format: FolderFormat,
    book_title: &str,
    chapters: &[Chapter],
    include_title: bool,
) -> Result<String, String> {
    if chapters.is_empty() {
        return Err("这本书还没有章节，无法按章导出".to_string());
    }

    let folder = sanitize_filename(if book_title.trim().is_empty() {
        "未命名项目"
    } else {
        book_title.trim()
    });

    // 同名章节会互相覆盖：用出现次数追加序号，保证 ZIP 内路径唯一。
    let mut used: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let entries = js_sys::Array::new();
    for (index, chapter) in chapters.iter().enumerate() {
        let mut name = chapter_filename(chapter, index, format);
        let count = used.entry(name.clone()).or_insert(0);
        if *count > 0 {
            let ext = format.extension();
            let stem = name.trim_end_matches(&format!(".{ext}")).to_string();
            name = format!("{stem} ({count}).{ext}");
        }
        *count += 1;

        let entry = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("path"),
            &JsValue::from_str(&format!("{folder}/{name}")),
        );
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("content"),
            &JsValue::from_str(&render_chapter(format, chapter, include_title)),
        );
        entries.push(&entry);
    }

    let filename = format!("{folder}.zip");
    download_zip(&filename, &entries)?;
    Ok(format!(
        "已按章导出 {} 章到 {filename}（解压后是「{folder}」文件夹，每章一个 {} 文件）",
        chapters.len(),
        format.label()
    ))
}

/// 调用 JS 引擎的 `downloadZip(filename, entries)`。
fn download_zip(filename: &str, entries: &js_sys::Array) -> Result<(), String> {
    let engine = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("__nmEngine"))
        .map_err(|_| "编辑器引擎未加载".to_string())?;
    if engine.is_undefined() || engine.is_null() {
        return Err("编辑器引擎未加载（/assets/nm-engine.js）".to_string());
    }
    let function = js_sys::Reflect::get(&engine, &JsValue::from_str("downloadZip"))
        .map_err(|_| "引擎缺少 downloadZip".to_string())?;
    let function = function
        .dyn_ref::<js_sys::Function>()
        .ok_or_else(|| "引擎的 downloadZip 不是函数".to_string())?;
    let result = function
        .call2(&engine, &JsValue::from_str(filename), entries)
        .map_err(|err| format!("打包失败：{err:?}"))?;

    let ok = js_sys::Reflect::get(&result, &JsValue::from_str("ok"))
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if ok {
        return Ok(());
    }
    let message = js_sys::Reflect::get(&result, &JsValue::from_str("message"))
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_else(|| "未知错误".to_string());
    Err(format!("打包失败：{message}"))
}

/// 与 `formats.rs` 同口径的极简 HTML → 文本。
fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push('\n');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(title: &str) -> Chapter {
        Chapter {
            title: title.to_string(),
            content: "<p>正文</p>".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_existing_chapter_prefix() {
        let name = chapter_filename(&chapter("第一章 夜雨"), 0, FolderFormat::Markdown);
        assert_eq!(name, "第一章 夜雨.md");
    }

    #[test]
    fn adds_prefix_when_missing() {
        let name = chapter_filename(&chapter("夜雨"), 0, FolderFormat::Markdown);
        assert_eq!(name, "第一章 夜雨.md");
    }

    #[test]
    fn falls_back_to_index_for_empty_title() {
        let name = chapter_filename(&chapter("  "), 2, FolderFormat::Text);
        assert_eq!(name, "第三章.txt");
    }

    #[test]
    fn uses_chinese_numerals_past_ten() {
        assert_eq!(chapter_prefix(10), "第十章");
        assert_eq!(chapter_prefix(11), "第 11 章");
    }

    #[test]
    fn sanitizes_illegal_characters() {
        let name = chapter_filename(&chapter("第一章 夜/雨:上"), 0, FolderFormat::Markdown);
        assert_eq!(name, "第一章 夜_雨_上.md");
    }

    #[test]
    fn markdown_includes_heading() {
        let out = render_chapter(FolderFormat::Markdown, &chapter("第一章 夜雨"), true);
        assert!(out.starts_with("# 第一章 夜雨"));
        assert!(out.contains("正文"));
    }

    #[test]
    fn html_keeps_body_markup() {
        let out = render_chapter(FolderFormat::Html, &chapter("第一章"), true);
        assert!(out.contains("<div><p>正文</p></div>"));
    }
}

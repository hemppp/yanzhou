//! 书稿格式渲染与下载（对应 React `exportService.ts`）。
//!
//! 六种格式的实际产物（与 React 版口径一致，逐条在下方函数注释中说明）：
//! - Markdown：`.md`，正文 HTML 去标签后按章节拼接；
//! - HTML：独立 `.html` 文档，保留正文 HTML，内联阅读字体栈；
//! - 纯文本：`.txt`，正文 HTML 去标签；
//! - PDF：**不生成文件**，把同样的 HTML 写进隐藏 iframe 后调用浏览器打印，
//!   由用户在打印目标里选择「另存为 PDF」；
//! - DOCX：带 Word 兼容命名空间 / `mso` 头的 HTML，保存为 `.doc`
//!   （React 版也是这个「HTML 转 Word」的简化方案）；
//! - EPUB：React 版本身就是「下载可阅读的 HTML」，没有 ZIP 封装，
//!   这里保持一致，产物是 `.html`（不是真正的 EPUB 容器）。

use wasm_bindgen::{JsCast, JsValue};

use crate::features::writing::models::Chapter;

/// 导出格式。`Markdown` 为默认项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Html,
    Text,
    Pdf,
    Docx,
    Epub,
}

impl Format {
    /// 下拉框 value → 格式。
    pub fn from_value(value: &str) -> Self {
        match value {
            "html" => Self::Html,
            "txt" => Self::Text,
            "pdf" => Self::Pdf,
            "docx" => Self::Docx,
            "epub" => Self::Epub,
            _ => Self::Markdown,
        }
    }

    /// 下拉框上的中文说明；同时把各格式的真实做法告诉用户。
    pub fn hint(self) -> &'static str {
        match self {
            Self::Markdown => "生成 .md 文件；「去除 HTML 标签」仅影响 Markdown / 纯文本。",
            Self::Html => "生成独立 .html 文件，正文保留原有 HTML 与内联样式。",
            Self::Text => "生成 .txt 文件，正文中的 HTML 标签会被去掉。",
            Self::Pdf => "通过隐藏 iframe 调用浏览器打印；请在打印目标中选择「另存为 PDF」。",
            Self::Docx => "生成带 Word 兼容头的 .doc（HTML 内容），可用 Word 直接打开。",
            Self::Epub => "与 React 版同口径：生成可阅读的 .html 文件（未做 EPUB ZIP 封装）。",
        }
    }
}

/// 一次书稿导出所需的元数据与章节。
pub struct Book<'a> {
    pub title: &'a str,
    pub author: Option<&'a str>,
    pub chapters: &'a [Chapter],
    /// 是否输出章节标题。HTML 系格式同样生效（只影响 `<h2>`）。
    pub include_chapter_titles: bool,
    /// 是否去掉正文 HTML 标签。仅文本类格式（Markdown / 纯文本）使用；
    /// HTML 系格式必须保留正文 HTML。
    pub strip_tags: bool,
}

/// 执行导出，返回给 UI 展示的结果文案。
pub fn export_book(format: Format, book: &Book<'_>) -> Result<String, String> {
    let safe_name = sanitize_filename(book.title);
    let count = book.chapters.len();

    match format {
        Format::Markdown => {
            let filename = format!("{safe_name}.md");
            download(&filename, &render_markdown(book), "text/markdown");
            Ok(format!("已导出 {count} 章到 {filename}"))
        }
        Format::Html => {
            let filename = format!("{safe_name}.html");
            download(&filename, &render_html(book), "text/html");
            Ok(format!("已导出 {count} 章到 {filename}"))
        }
        Format::Text => {
            let filename = format!("{safe_name}.txt");
            download(&filename, &render_text(book), "text/plain");
            Ok(format!("已导出 {count} 章到 {filename}"))
        }
        Format::Pdf => {
            // PDF 不落盘：把 HTML 注入隐藏 iframe，再调用 iframe 的 print()。
            print_html(&render_html(book))?;
            Ok(format!(
                "已将 {count} 章发送到打印对话框；请在打印目标中选择「另存为 PDF」。"
            ))
        }
        Format::Docx => {
            let filename = format!("{safe_name}.doc");
            download(&filename, &render_word_html(book), "application/msword");
            Ok(format!("已导出 {count} 章到 {filename}（Word HTML 格式）"))
        }
        Format::Epub => {
            // React `exportEPUB` 实际就是 exportHTML + `.html` 下载。
            let filename = format!("{safe_name}.html");
            download(&filename, &render_html(book), "text/html");
            Ok(format!(
                "已导出 {count} 章到 {filename}（EPUB 口径为可阅读 HTML）"
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// 各格式渲染
// ---------------------------------------------------------------------------

/// 纯文本：标题 + 作者 + 等号分隔线，每章正文去标签，章间用短横线分隔。
/// React 版每章标题仍写 `## 标题`，这里保持一致。
fn render_text(book: &Book<'_>) -> String {
    let mut out = String::new();
    out.push_str(book.title);
    out.push('\n');
    if let Some(author) = book.author.filter(|a| !a.trim().is_empty()) {
        out.push_str(&format!("作者：{author}\n"));
    }
    out.push_str(&"=".repeat(40));
    out.push_str("\n\n");

    for chapter in book.chapters {
        if book.include_chapter_titles {
            out.push_str(&format!("## {}\n\n", chapter.title));
        }
        out.push_str(html_to_text(&chapter.content).trim());
        out.push_str("\n\n");
        out.push_str(&"-".repeat(40));
        out.push_str("\n\n");
    }
    out
}

/// Markdown：`# 标题` + 引用作者，章节用 `## 标题`，正文去 HTML 标签。
fn render_markdown(book: &Book<'_>) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n", book.title));
    if let Some(author) = book.author.filter(|a| !a.trim().is_empty()) {
        out.push_str(&format!("> 作者：{author}\n"));
    }
    out.push('\n');

    for chapter in book.chapters {
        if book.include_chapter_titles {
            out.push_str(&format!("## {}\n\n", chapter.title));
        }
        out.push_str(html_to_text(&chapter.content).trim());
        out.push_str("\n\n");
    }
    out
}

/// HTML：独立文档。正文内容原样嵌入（它是编辑器产出的 HTML），
/// 只有标题 / 作者做转义。字体栈在导出时解析后内联，避免外部环境读不到
/// 应用的 CSS 变量而回落到系统默认字体（与 React 版思路一致）。
fn render_html(book: &Book<'_>) -> String {
    let font = resolved_reading_font();
    let chapters = book
        .chapters
        .iter()
        .map(|chapter| {
            let heading = if book.include_chapter_titles {
                format!("\n      <h2>{}</h2>", escape_html(&chapter.title))
            } else {
                String::new()
            };
            format!(
                "\n    <section class=\"chapter\">{heading}\n      <div>{}</div>\n    </section>",
                chapter.content
            )
        })
        .collect::<String>();

    let author = book
        .author
        .filter(|a| !a.trim().is_empty())
        .map(|a| format!("\n  <p style=\"text-align:center;color:#666\">作者：{}</p>", escape_html(a)))
        .unwrap_or_default();

    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="UTF-8">
  <title>{title}</title>
  <style>
    body {{ font-family: {font}; max-width: 800px; margin: 0 auto; padding: 40px 20px; line-height: 1.8; }}
    h1 {{ text-align: center; margin-bottom: 40px; }}
    h2 {{ margin-top: 2em; border-bottom: 1px solid #ccc; padding-bottom: 0.5em; }}
    .chapter {{ margin-bottom: 3em; }}
    p {{ text-indent: 2em; margin: 0.5em 0; }}
    blockquote {{ border-left: 3px solid #ccc; padding-left: 1em; color: #666; }}
  </style>
</head>
<body>
  <h1>{title}</h1>{author}{chapters}
</body>
</html>"#,
        title = escape_html(book.title),
        font = font,
        author = author,
        chapters = chapters,
    )
}

/// DOCX：React 版用「Word 兼容 HTML」保存为 `.doc`。这里逐字保留它的
/// Office 命名空间与 `mso` 条件注释；正文同样原样嵌入。
fn render_word_html(book: &Book<'_>) -> String {
    let font = resolved_reading_font();
    let chapters = book
        .chapters
        .iter()
        .map(|chapter| {
            let heading = if book.include_chapter_titles {
                format!("<h2>{}</h2>\n", escape_html(&chapter.title))
            } else {
                String::new()
            };
            format!("{heading}<div>{}</div>", chapter.content)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let author = book
        .author
        .filter(|a| !a.trim().is_empty())
        .map(|a| format!("\n  <p style=\"text-align:center\">作者：{}</p>", escape_html(a)))
        .unwrap_or_default();

    format!(
        r#"
<html xmlns:o="urn:schemas-microsoft-com:office:office"
      xmlns:w="urn:schemas-microsoft-com:office:word"
      xmlns="http://www.w3.org/TR/REC-html40">
<head>
  <meta charset="UTF-8">
  <!--[if gte mso 9]>
  <xml>
    <w:WordDocument>
      <w:View>打印</w:View>
      <w:Zoom>100</w:Zoom>
    </w:WordDocument>
  </xml>
  <![endif]-->
  <style>
    body {{ font-family: {font}; font-size: 12pt; line-height: 1.5; }}
    h1 {{ font-size: 22pt; text-align: center; }}
    h2 {{ font-size: 16pt; margin-top: 24pt; }}
    p {{ text-indent: 2em; }}
  </style>
</head>
<body>
  <h1>{title}</h1>{author}
{chapters}
</body>
</html>"#,
        title = escape_html(book.title),
        font = font,
        author = author,
        chapters = chapters,
    )
}

// ---------------------------------------------------------------------------
// HTML 文本 / 字体 / 转义
// ---------------------------------------------------------------------------

/// 极简 HTML → 文本（与编辑器字数口径一致：去标签、保留换行）。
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

/// 解析 `--yz-font-reading` 并原样返回；读不到时使用完整的中文回退链。
///
/// 导出的 HTML / DOCX 是独立文档，会在应用之外打开，拿不到应用的 CSS 变量，
/// 所以必须在这一刻把字体栈固化成字面值（React 版同样如此）。
fn resolved_reading_font() -> String {
    const FALLBACK: &str = r#""Noto Serif SC", "Source Han Serif SC", "Songti SC", "SimSun", serif"#;

    let Some(window) = web_sys::window() else {
        return FALLBACK.to_string();
    };
    let Some(document) = window.document() else {
        return FALLBACK.to_string();
    };
    let Some(root) = document.document_element() else {
        return FALLBACK.to_string();
    };

    let window_js: JsValue = window.into();
    let root_js: JsValue = root.into();

    let Ok(get_computed) = js_sys::Reflect::get(&window_js, &JsValue::from_str("getComputedStyle"))
    else {
        return FALLBACK.to_string();
    };
    let Some(get_computed) = get_computed.dyn_ref::<js_sys::Function>() else {
        return FALLBACK.to_string();
    };
    let Ok(style) = get_computed.call1(&window_js, &root_js) else {
        return FALLBACK.to_string();
    };
    let Ok(get_property) = js_sys::Reflect::get(&style, &JsValue::from_str("getPropertyValue"))
    else {
        return FALLBACK.to_string();
    };
    let Some(get_property) = get_property.dyn_ref::<js_sys::Function>() else {
        return FALLBACK.to_string();
    };
    let Ok(value) = get_property.call1(&style, &JsValue::from_str("--yz-font-reading")) else {
        return FALLBACK.to_string();
    };

    let resolved = value.as_string().unwrap_or_default().trim().to_string();
    if resolved.is_empty() {
        FALLBACK.to_string()
    } else {
        resolved
    }
}

// ---------------------------------------------------------------------------
// PDF：隐藏 iframe + 浏览器打印
// ---------------------------------------------------------------------------

/// 通过 `Reflect` 在 JS 对象上调用方法（用于 web-sys 未启用的 DOM API）。
fn call_js_method(target: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue, String> {
    let method = js_sys::Reflect::get(target, &JsValue::from_str(name))
        .map_err(|_| format!("iframe 文档缺少 {name} 方法"))?;
    let method = method
        .dyn_into::<js_sys::Function>()
        .map_err(|_| format!("iframe 文档的 {name} 不是函数"))?;
    let arguments = js_sys::Array::new();
    for argument in args {
        arguments.push(argument);
    }
    method
        .apply(target, &arguments)
        .map_err(|_| format!("调用 iframe 文档的 {name} 失败"))
}

/// 把 HTML 写入隐藏 iframe，等排版完成后调用 `contentWindow.print()`，
/// 最后移除 iframe。对应 React `exportPDF` 的 iframe.print 方案。
///
/// 注意：这里通过 `Reflect` 读取 `contentDocument` / `contentWindow`，
/// 因此不需要在 Cargo.toml 里额外启用 `HtmlIFrameElement` 等 web-sys 特性。
fn print_html(html: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or_else(|| "找不到浏览器窗口".to_string())?;
    let document = window
        .document()
        .ok_or_else(|| "找不到 document 对象".to_string())?;
    let body = document
        .body()
        .ok_or_else(|| "找不到 document.body".to_string())?;

    let iframe = document
        .create_element("iframe")
        .map_err(|_| "无法创建打印 iframe".to_string())?;
    // 不占布局、不显示，但保持在文档里以便浏览器完成排版。
    let _ = iframe.set_attribute(
        "style",
        "position:fixed;left:-9999px;top:0;width:1px;height:1px;border:0;opacity:0;",
    );
    let _ = iframe.set_attribute("aria-hidden", "true");
    body.append_child(&iframe)
        .map_err(|_| "无法挂载打印 iframe".to_string())?;

    let iframe_js: JsValue = iframe.clone().into();
    let frame_document = js_sys::Reflect::get(&iframe_js, &JsValue::from_str("contentDocument"))
        .ok()
        .and_then(|value| value.dyn_into::<web_sys::Document>().ok())
        .ok_or_else(|| "无法获取 iframe 文档".to_string())?;

    // web-sys 0.3.107 把 `open/write/close` 绑在 HtmlDocument（需要额外特性），
    // 这里用 Reflect 直接在运行时拿到的 document 对象上调用，避免改 Cargo.toml。
    let frame_document_js: JsValue = frame_document.into();
    call_js_method(&frame_document_js, "open", &[])?;
    call_js_method(
        &frame_document_js,
        "write",
        &[JsValue::from_str(html)],
    )?;
    let _ = call_js_method(&frame_document_js, "close", &[]);

    // 给浏览器 300ms 完成样式 / 图片排版，再触发打印（React 版等待 500ms）。
    let document_for_cleanup = document.clone();
    let iframe_for_cleanup = iframe.clone();
    let callback = wasm_bindgen::closure::Closure::once(move || {
        let iframe_js: JsValue = iframe_for_cleanup.clone().into();
        if let Ok(window) = js_sys::Reflect::get(&iframe_js, &JsValue::from_str("contentWindow")) {
            if let Ok(print) = js_sys::Reflect::get(&window, &JsValue::from_str("print")) {
                if let Some(print) = print.dyn_ref::<js_sys::Function>() {
                    let _ = print.call0(&window);
                }
            }
        }
        if let Some(body) = document_for_cleanup.body() {
            let _ = body.remove_child(&iframe_for_cleanup);
        }
    });

    window
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.into_js_value().unchecked_ref(),
            300,
        )
        .map_err(|_| "无法调度打印任务".to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 下载
// ---------------------------------------------------------------------------

/// 用 data: URL 触发下载（与原实现一致，避免额外 web-sys Blob 特性）。
/// 导出内容是一次性文本，内存开销可接受。
pub fn download(filename: &str, content: &str, mime: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let encoded = js_sys::encode_uri_component(content)
        .as_string()
        .unwrap_or_default();
    let url = format!("data:{mime};charset=utf-8,{encoded}");
    let Ok(anchor) = document.create_element("a") else {
        return;
    };
    let _ = anchor.set_attribute("href", &url);
    let _ = anchor.set_attribute("download", filename);
    if let Some(parent) = document.body() {
        let _ = parent.append_child(&anchor);
        if let Some(element) = anchor.dyn_ref::<web_sys::HtmlElement>() {
            element.click();
        }
        let _ = parent.remove_child(&anchor);
    }
}

/// 文件名安全化（与 React `sanitizeFilename` 同口径）：
/// 去掉路径分隔符与文件系统非法字符，避免路径遍历，并限制长度。
pub fn sanitize_filename(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => ch,
        })
        .collect();
    let without_traversal = replaced.replace("..", "_");
    let trimmed = without_traversal.trim_start_matches('.').trim();
    let limited: String = trimmed.chars().take(120).collect();
    if limited.trim().is_empty() {
        "export".to_string()
    } else {
        limited
    }
}

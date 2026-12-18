//! AI 功能域：对话面板 + SSE 流式。
//!
//! - [`models`]  消息 / 工具事件 / agent 身份（与 React 版同形）；
//! - [`sse`]     `data:` 帧解析（纯函数，带单测）；
//! - [`chat`]    `AiChatPanel`：发送、流式增量、停止、清空、工具调用展示；
//! - [`skills`]  技能列表（`GET /api/ai/skills`）与技能上下文收集（`extraContext`）；
//! - [`diff`]    段落 + 字级文本对比（提案确认框的双页修改对比）；
//! - [`proposal`] 章节修改提案：`read_chapter_proposal` + `ChapterProposalDialog`。
//!
//! 会话只存在内存；持久化留给后续批次。

pub mod chat;
pub mod diff;
pub mod models;
pub mod proposal;
pub mod skills;
pub mod sse;

#[allow(unused_imports)]
pub use chat::{queue_rewrite, AiChatPanel};
#[allow(unused_imports)]
pub use proposal::{read_chapter_proposal, ChapterProposal, ChapterProposalDialog, ProposalMode};

/// 纯文本 → 段落 HTML（与 React 版 `plainTextToHtml` 同口径）。
///
/// 空行（连续两个及以上换行）为段界；段内单个换行转 `<br>`；HTML 特殊字符转义。
/// 用于 AI 提案「确认替换 / 追加」落库：服务端与编辑器都以 HTML 为准。
pub fn plain_text_to_html(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len() + 16);
    for paragraph in normalized.split("\n\n") {
        let para = paragraph.trim_matches('\n');
        if para.is_empty() {
            continue;
        }
        out.push_str("<p>");
        for (i, line) in para.split('\n').enumerate() {
            if i > 0 {
                out.push_str("<br>");
            }
            for ch in line.chars() {
                match ch {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '"' => out.push_str("&quot;"),
                    '\'' => out.push_str("&#39;"),
                    _ => out.push(ch),
                }
            }
        }
        out.push_str("</p>");
    }
    out
}

/// 极简 HTML → 纯文本（重写请求只发正文文字，不发送标记）。
pub fn html_to_plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// HTML → 纯文本（保留段落换行，供双页对比的左栏「原稿」使用）。
///
/// 块级闭合标签（`</p>` `</div>` `</li>` `</h1..6>`）与 `<br>` 视为换行；
/// 去掉其余标签并解码常见实体；每行去首尾空白、丢弃空行。
pub fn html_to_paragraph_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let chars: Vec<char> = html.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '<' {
            // 读取标签到 '>'
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '>' {
                j += 1;
            }
            let tag: String = chars[i + 1..j.min(chars.len())]
                .iter()
                .collect::<String>()
                .trim()
                .to_lowercase();
            let is_closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            let is_break = name == "br"
                || (is_closing && matches!(name.as_str(), "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote"));
            if is_break {
                out.push('\n');
            }
            i = j + 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    decoded
        .split('\n')
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraph_text_keeps_breaks() {
        let html = "<p>第一段。</p><p>第二段<br>换行。</p>";
        assert_eq!(html_to_paragraph_text(html), "第一段。\n第二段\n换行。");
    }

    #[test]
    fn plain_text_to_html_matches_react() {
        assert_eq!(plain_text_to_html(""), "");
        assert_eq!(plain_text_to_html("一段。"), "<p>一段。</p>");
        assert_eq!(
            plain_text_to_html("第一段。\n第二段\n换行。\n\n第三段 <b>"),
            "<p>第一段。<br>第二段<br>换行。</p><p>第三段 &lt;b&gt;</p>"
        );
        assert_eq!(plain_text_to_html("a & \"b\"\n\n\n\nc"), "<p>a &amp; &quot;b&quot;</p><p>c</p>");
    }
}

//! HTML/XHTML body extraction for APP and landing-page content.
//!
//! Upstream APP responses are XHTML even when a chapter is marked `locked`.
//! The business layer must never expose raw markup to the reader UI.

use novel_fanqie_protocol::html::decode_entities;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedChapter {
    pub title: String,
    pub paragraphs: Vec<String>,
}

/// Parse a chapter XHTML fragment into a title and clean paragraphs.
///
/// Order: `<p>` paragraphs, then `<blk>` paragraphs, then plain-text lines.
/// The `<h1>` title is always removed from the paragraph stream.
pub fn parse_chapter(markup: &str) -> ParsedChapter {
    if markup.trim().is_empty() {
        return ParsedChapter::default();
    }
    let markup = remove_tag_blocks(markup, "style");
    let title = extract_first_tag(&markup, "h1")
        .map(|fragment| clean_fragment(&fragment))
        .unwrap_or_default();

    let mut paragraphs: Vec<String> = collect_tag_blocks(&markup, "p")
        .into_iter()
        .map(|fragment| clean_fragment(&fragment))
        .filter(|text| !text.is_empty())
        .collect();
    if paragraphs.is_empty() {
        paragraphs = collect_tag_blocks(&markup, "blk")
            .into_iter()
            .map(|fragment| clean_fragment(&fragment))
            .filter(|text| !text.is_empty() && text != &title)
            .collect();
    }
    if paragraphs.is_empty() {
        paragraphs = clean_fragment(&markup)
            .split('\n')
            .map(str::trim)
            .filter(|line| !line.is_empty() && *line != title)
            .map(ToOwned::to_owned)
            .collect();
    }

    ParsedChapter { title, paragraphs }
}

/// Convert an XHTML/HTML fragment to paragraphs, dropping the title.
pub fn paragraphs(markup: &str) -> Vec<String> {
    parse_chapter(markup).paragraphs
}

/// Strip tags, decode entities, remove zero-width characters, normalize
/// ideographic spaces and collapse runs of horizontal whitespace.
pub fn clean_fragment(fragment: &str) -> String {
    let mut text = String::with_capacity(fragment.len());
    let lower = fragment.to_ascii_lowercase();
    let bytes = fragment.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            let ch = fragment[index..].chars().next().expect("valid utf-8");
            text.push(ch);
            index += ch.len_utf8();
            continue;
        }
        let Some(rel_end) = fragment[index..].find('>') else {
            break;
        };
        let end = index + rel_end;
        let tag = lower[index + 1..end].trim();
        if tag == "br" || tag == "br/" || tag.starts_with("br ") {
            text.push('\n');
        }
        index = end + 1;
    }
    let decoded = decode_entities(&text);
    let mut out = String::with_capacity(decoded.len());
    let mut previous_space = false;
    for ch in decoded.chars() {
        match ch {
            '\u{200b}' | '\u{feff}' => {}
            '\r' => {
                out.push('\n');
                previous_space = false;
            }
            '\n' => {
                out.push('\n');
                previous_space = false;
            }
            '\u{3000}' => {
                if !previous_space {
                    out.push(' ');
                    previous_space = true;
                }
            }
            ch if ch.is_whitespace() => {
                if !previous_space {
                    out.push(' ');
                    previous_space = true;
                }
            }
            ch => {
                out.push(ch);
                previous_space = false;
            }
        }
    }
    out.split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn remove_tag_blocks(markup: &str, tag: &str) -> String {
    let lower = markup.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut out = String::with_capacity(markup.len());
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&open) {
        let start = cursor + rel;
        if !is_tag_boundary(markup, start + open.len()) {
            out.push_str(&markup[cursor..start + open.len()]);
            cursor = start + open.len();
            continue;
        }
        out.push_str(&markup[cursor..start]);
        let Some(open_end_rel) = markup[start..].find('>') else {
            cursor = markup.len();
            break;
        };
        let open_end = start + open_end_rel + 1;
        if let Some(close_rel) = lower[open_end..].find(&close) {
            let close_start = open_end + close_rel;
            if let Some(close_end_rel) = markup[close_start..].find('>') {
                cursor = close_start + close_end_rel + 1;
                continue;
            }
        }
        cursor = open_end;
    }
    out.push_str(&markup[cursor..]);
    out
}

fn extract_first_tag(markup: &str, tag: &str) -> Option<String> {
    let lower = markup.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&open) {
        let start = cursor + rel;
        if !is_tag_boundary(markup, start + open.len()) {
            cursor = start + open.len();
            continue;
        }
        let open_end = start + markup[start..].find('>')? + 1;
        let close_start = open_end + lower[open_end..].find(&close)?;
        return Some(markup[open_end..close_start].to_string());
    }
    None
}

fn collect_tag_blocks(markup: &str, tag: &str) -> Vec<String> {
    let lower = markup.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&open) {
        let start = cursor + rel;
        if !is_tag_boundary(markup, start + open.len()) {
            cursor = start + open.len();
            continue;
        }
        let Some(open_end_rel) = markup[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel + 1;
        let Some(close_rel) = lower[open_end..].find(&close) else {
            break;
        };
        let close_start = open_end + close_rel;
        let Some(close_end_rel) = markup[close_start..].find('>') else {
            break;
        };
        out.push(markup[open_end..close_start].to_string());
        cursor = close_start + close_end_rel + 1;
    }
    out
}

fn is_tag_boundary(markup: &str, index: usize) -> bool {
    match markup.as_bytes().get(index) {
        None => true,
        Some(byte) => byte.is_ascii_whitespace() || *byte == b'>' || *byte == b'/',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_p_blk_xhtml_without_merging_title() {
        let mut markup =
            r#"<?xml version="1.0"?><html><h1 class="chapterTitle1"><blk>第11章 进士？</blk></h1>"#
                .to_string();
        for index in 1..=148 {
            markup.push_str(&format!(
                r#"<p class="content"><blk>第{index}段&nbsp;正文</blk></p>"#
            ));
        }
        markup.push_str("</html>");
        let parsed = parse_chapter(&markup);
        assert_eq!(parsed.title, "第11章 进士？");
        assert_eq!(parsed.paragraphs.len(), 148);
        assert_eq!(parsed.paragraphs[0], "第1段 正文");
        assert!(!parsed.paragraphs[0].contains("第11章"));
    }

    #[test]
    fn parses_article_h1_and_blk_fallback() {
        let parsed = parse_chapter(
            "<article><h1><blk>标题</blk></h1><blk>标题</blk><blk>第一段</blk><blk>第二段</blk></article>",
        );
        assert_eq!(parsed.title, "标题");
        assert_eq!(parsed.paragraphs, vec!["第一段", "第二段"]);
    }

    #[test]
    fn keeps_plain_text_fallback() {
        let parsed = parse_chapter("第一行\n\n第二行");
        assert!(parsed.title.is_empty());
        assert_eq!(parsed.paragraphs, vec!["第一行", "第二行"]);
    }

    #[test]
    fn decodes_entities_and_removes_zero_width_and_wide_spaces() {
        let parsed = parse_chapter(
            "<h1><blk>标题</blk></h1><p>　第一\u{200b}段&nbsp;&amp;&nbsp;正文</p>",
        );
        assert_eq!(parsed.title, "标题");
        assert_eq!(parsed.paragraphs, vec!["第一段 & 正文"]);
    }

    #[test]
    fn style_blocks_are_ignored() {
        let parsed = parse_chapter(
            "<style>p{color:red}</style><h1>标题</h1><p>正文</p>",
        );
        assert_eq!(parsed.title, "标题");
        assert_eq!(parsed.paragraphs, vec!["正文"]);
    }
}


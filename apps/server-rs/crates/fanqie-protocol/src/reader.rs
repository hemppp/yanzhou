//! PC reader HTML 解析。

use serde_json::Value;

use crate::font;
use crate::html;
use crate::http::{HttpClient, UserAgent};
use crate::ProtocolError;

/// PC reader 返回的章节正文。
#[derive(Debug, Clone, Default)]
pub struct ReaderChapter {
    pub title: String,
    pub content: String,
    pub locked: bool,
}

/// 获取并解析一章 PC reader 正文。
pub async fn fetch(
    client: &HttpClient,
    item_id: &str,
) -> Result<ReaderChapter, ProtocolError> {
    if !is_valid_id(item_id) {
        return Err(ProtocolError::InvalidInput("invalid chapter item id".into()));
    }
    let url = format!("https://fanqienovel.com/reader/{item_id}");
    let body = client.get_text(&url, UserAgent::Desktop).await?;
    parse(&body)
}

/// Parse a PC reader page without network access.
pub fn parse(body: &str) -> Result<ReaderChapter, ProtocolError> {
    let state = extract_initial_state(body).and_then(|json| {
        serde_json::from_str::<Value>(&json).ok()
    });
    if let Some(state) = state {
        if let Some(chapter) = state
            .get("reader")
            .and_then(|v| v.get("chapterData"))
            .and_then(Value::as_object)
        {
            let title = chapter
                .get("title")
                .map(value_string)
                .unwrap_or_default();
            let content_markup = chapter
                .get("content")
                .map(value_string)
                .unwrap_or_default();
            let locked = ["needPay", "isChapterLock", "isPaidPublication", "isPaidStory"]
                .iter()
                .any(|key| chapter.get(*key).is_some_and(truthy));
            if !content_markup.trim().is_empty() {
                return finish(title, &content_markup, locked);
            }
            return Ok(ReaderChapter {
                title,
                content: String::new(),
                locked: locked || is_vip_marker(body),
            });
        }
    }

    let title = extract_between(body, "<h1 class=\"muye-reader-title\">", "</h1>")
        .map(|s| html::decode_entities(&s).trim().to_string())
        .unwrap_or_default();
    let content = if let Some(start) = body.find("muye-reader-content") {
        let tail = &body[start..];
        let tail = tail
            .find("<div")
            .map(|idx| &tail[idx..])
            .unwrap_or(tail);
        html::plain_text(tail)
    } else {
        String::new()
    };
    if content.is_empty() {
        return Ok(ReaderChapter {
            title,
            content: String::new(),
            locked: is_vip_marker(body),
        });
    }
    finish(title, &content, false)
}

fn finish(title: String, content_markup: &str, locked: bool) -> Result<ReaderChapter, ProtocolError> {
    let decrypted = font::decrypt_text(content_markup);
    if font::remaining_pua(&decrypted) > 0 {
        return Err(ProtocolError::FontUncovered);
    }
    Ok(ReaderChapter {
        title,
        content: html::plain_text(&decrypted),
        locked,
    })
}

fn extract_initial_state(body: &str) -> Option<String> {
    let marker = "window.__INITIAL_STATE__=";
    let start = body.find(marker)? + marker.len();
    let tail = &body[start..];
    let end = tail.find("</script>")?;
    let candidate = tail[..end].trim().trim_end_matches(';').trim();
    Some(candidate.to_string())
}

fn extract_between(body: &str, start: &str, end: &str) -> Option<String> {
    let start = body.find(start)? + start.len();
    let tail = &body[start..];
    let end = tail.find(end)?;
    Some(tail[..end].to_string())
}

fn is_vip_marker(body: &str) -> bool {
    body.contains("muye-to-vip")
        || body.contains("扫码下载APP免费读")
        || body.contains("会员登录后")
        || body.contains("VIP章节")
}

fn is_valid_id(id: &str) -> bool {
    (10..=25).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn value_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_i64().map(|n| n != 0).unwrap_or(true),
        Value::String(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_initial_state_and_decrypts_font() {
        let body = r#"<html><script>
        window.__INITIAL_STATE__={"reader":{"chapterData":{"title":"第1章","content":"\u003Cp\u003E\uD83D\uDE00\u003C/p\u003E","needPay":0}}};
        </script></html>"#;
        let chapter = parse(body).unwrap();
        assert_eq!(chapter.title, "第1章");
        assert_eq!(chapter.content, "😀");
        assert!(!chapter.locked);
    }

    #[test]
    fn falls_back_to_server_rendered_html() {
        let body = "<html><body><h1 class=\"muye-reader-title\">标题</h1><div class=\"muye-reader-content\"><div><p>第一段</p><p>第二段</p></div></div></body></html>";
        let chapter = parse(body).unwrap();
        assert_eq!(chapter.title, "标题");
        assert_eq!(chapter.content, "第一段\n\n第二段");
        assert!(!chapter.locked);
    }

    #[test]
    fn vip_marker_is_locked() {
        let chapter = parse("<div class=\"muye-to-vip\">会员登录后</div>").unwrap();
        assert!(chapter.locked);
        assert!(chapter.content.is_empty());
    }
}

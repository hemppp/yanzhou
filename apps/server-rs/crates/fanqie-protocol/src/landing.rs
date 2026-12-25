//! landing_page 响应解析。

use serde_json::Value;

use crate::html;
use crate::http::{HttpClient, UserAgent};
use crate::ProtocolError;

/// landing 返回的书籍元数据与首章摘要。
#[derive(Debug, Clone, Default)]
pub struct LandingBook {
    pub book_id: String,
    pub title: String,
    pub author: String,
    pub intro: String,
    pub cover_url: String,
    pub word_count: i64,
    pub chapter_count: i64,
    pub serial_status: String,
    pub score: String,
    pub category_tags: Vec<String>,
    pub reading_count_text: String,
    pub first_chapters: Vec<FirstChapter>,
    pub item_names: Vec<String>,
}

/// landing 的首章内容。
#[derive(Debug, Clone, Default)]
pub struct FirstChapter {
    pub item_id: Option<String>,
    pub title: String,
    pub content: String,
    pub locked: bool,
}

/// 获取 landing 书籍信息。
pub async fn fetch(
    client: &HttpClient,
    book_id: &str,
) -> Result<LandingBook, ProtocolError> {
    if !is_valid_book_id(book_id) {
        return Err(ProtocolError::InvalidInput("invalid book id".into()));
    }
    let url = format!(
        "https://api.fqnovel.com/novel_ug/share/landing_page?aid=1967&series_id=0&performance_optimization=1&share_type=11&book_id={book_id}"
    );
    let body = client.get_text(&url, UserAgent::Mobile).await?;
    parse(&body, book_id)
}

/// Parse a landing page payload without network access.
pub fn parse(body: &str, book_id: &str) -> Result<LandingBook, ProtocolError> {
    let lowered = body.to_ascii_lowercase();
    if body.trim_start().starts_with('<')
        && (lowered.contains("captcha")
            || lowered.contains("验证码")
            || lowered.contains("安全验证")
            || lowered.contains("verify"))
    {
        return Err(ProtocolError::CaptchaRequired);
    }
    let root: Value = serde_json::from_str(body)
        .map_err(|e| ProtocolError::Upstream(format!("landing JSON parse failed: {e}")))?;
    let err_no = root.get("err_no").and_then(value_i64).unwrap_or(0);
    if err_no != 0 {
        let tips = root
            .get("err_tips")
            .and_then(Value::as_str)
            .unwrap_or("book not found");
        if tips.contains("验证码") || tips.to_ascii_lowercase().contains("captcha") {
            return Err(ProtocolError::CaptchaRequired);
        }
        return Err(ProtocolError::BookNotFound);
    }
    let data = root
        .get("data")
        .and_then(Value::as_object)
        .ok_or(ProtocolError::BookNotFound)?;
    let book = data
        .get("book_data")
        .and_then(Value::as_object)
        .ok_or(ProtocolError::BookNotFound)?;

    let title = string_field(book, "title");
    let author = book
        .get("author")
        .and_then(|v| {
            v.get("name")
                .and_then(Value::as_str)
                .or_else(|| v.as_str())
        })
        .unwrap_or("")
        .to_string();
    let item_names = book
        .get("item_names")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap_or_default().trim().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut first_chapters = Vec::new();
    if let Some(items) = book.get("first_chapters_content").and_then(Value::as_array) {
        for (index, item) in items.iter().enumerate() {
            let markup = item.as_str().unwrap_or_default();
            let content = html::plain_text(markup);
            first_chapters.push(FirstChapter {
                item_id: None,
                title: item_names
                    .get(index)
                    .filter(|title| !title.is_empty())
                    .cloned()
                    .unwrap_or_else(|| format!("第{}章", index + 1)),
                content,
                locked: false,
            });
        }
    }

    let chapter_count = book
        .get("serial_count")
        .and_then(value_i64)
        .unwrap_or(0);
    let creation_status = book.get("creation_status").and_then(value_i64).unwrap_or(-1);
    let serial_status = match creation_status {
        0 => "已完结",
        1 => "连载中",
        _ => "未知状态",
    };
    let category_tags = book
        .get("category_tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    Ok(LandingBook {
        book_id: book_id.to_string(),
        title,
        author,
        intro: string_field(book, "intro").trim().to_string(),
        cover_url: string_field(book, "cover_url"),
        word_count: book.get("word_count").and_then(value_i64).unwrap_or(0),
        chapter_count,
        serial_status: serial_status.to_string(),
        score: book
            .get("score")
            .map(value_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "暂无".to_string()),
        category_tags,
        reading_count_text: string_field(book, "reading_count_text"),
        first_chapters,
        item_names,
    })
}

fn is_valid_book_id(book_id: &str) -> bool {
    (10..=25).contains(&book_id.len()) && book_id.bytes().all(|b| b.is_ascii_digit())
}

fn string_field(object: &serde_json::Map<String, Value>, key: &str) -> String {
    object.get(key).map(value_string).unwrap_or_default()
}

fn value_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        _ => String::new(),
    }
}

fn value_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_landing_fixture() {
        let body = r#"{
          "err_no": 0,
          "data": {"book_data": {
            "title": "测试书",
            "author": {"name": "作者"},
            "intro": " 简介 ",
            "cover_url": "https://example.invalid/cover",
            "word_count": "12345",
            "serial_count": "12",
            "creation_status": 0,
            "score": "9.1",
            "category_tags": ["古代言情"],
            "reading_count_text": "1.2万人在读",
            "item_names": ["第1章 开始", "第2章 继续"],
            "first_chapters_content": ["<p>第一段</p><p>第二段</p>", "<p>下一章</p>"]
          }}
        }"#;
        let parsed = parse(body, "1234567890").unwrap();
        assert_eq!(parsed.title, "测试书");
        assert_eq!(parsed.author, "作者");
        assert_eq!(parsed.chapter_count, 12);
        assert_eq!(parsed.serial_status, "已完结");
        assert_eq!(parsed.first_chapters[0].content, "第一段\n\n第二段");
        assert_eq!(parsed.first_chapters[1].title, "第2章 继续");
    }

    #[test]
    fn missing_book_is_not_found() {
        assert!(matches!(
            parse(r#"{"err_no":1001,"err_tips":"book not found"}"#, "1234567890"),
            Err(ProtocolError::BookNotFound)
        ));
    }

    #[test]
    fn keeps_first_chapter_positions_for_empty_entries() {
        let body = r#"{
          "err_no": 0,
          "data": {"book_data": {
            "title": "书",
            "item_names": ["", "第二章", "第三章"],
            "first_chapters_content": ["", "<p>第二章</p>", "<p>第三章</p>"]
          }}
        }"#;
        let parsed = parse(body, "1234567890").unwrap();
        assert_eq!(parsed.first_chapters.len(), 3);
        assert!(parsed.first_chapters[0].content.is_empty());
        assert_eq!(parsed.first_chapters[1].content, "第二章");
        assert_eq!(parsed.first_chapters[2].content, "第三章");
        assert_eq!(
            parsed.item_names,
            vec![
                "".to_string(),
                "第二章".to_string(),
                "第三章".to_string()
            ]
        );
    }
}

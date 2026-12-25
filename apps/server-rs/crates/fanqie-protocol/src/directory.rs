//! 目录 API 解析。

use serde_json::Value;

use crate::http::{HttpClient, UserAgent};
use crate::ProtocolError;

/// 目录中的一章。
#[derive(Debug, Clone, Default)]
pub struct ChapterRef {
    /// 1-based 连续序号。
    pub index: usize,
    pub item_id: Option<String>,
    pub title: String,
    pub locked: bool,
}

/// 获取完整章节目录。
pub async fn fetch(
    client: &HttpClient,
    book_id: &str,
) -> Result<Vec<ChapterRef>, ProtocolError> {
    if !is_valid_book_id(book_id) {
        return Err(ProtocolError::InvalidInput("invalid book id".into()));
    }
    let url = format!("https://fanqienovel.com/api/reader/directory/detail?bookId={book_id}");
    let body = client.get_text(&url, UserAgent::Desktop).await?;
    parse(&body)
}

/// Parse a directory payload without network access.
pub fn parse(body: &str) -> Result<Vec<ChapterRef>, ProtocolError> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| ProtocolError::Upstream(format!("directory JSON parse failed: {e}")))?;
    let data = root
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| ProtocolError::Upstream("directory response has no data".into()))?;

    let mut chapters = Vec::new();
    if let Some(volumes) = data.get("chapterListWithVolume").and_then(Value::as_array) {
        for volume in volumes {
            let Some(items) = volume.as_array() else {
                continue;
            };
            for item in items {
                let Some(object) = item.as_object() else {
                    continue;
                };
                let Some(item_id) = object
                    .get("itemId")
                    .or_else(|| object.get("item_id"))
                    .map(value_string)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let index = chapters.len() + 1;
                let title = object
                    .get("title")
                    .or_else(|| object.get("itemName"))
                    .map(value_string)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("第{index}章"));
                let locked = ["needPay", "isChapterLock", "isPaidPublication"]
                    .iter()
                    .any(|key| object.get(*key).is_some_and(truthy));
                chapters.push(ChapterRef {
                    index,
                    item_id: Some(item_id),
                    title,
                    locked,
                });
            }
        }
    }
    if chapters.is_empty() {
        if let Some(ids) = data.get("allItemIds").and_then(Value::as_array) {
            for item in ids {
                let item_id = value_string(item).trim().to_string();
                if item_id.is_empty() {
                    continue;
                }
                let index = chapters.len() + 1;
                chapters.push(ChapterRef {
                    index,
                    item_id: Some(item_id),
                    title: String::new(),
                    locked: false,
                });
            }
        }
    }
    if chapters.is_empty() {
        return Err(ProtocolError::Upstream(
            "upstream returned an empty chapter directory".into(),
        ));
    }
    Ok(chapters)
}

fn is_valid_book_id(book_id: &str) -> bool {
    (10..=25).contains(&book_id.len()) && book_id.bytes().all(|b| b.is_ascii_digit())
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
    fn parses_volume_directory_and_locked_flags() {
        let body = r#"{
          "data": {
            "allItemIds": ["1", "2"],
            "chapterListWithVolume": [[
              {"itemId":"11","title":"  第一章  ","needPay":0,"isChapterLock":false,"isPaidPublication":false},
              {"itemId":"12","title":"","needPay":1}
            ]]
          }
        }"#;
        let chapters = parse(body).unwrap();
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].title, "第一章");
        assert!(!chapters[0].locked);
        assert!(chapters[1].locked);
        assert_eq!(chapters[1].title, "第2章");
    }

    #[test]
    fn falls_back_to_all_item_ids() {
        let chapters = parse(r#"{"data":{"allItemIds":["a","b"]}}"#).unwrap();
        assert_eq!(chapters[1].item_id.as_deref(), Some("b"));
        assert_eq!(chapters[1].index, 2);
        assert!(chapters[1].title.is_empty());
    }

    #[test]
    fn skips_volume_headers_without_item_id() {
        let body = r#"{
          "data": {
            "chapterListWithVolume": [[
              {"title": "第一卷"},
              {"itemId": "a", "title": "第一章"},
              {"itemId": "b", "title": "第二章"}
            ]]
          }
        }"#;
        let chapters = parse(body).unwrap();
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].index, 1);
        assert_eq!(chapters[0].item_id.as_deref(), Some("a"));
        assert_eq!(chapters[1].index, 2);
        assert_eq!(chapters[1].item_id.as_deref(), Some("b"));
    }
}

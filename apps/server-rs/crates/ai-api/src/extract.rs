//! 按关键词提取事件（`POST /api/ai/extract-events-stream`）。
//!
//! 逐字移植自 `apps/server/src/ai/agents/scanner-agent.ts`
//! （`streamEventsByKeyword` 及 `KeywordEventParseState` 相关逻辑）：
//!   - 增量 JSON 对象扫描（复用 [`crate::scanner::JsonObjectStreamParser`]）；
//!   - 标题归一化去重、单次最多 80 条；
//!   - `quote` 逐字命中原文校验，对不上即整条丢弃；
//!   - `characterNames` 只保留原文真实出现过的称呼。

use std::collections::HashSet;

use futures_util::StreamExt;
use novel_ai::{AiClient, ChatMessage, ChatOptions, StreamEvent};
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};

use crate::scan_prompts::EXTRACT_BY_KEYWORD_SYSTEM_PROMPT;
use crate::scanner::{
    filter_names_present_in_text, js_slice, normalize_event_type, normalize_string_array,
    send_value, validate_event_quote, JsonObjectStreamParser, ScanStreamError,
};

/// 关键词提取的 maxTokens（需容纳思考链，但输出量小于整章扫描）。
pub(crate) const KEYWORD_STREAM_MAX_TOKENS: u32 = 16384;

/// 单次提取的事件上限。
const MAX_KEYWORD_EVENTS: usize = 80;

/// 关键词提取输入。对应 TS `KeywordExtractInput`。
#[derive(Debug, Clone, Default)]
pub(crate) struct KeywordExtractInput {
    pub chapter_content: String,
    pub chapter_title: String,
    pub chapter_order: i64,
    pub keyword: String,
    pub keyword_aliases: Option<Vec<String>>,
}

/// 跨 chunk 的解析状态。
pub(crate) struct KeywordEventParseState {
    pub scanner: JsonObjectStreamParser,
    pub seen_titles: HashSet<String>,
}

impl KeywordEventParseState {
    fn new() -> Self {
        Self {
            scanner: JsonObjectStreamParser::new(),
            seen_titles: HashSet::new(),
        }
    }
}

/// 标题归一化：去空白 / 标点、转小写，用于同一批提取内的去重。
fn event_title_key(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

/// 把一条原始 JSON 对象规整为时间线事件；不合格返回 `None`。
fn to_keyword_event(
    value: &Value,
    default_chapter: i64,
    chapter_content: &str,
) -> Option<Value> {
    let Value::Object(parsed) = value else {
        return None;
    };

    let title = parsed
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if title.is_empty() || title == "事件标题" || title.to_lowercase() == "title" {
        return None;
    }

    let (quote, fabricated) =
        validate_event_quote(parsed.get("quote"), Some(chapter_content));
    if fabricated {
        return None;
    }

    let description = parsed
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    let names_value = match parsed.get("characterNames") {
        Some(value) if !value.is_null() => Some(value),
        _ => parsed.get("participants"),
    };
    let character_names =
        filter_names_present_in_text(&normalize_string_array(names_value), Some(chapter_content));

    let effective_description = if !description.is_empty() {
        description.to_string()
    } else if let Some(quote) = quote.as_deref().filter(|value| !value.is_empty()) {
        quote.to_string()
    } else {
        title.to_string()
    };

    let mut out = Map::new();
    out.insert("title".into(), json!(js_slice(title, 24)));
    out.insert("description".into(), json!(effective_description));
    out.insert("type".into(), json!(normalize_event_type(parsed.get("type"))));
    out.insert("characterNames".into(), json!(character_names));
    out.insert("chapterOrder".into(), json!(default_chapter));
    if let Some(timestamp) = parsed
        .get("timestamp")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        out.insert("timestamp".into(), json!(timestamp));
    }
    if let Some(quote) = quote {
        out.insert("quote".into(), json!(quote));
    }
    Some(Value::Object(out))
}

fn collect_keyword_events(
    state: &mut KeywordEventParseState,
    values: Vec<Value>,
    default_chapter: i64,
    chapter_content: &str,
) -> Vec<Value> {
    let mut emitted = Vec::new();
    for value in values {
        if state.seen_titles.len() >= MAX_KEYWORD_EVENTS {
            break;
        }
        let Some(event) = to_keyword_event(&value, default_chapter, chapter_content) else {
            continue;
        };
        let key = event_title_key(event.get("title").and_then(Value::as_str).unwrap_or(""));
        if key.is_empty() || !state.seen_titles.insert(key) {
            continue;
        }
        emitted.push(event);
    }
    emitted
}

/// 消费一个流式 chunk，返回本次新解析出的、去重后的事件。
pub(crate) fn drain_keyword_event_chunk(
    state: &mut KeywordEventParseState,
    chunk: &str,
    default_chapter: i64,
    chapter_content: &str,
) -> Vec<Value> {
    let values = state.scanner.push(chunk);
    collect_keyword_events(state, values, default_chapter, chapter_content)
}

/// 流结束：把增量扫描器残留的完整嵌套对象也恢复出来。
pub(crate) fn flush_keyword_event_chunk(
    state: &mut KeywordEventParseState,
    default_chapter: i64,
    chapter_content: &str,
) -> Vec<Value> {
    let values = state.scanner.flush().0;
    collect_keyword_events(state, values, default_chapter, chapter_content)
}

fn build_keyword_user_prompt(input: &KeywordExtractInput) -> String {
    let mut aliases: Vec<String> = input
        .keyword_aliases
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|alias| alias.trim().to_string())
        .filter(|alias| !alias.is_empty() && *alias != input.keyword)
        .collect();
    aliases.truncate(10);

    let alias_note = if aliases.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n（该关键词在设定中也可能被称为：{}；判断相关性时请视为同一对象。）",
            aliases.join("、")
        )
    };

    format!(
        "请从以下章节中提取与「{}」直接相关的所有事件。{}\n\n章节：第{}章 {}\n\n章节原文：\n{}",
        input.keyword,
        alias_note,
        input.chapter_order,
        input.chapter_title,
        input.chapter_content
    )
}

/// `POST /api/ai/extract-events-stream` 的模型流。
pub(crate) async fn stream_events_by_keyword(
    client: &AiClient,
    input: &KeywordExtractInput,
    tx: &mpsc::Sender<String>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), ScanStreamError> {
    let messages = vec![
        ChatMessage::system(EXTRACT_BY_KEYWORD_SYSTEM_PROMPT),
        ChatMessage::user(build_keyword_user_prompt(input)),
    ];
    let options = ChatOptions {
        temperature: Some(0.3),
        max_tokens: Some(KEYWORD_STREAM_MAX_TOKENS),
        ..ChatOptions::default()
    };

    let mut stream = Box::pin(client.complete_stream_with_options(messages, options));
    let mut state = KeywordEventParseState::new();
    let mut total = 0usize;

    loop {
        if *cancel.borrow() {
            return Err(ScanStreamError::Closed);
        }
        let item = tokio::select! {
            changed = cancel.changed() => {
                if changed.is_err() || *cancel.borrow() {
                    return Err(ScanStreamError::Closed);
                }
                continue;
            }
            item = stream.next() => item,
        };
        let Some(item) = item else {
            break;
        };
        match item {
            Ok(StreamEvent::Content { delta }) => {
                let emitted = drain_keyword_event_chunk(
                    &mut state,
                    &delta,
                    input.chapter_order,
                    &input.chapter_content,
                );
                for event in emitted {
                    total += 1;
                    send_value(tx, &event).await?;
                }
                if total >= MAX_KEYWORD_EVENTS {
                    break;
                }
            }
            Ok(StreamEvent::Done) => break,
            Ok(_) => {}
            Err(error) => return Err(ScanStreamError::Upstream(error.to_string())),
        }
    }

    for event in flush_keyword_event_chunk(
        &mut state,
        input.chapter_order,
        &input.chapter_content,
    ) {
        send_value(tx, &event).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{js_len, sanitize_keyword_quote};

    const CHAPTER: &str = "陈星推开藏经阁的木门，月光落在第三排书架上。\n\
他伸手抽出那卷泛黄的残卷，指尖微微发抖。\n\
守阁长老忽然出现在身后，喝道：\"谁在那里？\"\n\
陈星转身就跑，却在门口被两名弟子拦住。";

    fn collect(chunks: &[&str]) -> Vec<Value> {
        let mut state = KeywordEventParseState::new();
        let mut events = Vec::new();
        for chunk in chunks {
            events.extend(drain_keyword_event_chunk(&mut state, chunk, 3, CHAPTER));
        }
        events.extend(flush_keyword_event_chunk(&mut state, 3, CHAPTER));
        events
    }

    fn chunk_every(text: &str, size: usize) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        chars.chunks(size).map(|c| c.iter().collect()).collect()
    }

    #[test]
    fn cross_chunk_json_lines_keep_order() {
        let text = [
            "{\"title\":\"陈星夜探藏经阁\",\"description\":\"陈星潜入藏经阁抽取残卷，被守阁长老发现。\",\"type\":\"event\",\"characterNames\":[\"陈星\"],\"quote\":\"陈星推开藏经阁的木门\"}",
            "{\"title\":\"陈星夺门而逃\",\"description\":\"陈星被发现后转身逃跑，在门口被两名弟子拦住。\",\"type\":\"event\",\"characterNames\":[\"陈星\"],\"quote\":\"陈星转身就跑\"}",
        ]
        .join("\n");
        let chunks = chunk_every(&text, 9);
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let events = collect(&refs);
        let titles: Vec<&str> = events
            .iter()
            .map(|event| event["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["陈星夜探藏经阁", "陈星夺门而逃"]);
    }

    #[test]
    fn multiline_fenced_json_is_parsed() {
        let text = "```json\n{\n  \"title\": \"长老喝问\",\n  \"description\": \"守阁长老发现陈星潜入藏经阁，出声喝问。\",\n  \"type\": \"event\",\n  \"characterNames\": [\"陈星\", \"守阁长老\"],\n  \"quote\": \"守阁长老忽然出现在身后\"\n}\n```\n以上是提取结果。";
        let chunks = chunk_every(text, 13);
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let events = collect(&refs);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["title"], json!("长老喝问"));
        assert_eq!(events[0]["chapterOrder"], json!(3));
        assert_eq!(events[0]["quote"], json!("守阁长老忽然出现在身后"));
    }

    #[test]
    fn array_wrapped_events_are_parsed() {
        let text = "[{\"title\":\"甲事件\",\"description\":\"甲描述\",\"type\":\"event\",\"characterNames\":[]},{\"title\":\"乙事件\",\"description\":\"乙描述\",\"type\":\"event\",\"characterNames\":[]}]";
        let chunks = chunk_every(text, 11);
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let events = collect(&refs);
        let titles: Vec<&str> = events
            .iter()
            .map(|event| event["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["甲事件", "乙事件"]);
    }

    #[test]
    fn dedupes_by_title_ignoring_punctuation() {
        let text = [
            "{\"title\":\"陈星夜探藏经阁\",\"description\":\"第一次输出\",\"type\":\"event\",\"characterNames\":[]}",
            "{\"title\":\"陈星夜探藏经阁。\",\"description\":\"第二次输出（更长）\",\"type\":\"event\",\"characterNames\":[]}",
        ]
        .join("\n");
        let events = collect(&[&text]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["description"], json!("第一次输出"));
    }

    #[test]
    fn normalizes_type_participants_and_chapter() {
        let text = "{\"title\":\"事件X\",\"description\":\"d\",\"type\":\"unknown\",\"participants\":[\"陈星\",123,\"  \"],\"chapterOrder\":99}";
        let events = collect(&[text]);
        assert_eq!(events[0]["type"], json!("event"));
        assert_eq!(events[0]["characterNames"], json!(["陈星"]));
        assert_eq!(events[0]["chapterOrder"], json!(3));
    }

    #[test]
    fn ignores_format_examples_and_empty_titles() {
        let text = [
            "好的，下面是提取结果：",
            "{\"title\":\"事件标题\",\"description\":\"格式示例\",\"type\":\"event\",\"characterNames\":[]}",
            "{\"title\":\"\",\"description\":\"空标题\",\"type\":\"event\",\"characterNames\":[]}",
            "{\"description\":\"没有标题\",\"type\":\"event\",\"characterNames\":[]}",
        ]
        .join("\n");
        assert!(collect(&[&text]).is_empty());
    }

    #[test]
    fn half_json_at_stream_end_does_not_panic() {
        let events = collect(&["{\"title\":\"陈星夜探经阁\",\"description\":\"写到一半"]);
        assert!(events.is_empty());
    }

    #[test]
    fn recovers_nested_event_from_missing_outer_brace() {
        let events = collect(&["{\"bad\": {\"title\":\"可恢复事件\",\"description\":\"d\"}"]);
        let titles: Vec<&str> = events
            .iter()
            .map(|event| event["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["可恢复事件"]);
    }

    #[test]
    fn quote_mismatch_discards_event() {
        let text = "{\"title\":\"陈星偷走残卷\",\"description\":\"陈星潜入藏经阁偷走残卷。\",\"type\":\"event\",\"characterNames\":[\"陈星\"],\"quote\":\"陈星潜入藏经阁偷走残卷\"}";
        assert!(collect(&[text]).is_empty());
    }

    #[test]
    fn quote_hit_is_kept() {
        let text = "{\"title\":\"陈星夜探藏经阁\",\"description\":\"陈星推开木门进入藏经阁，抽出泛黄残卷。\",\"type\":\"event\",\"characterNames\":[\"陈星\"],\"quote\":\"陈星推开藏经阁的木门\"}";
        let events = collect(&[text]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["quote"], json!("陈星推开藏经阁的木门"));
    }

    #[test]
    fn only_names_present_in_text_are_kept() {
        let text = "{\"title\":\"陈星夜探藏经阁\",\"description\":\"陈星潜入藏经阁抽取残卷，被守阁长老发现。\",\"type\":\"event\",\"characterNames\":[\"陈星\",\"王五\",\"守阁长老\"],\"quote\":\"陈星推开藏经阁的木门\"}";
        let events = collect(&[text]);
        assert_eq!(events[0]["characterNames"], json!(["陈星", "守阁长老"]));
    }

    #[test]
    fn title_is_sliced_to_24_utf16_units() {
        let long = "一".repeat(40);
        let text = format!(
            "{{\"title\":\"{}\",\"description\":\"d\",\"type\":\"event\",\"characterNames\":[]}}",
            long
        );
        let events = collect(&[&text]);
        assert_eq!(js_len(events[0]["title"].as_str().unwrap()), 24);
    }

    #[test]
    fn sanitize_helper_is_shared() {
        assert!(sanitize_keyword_quote(&json!("陈星"), CHAPTER).is_none());
    }
}

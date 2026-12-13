//! 章节扫描 Agent 的公共解析逻辑。
//!
//! 逐字移植自 `apps/server/src/ai/agents/scanner-agent.ts`：
//!   - [`JsonObjectStreamParser`]：跨 chunk 的增量 JSON 对象扫描器；
//!   - [`parse_scan_record`]：实体 / 别名 / 系统绑定 / 关系 / 流转 / 积分 / 事件分发；
//!   - [`stream_timeline_events`]：`POST /api/ai/scan-timeline-stream` 的模型流。
//!
//! 关键对齐点：
//!   - `quote` 逐字命中原文校验（对不上即整条丢弃）；
//!   - `characterNames` 只保留原文真实出现过的称呼；
//!   - 关系断言的主体/客体必须在原文出现，给了 context 就必须逐字命中；
//!   - 章节号始终使用当前章节，不采信模型输出。

use std::collections::HashSet;

use futures_util::StreamExt;
use novel_ai::{AiClient, ChatMessage, ChatOptions, StreamEvent};
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};

use crate::scan_prompts::TIMELINE_STREAM_SYSTEM_PROMPT;

/// 章节扫描的 maxTokens（需容纳推理模型的思考链）。
pub(crate) const SCAN_STREAM_MAX_TOKENS: u32 = 32768;

/// 扫描输入。对应 TS `ScannerInput`。
#[derive(Debug, Clone, Default)]
pub(crate) struct ScannerInput {
    pub chapter_content: String,
    pub chapter_title: String,
    pub chapter_order: i64,
    pub project_name: String,
    pub previous_summary: Option<String>,
    pub existing_entities: Option<String>,
}

/// 流式扫描的错误分类。
#[derive(Debug)]
pub(crate) enum ScanStreamError {
    /// 客户端断开：安静结束，不再写帧。
    Closed,
    /// 上游 / 业务错误：写 `{error:true,message}`。
    Upstream(String),
}

// ============================================================
// JS 语义辅助
// ============================================================

/// JS `String.prototype.length`（UTF-16 code unit 数）。
pub(crate) fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// JS `String.prototype.slice(0, max)`（按 UTF-16 code unit 截断）。
pub(crate) fn js_slice(text: &str, max: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

/// JS `Number(value)` 的常用分支。
fn js_number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(value)) => {
            if *value {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::Number(number)) => number.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                0.0
            } else {
                trimmed.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Some(Value::Array(items)) => match items.len() {
            0 => 0.0,
            1 => js_number(items.first()),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// 以整数形式输出整数值，避免 `500.0` 与 TS 的 `500` 序列化差异。
fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number >= i64::MIN as f64 && number <= i64::MAX as f64 {
        json!(number as i64)
    } else {
        json!(number)
    }
}

pub(crate) fn normalize_event_type(value: Option<&Value>) -> &'static str {
    match value.and_then(Value::as_str) {
        Some("foreshadow") => "foreshadow",
        Some("state_change") => "state_change",
        _ => "event",
    }
}

pub(crate) fn normalize_string_array(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// TS `compactForMatch`：去掉空白与引号/书名号，用于逐字包含判断。
fn compact_for_match(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(ch, '「' | '」' | '『' | '』' | '“' | '”' | '"' | '\'')
        })
        .collect()
}

fn is_leading_quote_trim(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '「' | '『' | '“' | '‘' | '"' | '\'' | '（' | '(')
}

fn is_trailing_quote_trim(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '」' | '』' | '”' | '’' | '"' | '\'' | '）' | ')')
}

/// TS `normalizeQuoteText`：去掉模型习惯性添加的引号 / 省略号。
fn normalize_quote_text(text: &str) -> String {
    let mut value = text;
    loop {
        match value.chars().next() {
            Some(ch) if is_leading_quote_trim(ch) => value = &value[ch.len_utf8()..],
            _ => break,
        }
    }
    loop {
        match value.chars().next_back() {
            Some(ch) if is_trailing_quote_trim(ch) => {
                value = &value[..value.len() - ch.len_utf8()]
            }
            _ => break,
        }
    }
    // ^(?:…|\.{3,}|。{2,})+
    loop {
        if let Some(rest) = value.strip_prefix('…') {
            value = rest;
            continue;
        }
        let dots = value.chars().take_while(|ch| *ch == '.').count();
        if dots >= 3 {
            value = &value[dots..];
            continue;
        }
        let circles = value.chars().take_while(|ch| *ch == '。').count();
        if circles >= 2 {
            value = &value[circles * '。'.len_utf8()..];
            continue;
        }
        break;
    }
    // (?:…|\.{3,})+$
    loop {
        if let Some(rest) = value.strip_suffix('…') {
            value = rest;
            continue;
        }
        let dots = value.chars().rev().take_while(|ch| *ch == '.').count();
        if dots >= 3 {
            value = &value[..value.len() - dots];
            continue;
        }
        break;
    }
    value.trim().to_string()
}

/// 校验 quote 是否真的出自原文；命中不了就丢弃该 quote。
pub(crate) fn sanitize_keyword_quote(quote: &Value, chapter_content: &str) -> Option<String> {
    let Value::String(raw) = quote else {
        return None;
    };
    let cleaned = normalize_quote_text(raw);
    let compact_quote = compact_for_match(&cleaned);
    if js_len(&compact_quote) < 6 {
        return None;
    }
    if compact_for_match(chapter_content).contains(&compact_quote) {
        Some(js_slice(&cleaned, 80))
    } else {
        None
    }
}

/// 校验事件证据：`(quote, fabricated)`。
pub(crate) fn validate_event_quote(
    raw_quote: Option<&Value>,
    chapter_content: Option<&str>,
) -> (Option<String>, bool) {
    let Some(value) = raw_quote else {
        return (None, false);
    };
    let Value::String(raw) = value else {
        return (None, false);
    };
    if raw.trim().is_empty() {
        return (None, false);
    }
    match chapter_content {
        None => (Some(raw.trim().to_string()), false),
        Some(content) => {
            let quote = sanitize_keyword_quote(value, content);
            let fabricated = quote.is_none();
            (quote, fabricated)
        }
    }
}

/// 只保留章节原文中真实出现过的角色称呼。
pub(crate) fn filter_names_present_in_text(
    names: &[String],
    chapter_content: Option<&str>,
) -> Vec<String> {
    let Some(content) = chapter_content else {
        return names.to_vec();
    };
    let compact_chapter = compact_for_match(content);
    let mut seen = HashSet::new();
    let mut kept = Vec::new();
    for name in names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let compact_name = compact_for_match(trimmed);
        if compact_name.is_empty() || !compact_chapter.contains(&compact_name) {
            continue;
        }
        if !seen.insert(trimmed.to_string()) {
            continue;
        }
        kept.push(trimmed.to_string());
    }
    kept
}

// ============================================================
// 增量 JSON 对象扫描器
// ============================================================

/// 增量式流 JSON 对象扫描器（对应 TS `JsonObjectStreamParser`）。
///
/// 只取顶层 `{...}`，跳过围栏 / 解释文字，允许一行多个对象或数组包裹；
/// 跨 chunk 保留 depth / inString / escaped 状态，对象闭合时才解析。
#[derive(Debug, Default)]
pub(crate) struct JsonObjectStreamParser {
    parts: String,
    depth: i32,
    in_string: bool,
    escaped: bool,
    scanning: bool,
}

impl JsonObjectStreamParser {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn reset_object(&mut self) {
        self.parts.clear();
        self.depth = 0;
        self.in_string = false;
        self.escaped = false;
    }

    /// 喂入一段流式文本，返回本次闭合且解析成功的对象。
    pub(crate) fn push(&mut self, chunk: &str) -> Vec<Value> {
        let mut values = Vec::new();
        let mut rest = chunk.to_string();

        while !rest.is_empty() {
            if !self.scanning {
                match rest.find('{') {
                    Some(start) => {
                        rest = rest[start..].to_string();
                        self.reset_object();
                        self.scanning = true;
                    }
                    None => break,
                }
            }

            let bytes = rest.as_bytes();
            let mut closed_at: Option<usize> = None;
            let mut index = 0usize;
            while index < bytes.len() {
                let ch = bytes[index];
                if self.escaped {
                    self.escaped = false;
                    index += 1;
                    continue;
                }
                match ch {
                    b'\\' => self.escaped = true,
                    b'"' => self.in_string = !self.in_string,
                    b'{' if !self.in_string => self.depth += 1,
                    b'}' if !self.in_string => {
                        self.depth -= 1;
                        if self.depth == 0 {
                            closed_at = Some(index);
                            break;
                        }
                    }
                    _ => {}
                }
                index += 1;
            }

            match closed_at {
                None => {
                    self.parts.push_str(&rest);
                    break;
                }
                Some(index) => {
                    self.parts.push_str(&rest[..=index]);
                    let raw = std::mem::take(&mut self.parts);
                    match parse_json_object(&raw) {
                        Some(value) => values.push(value),
                        None => values.extend(recover_complete_objects(
                            raw.get(1..).unwrap_or_default(),
                        )),
                    }
                    self.scanning = false;
                    self.parts = String::new();
                    rest = rest[index + 1..].to_string();
                }
            }
        }

        values
    }

    /// 流结束：返回无法闭合的残留中可恢复的完整嵌套对象。
    pub(crate) fn flush(&mut self) -> (Vec<Value>, String) {
        if !self.scanning {
            return (Vec::new(), String::new());
        }
        let raw = std::mem::take(&mut self.parts);
        self.scanning = false;
        self.reset_object();
        let values = recover_complete_objects(raw.get(1..).unwrap_or_default());
        (values, raw)
    }
}

/// 从残坏文本中恢复**已闭合**的对象（只 push，不再 flush）。
fn recover_complete_objects(text: &str) -> Vec<Value> {
    JsonObjectStreamParser::new().push(text)
}

/// 解析单个已闭合对象：先严格 JSON，失败再走 `parse_agent_json` 修复。
fn parse_json_object(raw: &str) -> Option<Value> {
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) {
        return Some(Value::Object(map));
    }
    match crate::prompts::parse_agent_json(raw, "StreamJson") {
        Ok(Value::Object(map)) => Some(Value::Object(map)),
        _ => None,
    }
}

// ============================================================
// 记录分发（对应 parseStreamRecord）
// ============================================================

/// 把一条流对象转换为扫描记录；无法识别返回 `None`。
///
/// 分发顺序与 TS 一致：实体 → 别名 → 系统绑定 → 关系 → 流转 → 积分 → 事件。
pub(crate) fn parse_scan_record(
    value: &Value,
    default_chapter: i64,
    chapter_content: Option<&str>,
) -> Option<Value> {
    let Value::Object(parsed) = value else {
        return None;
    };

    if let Some(entity) = to_stream_entity(parsed) {
        return Some(entity);
    }
    if let Some(alias) = to_stream_alias_match(parsed) {
        return Some(alias);
    }
    if let Some(bind) = to_stream_system_bind(parsed) {
        return Some(bind);
    }
    if let Some(assertion) = to_stream_relation_assertion(parsed, chapter_content) {
        return Some(assertion);
    }
    if let Some(transfer) = to_stream_item_transfer(parsed) {
        return Some(transfer);
    }
    if let Some(credit) = to_stream_credit_transaction(parsed, default_chapter) {
        return Some(credit);
    }
    to_timeline_event(parsed, default_chapter, chapter_content)
}

fn to_stream_entity(parsed: &Map<String, Value>) -> Option<Value> {
    let entity_type = match parsed.get("entityType").and_then(Value::as_str) {
        Some(value @ ("character" | "item" | "location")) => value,
        _ => return None,
    };
    let name = parsed
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if name.is_empty() {
        return None;
    }

    let mut out = Map::new();
    out.insert("entityType".into(), json!(entity_type));
    out.insert("name".into(), json!(name));
    out.insert(
        "description".into(),
        string_or_empty(parsed.get("description")),
    );
    out.insert("context".into(), string_or_empty(parsed.get("context")));
    if let Some(value) = parsed.get("appearance").and_then(Value::as_str) {
        out.insert("appearance".into(), json!(value));
    }
    if let Some(value) = parsed.get("personality").and_then(Value::as_str) {
        out.insert("personality".into(), json!(value));
    }
    if let Some(value) = parsed
        .get("role")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "protagonist" | "femaleLead" | "supporting" | "minor"))
    {
        out.insert("role".into(), json!(value));
    }
    if let Some(value) = parsed.get("speechStyle").and_then(Value::as_str) {
        out.insert("speechStyle".into(), json!(value));
    }
    if let Some(value) = parsed.get("itemType").and_then(Value::as_str) {
        out.insert("itemType".into(), json!(value));
    }
    Some(Value::Object(out))
}

fn to_stream_alias_match(parsed: &Map<String, Value>) -> Option<Value> {
    if parsed.get("aliasType").and_then(Value::as_str) != Some("alias_match") {
        return None;
    }
    let primary_name = parsed
        .get("primaryName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if primary_name.is_empty() {
        return None;
    }
    let aliases = normalize_string_array(parsed.get("aliases"));
    if aliases.is_empty() {
        return None;
    }
    Some(json!({
        "aliasType": "alias_match",
        "primaryName": primary_name,
        "aliases": aliases,
        "context": string_or_empty(parsed.get("context")),
    }))
}

fn to_stream_system_bind(parsed: &Map<String, Value>) -> Option<Value> {
    if parsed.get("bindType").and_then(Value::as_str) != Some("system_bind") {
        return None;
    }
    let character_name = parsed
        .get("characterName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if character_name.is_empty() || character_name.starts_with("系统") {
        return None;
    }
    let mut system_name = parsed
        .get("systemName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    // TS: /^[「『“"']+|[」』”"']+$/g
    loop {
        match system_name.chars().next() {
            Some(ch) if matches!(ch, '「' | '『' | '“' | '"' | '\'') => {
                system_name = &system_name[ch.len_utf8()..];
            }
            _ => break,
        }
    }
    loop {
        match system_name.chars().next_back() {
            Some(ch) if matches!(ch, '」' | '』' | '”' | '"' | '\'') => {
                system_name = &system_name[..system_name.len() - ch.len_utf8()];
            }
            _ => break,
        }
    }
    let system_name = system_name.trim().to_string();
    let action = if parsed.get("action").and_then(Value::as_str) == Some("unbind") {
        "unbind"
    } else {
        "bind"
    };

    let mut out = Map::new();
    out.insert("bindType".into(), json!("system_bind"));
    out.insert("characterName".into(), json!(character_name));
    if !system_name.is_empty() {
        out.insert("systemName".into(), json!(system_name));
    }
    out.insert("action".into(), json!(action));
    out.insert("context".into(), string_or_empty(parsed.get("context")));
    Some(Value::Object(out))
}

fn to_stream_relation_assertion(
    parsed: &Map<String, Value>,
    chapter_content: Option<&str>,
) -> Option<Value> {
    let assertion_type = parsed.get("assertionType").and_then(Value::as_str)?;
    if !matches!(
        assertion_type,
        "character_relation" | "item_relation" | "location_relation"
    ) {
        return None;
    }
    let subject = parsed
        .get("subject")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let object = parsed
        .get("object")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let relation_type = parsed
        .get("type")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if subject.is_empty() || object.is_empty() || relation_type.is_empty() {
        return None;
    }
    if subject == object {
        return None;
    }
    let context = parsed
        .get("context")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let description = parsed
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let direction = parsed
        .get("direction")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "mutual" | "to" | "from"));

    if let Some(content) = chapter_content {
        let present = filter_names_present_in_text(
            &[subject.to_string(), object.to_string()],
            Some(content),
        );
        if present.len() < 2 {
            return None;
        }
        if !context.trim().is_empty()
            && sanitize_keyword_quote(&Value::String(context.clone()), content).is_none()
        {
            return None;
        }
    }

    let mut out = Map::new();
    out.insert("assertionType".into(), json!(assertion_type));
    out.insert("subject".into(), json!(subject));
    out.insert("object".into(), json!(object));
    out.insert("type".into(), json!(relation_type));
    if let Some(direction) = direction {
        out.insert("direction".into(), json!(direction));
    }
    out.insert("context".into(), json!(context));
    if !description.is_empty() {
        out.insert("description".into(), json!(description));
    }
    Some(Value::Object(out))
}

fn to_stream_item_transfer(parsed: &Map<String, Value>) -> Option<Value> {
    if parsed.get("transferType").and_then(Value::as_str) != Some("item_transfer") {
        return None;
    }
    let item_name = parsed
        .get("itemName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if item_name.is_empty() {
        return None;
    }
    let action = parsed.get("action").and_then(Value::as_str)?;
    if !matches!(action, "gained" | "lost" | "transferred" | "held") {
        return None;
    }
    Some(json!({
        "transferType": "item_transfer",
        "itemName": item_name,
        "fromCharacter": parsed
            .get("fromCharacter")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or(""),
        "toCharacter": parsed
            .get("toCharacter")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or(""),
        "action": action,
        "context": string_or_empty(parsed.get("context")),
    }))
}

fn to_stream_credit_transaction(
    parsed: &Map<String, Value>,
    default_chapter: i64,
) -> Option<Value> {
    if parsed.get("creditType").and_then(Value::as_str) != Some("credit_transaction") {
        return None;
    }
    let action = parsed.get("action").and_then(Value::as_str)?;
    if !matches!(action, "gain" | "spend" | "gift") {
        return None;
    }
    let character_name = match parsed.get("characterName").and_then(Value::as_str) {
        Some(value) => value.trim(),
        None => parsed
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or(""),
    };
    if character_name.is_empty() {
        return None;
    }

    let raw_amount = js_number(parsed.get("amount"));
    if !raw_amount.is_finite() || raw_amount < 0.0 {
        return None;
    }
    let amount = if action == "gift" { 0.0 } else { raw_amount };
    if action != "gift" && amount <= 0.0 {
        return None;
    }

    let reason = parsed
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let item_name = parsed
        .get("itemName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if action == "gift" && reason.is_empty() && item_name.is_empty() {
        return None;
    }

    let mut out = Map::new();
    out.insert("creditType".into(), json!("credit_transaction"));
    out.insert("action".into(), json!(action));
    out.insert("characterName".into(), json!(character_name));
    out.insert("amount".into(), number_value(amount));
    if !reason.is_empty() {
        out.insert("reason".into(), json!(reason));
    }
    if !item_name.is_empty() {
        out.insert("itemName".into(), json!(item_name));
    }
    out.insert("chapterOrder".into(), json!(default_chapter));
    Some(Value::Object(out))
}

fn to_timeline_event(
    parsed: &Map<String, Value>,
    default_chapter: i64,
    chapter_content: Option<&str>,
) -> Option<Value> {
    let title = parsed
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if title.is_empty() || title == "事件标题" || title.to_lowercase() == "title" {
        return None;
    }

    let (quote, fabricated) = validate_event_quote(parsed.get("quote"), chapter_content);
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
    let character_names = filter_names_present_in_text(
        &normalize_string_array(names_value),
        chapter_content,
    );

    let effective_description = if !description.is_empty() {
        description.to_string()
    } else if let Some(quote) = quote.as_deref().filter(|value| !value.is_empty()) {
        quote.to_string()
    } else {
        title.to_string()
    };

    let mut out = Map::new();
    out.insert("title".into(), json!(js_slice(title, 30)));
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

fn string_or_empty(value: Option<&Value>) -> Value {
    json!(value.and_then(Value::as_str).unwrap_or(""))
}

// ============================================================
// 流式时间线扫描
// ============================================================

fn build_timeline_stream_user_prompt(input: &ScannerInput) -> String {
    let existing = input
        .existing_entities
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format!("已有实体（JSON 格式，characters 含 name+aliases）：\n{value}"))
        .unwrap_or_default();

    [
        format!(
            "请分析以下章节（第{}章 {}），严格从段落原文中提取所有角色/物品/地点实体和关键时间线事件。",
            input.chapter_order, input.chapter_title
        ),
        String::new(),
        "【本次识别重点】".to_string(),
        "1. 角色名必须从段落中逐字提取，不要脑补或\"规范化\"为文中未出现的全名".to_string(),
        "2. 每个角色的 context 字段必须引用原文片段作为识别证据".to_string(),
        "3. 不要遗漏任何有名称的物品（武器、法宝、信物、丹药、书籍、宝物等）".to_string(),
        "4. 识别人物时，优先从对话标签（\"XX说\"、\"XX道\"）和动作主语中提取".to_string(),
        String::new(),
        "【已有实体处理规则（极其重要，避免重复识别）】".to_string(),
        "- 已有实体列表中的 characters 每项包含 name 和 aliases 两个字段".to_string(),
        "- 如果文中出现的名字已经在某个已有角色的 name 或 aliases 中，绝不要再输出该角色为新的实体行".to_string(),
        "- 例：已有 {name:\"孔明\", aliases:[\"诸葛亮\"]}，文中再出现\"诸葛亮\"时，不要输出\"诸葛亮\"的实体行".to_string(),
        "- 只有当文中出现该角色的全新别名（既不在 name 也不在 aliases 中）时，才输出 alias_match 行补充别名".to_string(),
        "- ★ items 与 characters 规则不同：文中出现的物品（含已有物品）都必须输出 item 实体行并带 itemType ——".to_string(),
        "  客户端会按名称去重，已有物品缺失类型时会用 itemType 补全分类；不输出则类型永远缺失".to_string(),
        "- 已有 locations 同名时不要重复输出".to_string(),
        "- 但如果发现已有实体的新别名/新变体，仍需通过 alias_match 行补充".to_string(),
        String::new(),
        "章节内容：".to_string(),
        input.chapter_content.clone(),
        String::new(),
        existing,
    ]
    .join("\n")
}

/// `POST /api/ai/scan-timeline-stream` 的模型流。
///
/// 每解析出一条记录就通过 `tx` 发送一帧 SSE（记录本身就是帧 JSON），
/// 结束时由上层补 `{done:true}`。
pub(crate) async fn stream_timeline_events(
    client: &AiClient,
    input: &ScannerInput,
    tx: &mpsc::Sender<String>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), ScanStreamError> {
    let messages = vec![
        ChatMessage::system(TIMELINE_STREAM_SYSTEM_PROMPT),
        ChatMessage::user(build_timeline_stream_user_prompt(input)),
    ];
    let options = ChatOptions {
        temperature: Some(0.3),
        max_tokens: Some(SCAN_STREAM_MAX_TOKENS),
        ..ChatOptions::default()
    };

    let mut stream = Box::pin(client.complete_stream_with_options(messages, options));
    let mut parser = JsonObjectStreamParser::new();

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
                for value in parser.push(&delta) {
                    dispatch_scan_record(&value, input, tx).await?;
                }
            }
            Ok(StreamEvent::Done) => break,
            Ok(_) => {}
            Err(error) => return Err(ScanStreamError::Upstream(error.to_string())),
        }
    }

    let (values, _rest) = parser.flush();
    for value in values {
        dispatch_scan_record(&value, input, tx).await?;
    }
    Ok(())
}

async fn dispatch_scan_record(
    value: &Value,
    input: &ScannerInput,
    tx: &mpsc::Sender<String>,
) -> Result<(), ScanStreamError> {
    if let Some(record) = parse_scan_record(
        value,
        input.chapter_order,
        Some(&input.chapter_content),
    ) {
        send_value(tx, &record).await?;
    }
    Ok(())
}

pub(crate) async fn send_value(
    tx: &mpsc::Sender<String>,
    value: &Value,
) -> Result<(), ScanStreamError> {
    tx.send(crate::chat::encode_sse(value))
        .await
        .map_err(|_| ScanStreamError::Closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAPTER: &str = "陈星推开藏经阁的木门，月光落在第三排书架上。\n\
他伸手抽出那卷泛黄的残卷，指尖微微发抖。\n\
守阁长老忽然出现在身后，喝道：\"谁在那里？\"\n\
陈星转身就跑，却在门口被两名弟子拦住。";

    fn collect(chunks: &[&str]) -> Vec<Value> {
        let mut parser = JsonObjectStreamParser::new();
        let mut values = Vec::new();
        for chunk in chunks {
            values.extend(parser.push(chunk));
        }
        let (tail, _) = parser.flush();
        values.extend(tail);
        values
    }

    fn chunk_every(text: &str, size: usize) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        chars.chunks(size).map(|c| c.iter().collect()).collect()
    }

    #[test]
    fn keeps_unclosed_tail_for_next_chunk() {
        let mut parser = JsonObjectStreamParser::new();
        let values = parser.push("前言{\"title\":\"陈星夜探");
        assert!(values.is_empty());
        let (values, rest) = parser.flush();
        assert!(values.is_empty());
        assert_eq!(rest, "{\"title\":\"陈星夜探");
    }

    #[test]
    fn skips_code_fences_and_explanation() {
        let values = collect(&["结果如下：\n```json\n{\"title\":\"A\",\"description\":\"d\"}\n```\n以上。"]);
        assert_eq!(values, vec![json!({"title":"A","description":"d"})]);
    }

    #[test]
    fn parses_multiple_objects_and_arrays() {
        let values = collect(&["[{\"title\":\"A\"},{\"title\":\"B\"}]"]);
        assert_eq!(values.len(), 2);
    }

    #[test]
    fn recovers_nested_object_from_missing_outer_brace() {
        let values = collect(&["{\"bad\": {\"title\":\"可恢复事件\",\"description\":\"d\"}"]);
        assert_eq!(values[0]["title"], json!("可恢复事件"));
    }

    #[test]
    fn parses_char_by_char_with_braces_and_escapes() {
        let raw = serde_json::to_string(&json!({
            "entityType": "character",
            "name": "陈{星}",
            "description": "他说\"好\"",
            "context": "路径 C:\\tmp",
        }))
        .unwrap();
        let chunks: Vec<String> = raw.chars().map(|c| c.to_string()).collect();
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let values = collect(&refs);
        assert_eq!(values[0]["name"], json!("陈{星}"));
    }

    #[test]
    fn dispatches_records_in_legacy_order() {
        assert_eq!(
            parse_scan_record(
                &json!({"entityType":"character","name":"陈星","title":"抢注"}),
                3,
                Some(CHAPTER)
            )
            .unwrap()["entityType"],
            json!("character")
        );
        assert_eq!(
            parse_scan_record(
                &json!({"aliasType":"alias_match","primaryName":"陈星","aliases":["星儿"]}),
                3,
                Some(CHAPTER)
            )
            .unwrap()["aliasType"],
            json!("alias_match")
        );
        assert_eq!(
            parse_scan_record(
                &json!({"transferType":"item_transfer","itemName":"残卷","action":"gained"}),
                3,
                Some(CHAPTER)
            )
            .unwrap()["transferType"],
            json!("item_transfer")
        );
        assert_eq!(
            parse_scan_record(&json!({"title":"陈星夜探藏经阁","description":"d"}), 3, Some(CHAPTER))
                .unwrap()["chapterOrder"],
            json!(3)
        );
        assert!(parse_scan_record(&json!({"foo":"bar"}), 3, Some(CHAPTER)).is_none());
        assert!(parse_scan_record(&json!(null), 3, Some(CHAPTER)).is_none());
    }

    #[test]
    fn credit_transaction_forces_chapter_and_gift_amount() {
        let record = parse_scan_record(
            &json!({
                "creditType":"credit_transaction",
                "action":"spend",
                "characterName":"陈星",
                "amount":500,
                "reason":"兑换基础剑法",
                "chapterOrder":99
            }),
            3,
            Some(CHAPTER),
        )
        .unwrap();
        assert_eq!(record["chapterOrder"], json!(3));
        assert_eq!(record["amount"], json!(500));

        let gift = parse_scan_record(
            &json!({
                "creditType":"credit_transaction",
                "action":"gift",
                "characterName":"陈星",
                "amount":100,
                "itemName":"令牌"
            }),
            2,
            Some(CHAPTER),
        )
        .unwrap();
        assert_eq!(gift["amount"], json!(0));

        assert!(parse_scan_record(
            &json!({"creditType":"credit_transaction","action":"spend","characterName":"","amount":1}),
            2,
            Some(CHAPTER)
        )
        .is_none());
        assert!(parse_scan_record(
            &json!({"creditType":"credit_transaction","action":"spend","characterName":"陈星","amount":0}),
            2,
            Some(CHAPTER)
        )
        .is_none());
    }

    #[test]
    fn system_bind_validation() {
        let record = parse_scan_record(
            &json!({"bindType":"system_bind","characterName":"林晚","systemName":"「人生模拟器」","action":"bind","context":"绑定成功"}),
            1,
            Some(CHAPTER),
        )
        .unwrap();
        assert_eq!(record["systemName"], json!("人生模拟器"));
        assert!(parse_scan_record(
            &json!({"bindType":"system_bind","characterName":""}),
            1,
            Some(CHAPTER)
        )
        .is_none());
        assert!(parse_scan_record(
            &json!({"bindType":"system_bind","characterName":"系统"}),
            1,
            Some(CHAPTER)
        )
        .is_none());
        assert_eq!(
            parse_scan_record(&json!({"bindType":"system_bind","characterName":"林晚"}), 1, None)
                .unwrap()["action"],
            json!("bind")
        );
    }

    #[test]
    fn relation_requires_verbatim_evidence() {
        let base = json!({
            "assertionType":"location_relation",
            "subject":"藏经阁",
            "object":"陈星",
            "type":"位于"
        });
        assert!(parse_scan_record(&base, 3, Some(CHAPTER)).is_some());

        let fabricated = json!({
            "assertionType":"location_relation",
            "subject":"藏经阁",
            "object":"陈星",
            "type":"位于",
            "context":"藏经阁里空无一人"
        });
        assert!(parse_scan_record(&fabricated, 3, Some(CHAPTER)).is_none());

        let good_context = json!({
            "assertionType":"location_relation",
            "subject":"藏经阁",
            "object":"陈星",
            "type":"位于",
            "context":"陈星推开藏经阁的木门"
        });
        assert!(parse_scan_record(&good_context, 3, Some(CHAPTER)).is_some());

        let missing_subject = json!({
            "assertionType":"character_relation",
            "subject":"陈星",
            "object":"王五",
            "type":"师徒"
        });
        assert!(parse_scan_record(&missing_subject, 3, Some(CHAPTER)).is_none());
        assert!(parse_scan_record(
            &json!({"assertionType":"character_relation","subject":"陈星","object":"陈星","type":"师徒"}),
            3,
            Some(CHAPTER)
        )
        .is_none());
    }

    #[test]
    fn timeline_event_quote_and_names_are_validated() {
        let good = parse_scan_record(
            &json!({
                "title":"陈星推开木门",
                "description":"陈星推开藏经阁木门，抽出残卷。",
                "type":"event",
                "characterNames":["陈星","王五"],
                "quote":"陈星推开藏经阁的木门"
            }),
            3,
            Some(CHAPTER),
        )
        .unwrap();
        assert_eq!(good["characterNames"], json!(["陈星"]));
        assert_eq!(good["quote"], json!("陈星推开藏经阁的木门"));

        let fabricated = json!({
            "title":"陈星偷走残卷",
            "description":"陈星偷走残卷。",
            "characterNames":["陈星"],
            "quote":"陈星偷走残卷"
        });
        assert!(parse_scan_record(&fabricated, 3, Some(CHAPTER)).is_none());

        // 没给 quote 不判伪。
        assert!(parse_scan_record(&json!({"title":"普通事件","description":"d"}), 3, Some(CHAPTER))
            .is_some());
    }

    #[test]
    fn sanitize_quote_cases() {
        assert_eq!(
            sanitize_keyword_quote(&json!("陈星推开藏经阁的木门"), CHAPTER).as_deref(),
            Some("陈星推开藏经阁的木门")
        );
        assert_eq!(
            sanitize_keyword_quote(&json!("陈星 推开 藏经阁的木门"), CHAPTER).as_deref(),
            Some("陈星 推开 藏经阁的木门")
        );
        assert!(sanitize_keyword_quote(&json!("陈星潜入藏经阁偷走残卷"), CHAPTER).is_none());
        assert!(sanitize_keyword_quote(&json!("陈星"), CHAPTER).is_none());
    }

    #[test]
    fn parser_survives_arbitrary_chunk_boundaries() {
        let text = [
            "{\"entityType\":\"character\",\"name\":\"陈星\",\"description\":\"少年\",\"context\":\"陈星推开门\"}",
            "{\"aliasType\":\"alias_match\",\"primaryName\":\"陈星\",\"aliases\":[\"星儿\"],\"context\":\"星儿唤他\"}",
        ]
        .join("\n");
        let chunks = chunk_every(&text, 9);
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let values = collect(&refs);
        assert_eq!(values.len(), 2);
        assert_eq!(values[0]["name"], json!("陈星"));
        assert_eq!(values[1]["primaryName"], json!("陈星"));
    }

    #[test]
    fn a_bad_object_does_not_swallow_following_records() {
        let text = [
            "{\"foo\":\"bar\"}",
            "{\"entityType\":\"item\",\"name\":\"残卷\",\"itemType\":\"scroll\"}",
            "{\"title\":\"陈星夜探藏经阁\",\"description\":\"d\"}",
        ]
        .join("\n");
        let values = collect(&[&text]);
        let records: Vec<Value> = values
            .iter()
            .filter_map(|value| parse_scan_record(value, 3, Some(CHAPTER)))
            .collect();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["entityType"], json!("item"));
        assert_eq!(records[1]["title"], json!("陈星夜探藏经阁"));
    }
}

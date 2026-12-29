//! 扫描类端点：章节扫描 / 角色算法扫描 / 地点算法扫描 / 流式时间线扫描 / 关键词提取。
//!
//! 逐字移植自 `apps/server/src/modules/ai.ts`：
//!   - `POST /api/ai/scan`（386–410 行）
//!   - `POST /api/ai/scan-timeline-stream`（411–506 行）
//!   - `POST /api/ai/extract-events-stream`（507–578 行）
//!
//! 以及 `apps/server/src/ai/agents/scanner-agent.ts` 的 `runScanner` /
//! `streamTimelineEvents` / `streamEventsByKeyword`。SSE 帧格式与心跳复用
//! `chat.rs` 的实现：`data: {json}\n\n` + 15s `: keepalive`，成功结束 `{done:true}`，
//! 出错 `{error:true,message}`（错误信息脱敏），客户端断开时中止上游请求。
//! `scan-characters` / `scan-locations` 的确定性算法与后处理为本项目扩展，
//! 分别见 `character_scan.rs`、`location_scan.rs` 与 `location_filter.rs`。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use novel_ai::{ChatMessage, ChatOptions};
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};

use crate::chat::{
    build_client, encode_sse, feature_frozen, guard_ai_call, heartbeat_loop, js_len,
    resolve_authorized_project, sse_response, success_json,
};
use crate::character_scan::{
    filter_scan_characters, parse_existing_characters, scan_characters as scan_characters_algorithm,
};
use crate::extract::{stream_events_by_keyword, KeywordExtractInput};
use crate::location_filter::filter_scan_locations;
use crate::location_scan::scan_locations as scan_locations_algorithm;
use crate::prompts_analysis::{js_or, js_truthy};
use crate::scan_prompts::SCAN_SYSTEM_PROMPT;
use crate::scanner::{stream_timeline_events, ScanStreamError, ScannerInput};
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/scan", post(scan))
        .route("/api/ai/scan-characters", post(scan_characters))
        .route("/api/ai/scan-locations", post(scan_locations))
        .route("/api/ai/scan-timeline-stream", post(scan_timeline_stream))
        .route("/api/ai/extract-events-stream", post(extract_events_stream))
}

// ============================================================
// 请求体（对应 scanSchema / extractEventsSchema）
// ============================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanRequest {
    chapter_content: String,
    chapter_title: String,
    chapter_order: i64,
    project_name: String,
    #[serde(default)]
    previous_summary: Option<String>,
    #[serde(default)]
    existing_entities: Option<String>,
    /// 用 `Value` 接收以区分「缺失 / null / 非字符串」，对齐 zod 的 `.uuid().optional()`。
    #[serde(default)]
    project_id: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocationScanRequest {
    chapter_content: String,
    #[serde(default)]
    chapter_order: i64,
    #[serde(default)]
    existing_entities: Option<String>,
    #[serde(default)]
    project_id: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CharacterScanRequest {
    chapter_content: String,
    #[serde(default)]
    chapter_order: i64,
    #[serde(default)]
    existing_characters: Option<Value>,
    #[serde(default)]
    project_id: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtractEventsRequest {
    chapter_content: String,
    chapter_title: String,
    chapter_order: i64,
    keyword: String,
    #[serde(default)]
    keyword_aliases: Option<Vec<String>>,
    #[serde(default)]
    project_id: Option<Value>,
}

fn parse_json<T: for<'de> Deserialize<'de>>(body: &Bytes, label: &str) -> AppResult<T> {
    serde_json::from_slice(body)
        .map_err(|error| AppError::bad_request(format!("{label}: {error}")))
}

/// 复刻 zod `z.string().uuid()` 的格式校验。
fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        match index {
            8 | 13 | 18 | 23 => {
                if *byte != b'-' {
                    return false;
                }
            }
            _ => {
                if !byte.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

fn parse_project_id(value: Option<&Value>, required: bool) -> AppResult<Option<String>> {
    match value {
        None if required => Err(AppError::bad_request("缺少 projectId")),
        None => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if is_uuid(trimmed) {
                Ok(Some(trimmed.to_string()))
            } else {
                Err(AppError::bad_request("projectId 必须是合法的 UUID"))
            }
        }
        Some(_) => Err(AppError::bad_request("projectId 必须是合法的 UUID")),
    }
}

fn validate_scan(request: &ScanRequest) -> AppResult<()> {
    if request.chapter_content.is_empty() {
        return Err(AppError::bad_request("章节内容不能为空"));
    }
    if js_len(&request.chapter_content) > 500_000 {
        return Err(AppError::bad_request("chapterContent 长度不能超过 500000"));
    }
    if request.chapter_order < 0 {
        return Err(AppError::bad_request("chapterOrder 不能为负数"));
    }
    Ok(())
}

fn validate_location_scan(request: &LocationScanRequest) -> AppResult<()> {
    if request.chapter_content.is_empty() {
        return Err(AppError::bad_request("章节内容不能为空"));
    }
    if js_len(&request.chapter_content) > 500_000 {
        return Err(AppError::bad_request("chapterContent 长度不能超过 500000"));
    }
    if request.chapter_order < 0 {
        return Err(AppError::bad_request("chapterOrder 不能为负数"));
    }
    Ok(())
}

fn validate_character_scan(request: &CharacterScanRequest) -> AppResult<()> {
    if request.chapter_content.trim().is_empty() {
        return Err(AppError::bad_request("章节内容不能为空"));
    }
    if js_len(&request.chapter_content) > 500_000 {
        return Err(AppError::bad_request("chapterContent 长度不能超过 500000"));
    }
    if request.chapter_order < 0 {
        return Err(AppError::bad_request("chapterOrder 不能为负数"));
    }
    Ok(())
}

fn validate_extract(request: &ExtractEventsRequest) -> AppResult<()> {
    if request.chapter_content.is_empty() {
        return Err(AppError::bad_request("章节内容不能为空"));
    }
    if request.chapter_order < 0 {
        return Err(AppError::bad_request("chapterOrder 不能为负数"));
    }
    if request.keyword.is_empty() {
        return Err(AppError::bad_request("关键词不能为空"));
    }
    if let Some(aliases) = &request.keyword_aliases {
        if aliases.len() > 10 {
            return Err(AppError::bad_request("keywordAliases 最多 10 个"));
        }
    }
    Ok(())
}

// ============================================================
// POST /api/ai/scan
// ============================================================

const SCAN_MAX_TOKENS: u32 = 8192;

/// 对应 TS `buildUserPrompt`。
fn build_scan_user_prompt(input: &ScannerInput) -> String {
    let previous_summary = input
        .previous_summary
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or("无");
    let existing = input
        .existing_entities
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format!("\n已有实体列表：\n{value}"))
        .unwrap_or_default();

    [
        "请分析以下章节内容：".to_string(),
        String::new(),
        input.chapter_content.clone(),
        String::new(),
        "章节信息：".to_string(),
        format!("- 章节标题：{}", input.chapter_title),
        format!("- 章节序号：{}", input.chapter_order),
        format!("- 所属项目：{}", input.project_name),
        format!("- 前一章节摘要：{previous_summary}"),
        existing,
    ]
    .join("\n")
}

/// 在 TS `buildOutputFormatSection` 基础上扩展角色别名字段。
const SCAN_OUTPUT_FORMAT_SECTION: &str = r#"
请按以下 JSON 格式输出分析结果（只输出 JSON，不要包含其他文字）：

{
  "entities": [
    {
      "type": "character|item|location",
      "name": "string",
      "description": "string",
      "aliases": ["string（仅 character 可选：必须逐字出自原文且上下文能证明是同一人）"],
      "context": "string（location 必填：逐字摘录包含该地名的原文句子或短语；character/item 可省略）",
      "mentioned": true/false,
      "active": true/false
    }
  ],
  "aliasMatches": [
    {
      "aliasType": "alias_match",
      "primaryName": "已有角色的规范名（必须逐字出自原文或已有角色列表）",
      "aliases": ["原文有据的新别名"],
      "context": "原文依据"
    }
  ],
  "events": [
    {
      "title": "事件简短标题（15字以内）",
      "description": "事件详细描述（具体发生了什么）",
      "type": "event|foreshadow|state_change",
      "characterNames": ["涉及角色名称（用角色在文中的名字）"],
      "chapterOrder": 章节序号(数字),
      "timestamp": "故事内时间（自由文本，如无则留空字符串）"
    }
  ],
  "stateChanges": [
    {
      "entityType": "character|item|location",
      "entityId": "string",
      "attribute": "string",
      "oldValue": "string",
      "newValue": "string",
      "context": "string"
    }
  ],
  "foreshadows": [
    {
      "type": "identity|motivation|relation|trauma|turning|fate",
      "description": "string",
      "context": "string",
      "confidence": 0.0-1.0
    }
  ],
  "consistencyIssues": [
    {
      "type": "character|item|location|timeline|plot",
      "description": "string",
      "severity": "low|medium|high"
    }
  ],
  "themes": ["string"],
  "tone": "string",
  "keyLines": ["string"]
}"#;

fn scan_events_from_parsed(parsed: &Value, chapter_order: i64) -> Vec<Value> {
    let mut result = Vec::new();

    // 1) 优先取 events 数组。
    if let Some(items) = parsed.get("events").and_then(Value::as_array) {
        for item in items {
            let Some(event) = item.as_object() else {
                continue;
            };
            let title = event
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if title.is_empty() {
                continue;
            }
            let names_value = match event.get("characterNames") {
                Some(value) if !value.is_null() => Some(value),
                _ => event.get("participants"),
            };
            let mut out = serde_json::Map::new();
            out.insert("title".into(), json!(title));
            out.insert(
                "description".into(),
                json!(event.get("description").and_then(Value::as_str).unwrap_or("")),
            );
            out.insert(
                "type".into(),
                json!(crate::scanner::normalize_event_type(event.get("type"))),
            );
            out.insert(
                "characterNames".into(),
                json!(crate::scanner::normalize_string_array(names_value)),
            );
            out.insert(
                "chapterOrder".into(),
                event
                    .get("chapterOrder")
                    .filter(|value| value.is_number())
                    .cloned()
                    .unwrap_or_else(|| json!(chapter_order)),
            );
            if let Some(timestamp) = event
                .get("timestamp")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                out.insert("timestamp".into(), json!(timestamp));
            }
            result.push(Value::Object(out));
        }
    }

    // 2) 兜底：从 entities 中提取 type='event' 项（旧格式兼容）。
    if let Some(items) = parsed.get("entities").and_then(Value::as_array) {
        for item in items {
            let Some(entity) = item.as_object() else {
                continue;
            };
            if entity.get("type").and_then(Value::as_str) != Some("event") {
                continue;
            }
            let title = entity
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if title.is_empty() {
                continue;
            }
            if result
                .iter()
                .any(|existing| existing.get("title").and_then(Value::as_str) == Some(title))
            {
                continue;
            }
            let mut out = serde_json::Map::new();
            out.insert("title".into(), json!(title));
            out.insert(
                "description".into(),
                json!(entity.get("description").and_then(Value::as_str).unwrap_or("")),
            );
            out.insert("type".into(), json!("event"));
            out.insert("characterNames".into(), json!([]));
            out.insert("chapterOrder".into(), json!(chapter_order));
            result.push(Value::Object(out));
        }
    }

    result
}

/// `runScanner` 的返回组装（保持 TS 的 `|| default` 语义）。
fn scan_result_from_parsed(parsed: &Value, chapter_order: i64) -> Value {
    let events = scan_events_from_parsed(parsed, chapter_order);
    let entities: Vec<Value> = parsed
        .get("entities")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| {
                    if !js_truthy(item) {
                        return false;
                    }
                    match item.as_object() {
                        Some(object) => {
                            object.get("type").and_then(Value::as_str) != Some("event")
                        }
                        None => true,
                    }
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    json!({
        "entities": entities,
        "aliasMatches": parsed
            .get("aliasMatches")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        "events": events,
        "stateChanges": js_or(parsed.get("stateChanges"), json!([])),
        "foreshadows": js_or(parsed.get("foreshadows"), json!([])),
        "consistencyIssues": js_or(parsed.get("consistencyIssues"), json!([])),
        "themes": js_or(parsed.get("themes"), json!([])),
        "tone": js_or(parsed.get("tone"), json!("")),
        "keyLines": js_or(parsed.get("keyLines"), json!([])),
    })
}

async fn scan(
    State(state): State<AiApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: ScanRequest = parse_json(&body, "请求体校验失败")?;
    validate_scan(&request)?;

    if feature_frozen(&state, &user_id, "scanner").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let project_id = parse_project_id(request.project_id.as_ref(), false)?;
    resolve_authorized_project(&state, &headers, project_id.as_deref(), false).await?;

    let client = build_client(&state, &user_id).await?;
    let input = ScannerInput {
        chapter_content: request.chapter_content,
        chapter_title: request.chapter_title,
        chapter_order: request.chapter_order,
        project_name: request.project_name,
        previous_summary: request.previous_summary,
        existing_entities: request.existing_entities,
    };

    let messages = vec![
        ChatMessage::system(SCAN_SYSTEM_PROMPT),
        ChatMessage::user(format!(
            "{}\n\n{}",
            build_scan_user_prompt(&input),
            SCAN_OUTPUT_FORMAT_SECTION
        )),
    ];
    let options = ChatOptions {
        temperature: Some(0.3),
        max_tokens: Some(SCAN_MAX_TOKENS),
        ..ChatOptions::default()
    };
    let response = client
        .complete_chat(messages, options)
        .await
        .map_err(|error| AppError::internal(error.to_string()))?;
    let parsed = crate::prompts::parse_agent_json(
        response.content.as_deref().unwrap_or_default(),
        "ScannerAgent",
    )?;
    let mut data = scan_result_from_parsed(&parsed, input.chapter_order);
    filter_scan_locations(
        &mut data,
        &input.chapter_content,
        input.existing_entities.as_deref(),
    );
    filter_scan_characters(
        &mut data,
        &input.chapter_content,
        input.existing_entities.as_deref(),
    );

    Ok(success_json(
        json!({ "success": true, "data": data }),
        &outcome,
    ))
}

async fn scan_locations(
    State(state): State<AiApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let request: LocationScanRequest = parse_json(&body, "请求体校验失败")?;
    validate_location_scan(&request)?;

    if feature_frozen(&state, &user_id, "scanner").await {
        return Ok(Json(json!({ "skipped": true, "reason": "功能已关闭" })).into_response());
    }

    let project_id = parse_project_id(request.project_id.as_ref(), false)?;
    resolve_authorized_project(&state, &headers, project_id.as_deref(), false).await?;

    // 章节正文通常以 Tiptap HTML 存储；调用方若未先转纯文本，这里兜底剥离标签，
    // 避免 `name` / `description` 里混入 `<p>` 等标记（前端正常会先 html_to_text）。
    let chapter_content = novel_ai_tools::html_to_text(&request.chapter_content);
    let entities: Vec<Value> = scan_locations_algorithm(
        &chapter_content,
        request.existing_entities.as_deref(),
    )
    .into_iter()
    .map(|candidate| {
        json!({
            "type": "location",
            "name": candidate.name,
            "description": candidate.description,
            "mentioned": true,
            "active": true
        })
    })
    .collect();

    Ok(Json(json!({
        "success": true,
        "data": { "entities": entities }
    }))
    .into_response())
}

async fn scan_characters(
    State(state): State<AiApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let request: CharacterScanRequest = parse_json(&body, "请求体校验失败")?;
    validate_character_scan(&request)?;

    if feature_frozen(&state, &user_id, "scanner").await {
        return Ok(Json(json!({ "skipped": true, "reason": "功能已关闭" })).into_response());
    }

    let project_id = parse_project_id(request.project_id.as_ref(), false)?;
    resolve_authorized_project(&state, &headers, project_id.as_deref(), false).await?;

    let chapter_content = novel_ai_tools::html_to_text(&request.chapter_content);
    let existing = parse_existing_characters(request.existing_characters.as_ref());
    let result = scan_characters_algorithm(&chapter_content, &existing);
    let entities: Vec<Value> = result
        .entities
        .into_iter()
        .map(|candidate| {
            json!({
                "type": "character",
                "name": candidate.name,
                "description": candidate.description,
                "aliases": candidate.aliases,
                "mentioned": true,
                "active": true
            })
        })
        .collect();
    let alias_matches: Vec<Value> = result
        .alias_matches
        .into_iter()
        .map(|candidate| {
            json!({
                "aliasType": "alias_match",
                "primaryName": candidate.primary_name,
                "aliases": candidate.aliases,
                "context": candidate.context
            })
        })
        .collect();

    Ok(Json(json!({
        "success": true,
        "data": {
            "entities": entities,
            "aliasMatches": alias_matches
        }
    }))
    .into_response())
}

// ============================================================
// SSE 公共
// ============================================================

fn stream_error_message(message: &str, fallback: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("abort") || message.contains("取消") {
        "请求已取消".to_string()
    } else {
        fallback.to_string()
    }
}

/// 启动扫描任务：15s 心跳、成功 `{done:true}`、失败 `{error:true,message}`。
fn spawn_scan_task<F, Fut>(
    tx: mpsc::Sender<String>,
    cancel: watch::Receiver<bool>,
    fallback: &'static str,
    task: F,
) where
    F: FnOnce(mpsc::Sender<String>, watch::Receiver<bool>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), ScanStreamError>> + Send + 'static,
{
    tokio::spawn(async move {
        let heartbeat = tokio::spawn(heartbeat_loop(tx.clone()));
        let result = task(tx.clone(), cancel).await;
        heartbeat.abort();
        match result {
            Ok(()) => {
                let _ = tx.send(encode_sse(&json!({ "done": true }))).await;
            }
            Err(ScanStreamError::Closed) => {}
            Err(ScanStreamError::Upstream(message)) => {
                tracing::warn!(error = %message, "[scan-stream] 流式扫描失败");
                let _ = tx
                    .send(encode_sse(&json!({
                        "error": true,
                        "message": stream_error_message(&message, fallback),
                    })))
                    .await;
            }
        }
    });
}

// ============================================================
// POST /api/ai/scan-timeline-stream
// ============================================================

async fn scan_timeline_stream(
    State(state): State<AiApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: ScanRequest = parse_json(&body, "请求体校验失败")?;
    validate_scan(&request)?;

    if feature_frozen(&state, &user_id, "scanner").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let project_id = parse_project_id(request.project_id.as_ref(), true)?;
    resolve_authorized_project(&state, &headers, project_id.as_deref(), true).await?;

    let client = build_client(&state, &user_id).await?;
    let input = ScannerInput {
        chapter_content: request.chapter_content,
        chapter_title: request.chapter_title,
        chapter_order: request.chapter_order,
        project_name: request.project_name,
        previous_summary: request.previous_summary,
        existing_entities: request.existing_entities,
    };

    let (tx, rx) = mpsc::channel::<String>(64);
    let (cancel_tx, cancel_rx) = watch::channel(false);
    spawn_scan_task(tx, cancel_rx, "流式扫描失败", move |tx, mut cancel| async move {
        stream_timeline_events(&client, &input, &tx, &mut cancel).await
    });

    Ok(sse_response(rx, cancel_tx, false))
}

// ============================================================
// POST /api/ai/extract-events-stream
// ============================================================

async fn extract_events_stream(
    State(state): State<AiApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: ExtractEventsRequest = parse_json(&body, "请求体校验失败")?;
    validate_extract(&request)?;

    if feature_frozen(&state, &user_id, "scanner").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let project_id = parse_project_id(request.project_id.as_ref(), true)?;
    resolve_authorized_project(&state, &headers, project_id.as_deref(), true).await?;

    let client = build_client(&state, &user_id).await?;
    let input = KeywordExtractInput {
        chapter_content: request.chapter_content,
        chapter_title: request.chapter_title,
        chapter_order: request.chapter_order,
        keyword: request.keyword,
        keyword_aliases: request.keyword_aliases,
    };

    let (tx, rx) = mpsc::channel::<String>(64);
    let (cancel_tx, cancel_rx) = watch::channel(false);
    spawn_scan_task(tx, cancel_rx, "提取失败", move |tx, mut cancel| async move {
        stream_events_by_keyword(&client, &input, &tx, &mut cancel).await
    });

    Ok(sse_response(rx, cancel_tx, false))
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_frames_match_hono_shape() {
        assert_eq!(
            encode_sse(&json!({ "done": true })),
            "data: {\"done\":true}\n\n"
        );
        assert_eq!(
            encode_sse(&json!({ "error": true, "message": "流式扫描失败" })),
            "data: {\"error\":true,\"message\":\"流式扫描失败\"}\n\n"
        );
    }

    #[test]
    fn uuid_format_matches_zod() {
        assert!(is_uuid("123e4567-e89b-12d3-a456-426614174000"));
        assert!(!is_uuid("123e4567e89b12d3a456426614174000"));
        assert!(!is_uuid("123e4567-e89b-12d3-a456-42661417400z"));
        assert!(!is_uuid(""));
    }

    #[test]
    fn scan_output_format_is_embedded_with_leading_newline() {
        assert!(SCAN_OUTPUT_FORMAT_SECTION.starts_with('\n'));
        assert!(SCAN_OUTPUT_FORMAT_SECTION.contains("\"keyLines\""));
        assert!(SCAN_OUTPUT_FORMAT_SECTION.contains("\"context\": \"string\""));
        assert!(SCAN_OUTPUT_FORMAT_SECTION.contains("location 必填"));
    }

    #[test]
    fn scan_prompt_defaults_previous_summary_to_none_marker() {
        let input = ScannerInput {
            chapter_content: "正文".into(),
            chapter_title: "第一章".into(),
            chapter_order: 1,
            project_name: "项目".into(),
            previous_summary: Some(String::new()),
            existing_entities: None,
        };
        let prompt = build_scan_user_prompt(&input);
        assert!(prompt.contains("- 前一章节摘要：无"));
        assert!(!prompt.contains("已有实体列表"));
    }

    #[test]
    fn scan_request_keeps_required_chapter_metadata() {
        let missing_title = serde_json::from_value::<ScanRequest>(json!({
            "chapterContent": "正文",
            "chapterOrder": 1,
            "projectName": "项目"
        }));
        assert!(missing_title.is_err());

        let missing_order = serde_json::from_value::<ScanRequest>(json!({
            "chapterContent": "正文",
            "chapterTitle": "标题",
            "projectName": "项目"
        }));
        assert!(missing_order.is_err());

        let missing_project_name = serde_json::from_value::<ScanRequest>(json!({
            "chapterContent": "正文",
            "chapterTitle": "标题",
            "chapterOrder": 1
        }));
        assert!(missing_project_name.is_err());
    }

    #[test]
    fn location_scan_request_defaults_optional_metadata() {
        let request = serde_json::from_value::<LocationScanRequest>(json!({
            "chapterContent": "正文"
        }))
        .unwrap();
        assert_eq!(request.chapter_content, "正文");
        assert_eq!(request.chapter_order, 0);
        assert!(request.existing_entities.is_none());
        assert!(request.project_id.is_none());
    }

    #[test]
    fn scan_result_extracts_events_and_filters_entity_events() {
        let parsed = json!({
            "entities": [
                {"type":"character","name":"陈星"},
                {"type":"event","name":"旧格式事件","description":"d"},
                {"type":"item","name":"残卷"}
            ],
            "events": [
                {"title":" 事件A ","description":"描述","type":"bogus",
                 "characterNames":["陈星", 1], "chapterOrder":9},
                {"title":"","description":"空标题"}
            ],
            "themes": ["主题"],
            "tone": ""
        });
        let result = scan_result_from_parsed(&parsed, 3);
        assert_eq!(result["entities"].as_array().unwrap().len(), 2);
        let events = result["events"].as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["title"], json!("事件A"));
        assert_eq!(events[0]["type"], json!("event"));
        assert_eq!(events[0]["characterNames"], json!(["陈星"]));
        assert_eq!(events[0]["chapterOrder"], json!(9));
        assert_eq!(events[1]["title"], json!("旧格式事件"));
        assert_eq!(events[1]["chapterOrder"], json!(3));
        assert_eq!(result["stateChanges"], json!([]));
        assert_eq!(result["tone"], json!(""));
        assert_eq!(result["themes"], json!(["主题"]));
    }

    #[test]
    fn scan_result_prefers_events_and_dedupes_fallback_titles() {
        let parsed = json!({
            "events": [{"title":"重复事件","description":"a"}],
            "entities": [{"type":"event","name":"重复事件"},{"type":"event","name":"新事件"}]
        });
        let result = scan_result_from_parsed(&parsed, 1);
        let titles: Vec<&str> = result["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["重复事件", "新事件"]);
    }
}

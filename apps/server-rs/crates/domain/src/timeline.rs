//! 时间线（timeline_events）路由：与 TS `modules/timeline.ts` + `timeline-service.ts`
//! 以及 `event-dedupe-service.ts` 对齐。
//!
//! 已覆盖：列表（按 order 升序）、详情、创建、更新（含 PUT upsert、chapter 显式 null）、
//! 删除、`POST /api/timeline/dedupe` 事件去重。
//! 删除为硬删除（TS service）。
//!
//! 与 TS 的已知差异：TS 用 zod 校验，失败时返回 `VALIDATION_ERROR`；本实现统一返回
//! 400 `BAD_REQUEST` + 中文提示。去重相似度的文本长度按 Unicode 标量计数（TS 按 UTF-16
//! 码元），仅影响非 BMP 字符（如 emoji）的边界情况。

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;

use crate::common;
use crate::AppState;

const TIMELINE_TYPES: [&str; 3] = ["event", "foreshadow", "state_change"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/timeline/projects/{project_id}", get(list_events))
        .route("/api/timeline", post(create_event))
        .route("/api/timeline/dedupe", post(dedupe_events))
        .route(
            "/api/timeline/{id}",
            get(get_event).put(update_event).delete(delete_event),
        )
}

#[derive(Debug, FromRow)]
struct TimelineRow {
    id: String,
    project_id: String,
    title: String,
    description: Option<String>,
    chapter: Option<i64>,
    timestamp: Option<String>,
    #[sqlx(rename = "order")]
    order: i64,
    character_ids: Option<String>,
    #[sqlx(rename = "type")]
    event_type: String,
    color: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TimelineEvent {
    id: String,
    project_id: String,
    title: String,
    description: Option<String>,
    chapter: Option<i64>,
    timestamp: Option<String>,
    order: i64,
    character_ids: Value,
    #[serde(rename = "type")]
    event_type: String,
    color: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<TimelineRow> for TimelineEvent {
    fn from(row: TimelineRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            title: row.title,
            description: row.description,
            chapter: row.chapter,
            timestamp: row.timestamp,
            order: row.order,
            character_ids: common::parse_json_array(&row.character_ids),
            event_type: row.event_type,
            color: row.color,
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_TIMELINE: &str = "SELECT id, project_id, title, description, chapter, timestamp, \
     \"order\", character_ids, type, color, created_at, updated_at FROM timeline_events";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(default, deserialize_with = "common::double_option")]
    pub chapter: Option<Option<i64>>,
    pub timestamp: Option<String>,
    pub order: Option<i64>,
    pub character_ids: Option<Value>,
    #[serde(rename = "type")]
    pub event_type: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DedupeInput {
    pub threshold: Option<f64>,
}

async fn list_events(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let data = load_all(&pool, &project_id).await?;
    Ok(Json(json!({ "data": data })))
}

async fn get_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_event(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("时间线事件不存在"))?;
    Ok(Json(json!({ "data": TimelineEvent::from(row) })))
}

async fn create_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TimelineInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    if body
        .project_id
        .as_deref()
        .map(|value| value.is_empty())
        .unwrap_or(true)
    {
        return Err(AppError::bad_request("projectId 不能为空"));
    }
    let event_type = require_type(&body)?;
    let title = require_title(&body)?;
    let order = require_order(&body)?;
    validate_chapter(&body)?;
    validate_json_fields(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_event(&pool, &id, &project_id, &event_type, &title, order, &body).await?;
    let row = fetch_event(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("时间线事件写入后读取失败"))?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": TimelineEvent::from(row) })),
    ))
}

async fn update_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<TimelineInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_event(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则按完整 create 语义再校验一次（缺必填 → 400），与 TS 一致。
        let event_type = require_type(&body)?;
        let title = require_title(&body)?;
        let order = require_order(&body)?;
        validate_chapter(&body)?;
        validate_json_fields(&body)?;
        // TS 合并顺序 `{ id, ...data, projectId }`：body.id 会覆盖路径 id。
        let create_id = common::resolve_entity_id(body.id.clone().or(Some(id.clone())));
        insert_event(
            &pool,
            &create_id,
            &project_id,
            &event_type,
            &title,
            order,
            &body,
        )
        .await?;
        let row = fetch_event(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("时间线事件写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": TimelineEvent::from(row) })),
        ));
    };

    // 部分更新：仅当调用方提供字段时才校验。
    if let Some(value) = body.project_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("projectId 不能为空"));
        }
    }
    if let Some(value) = body.event_type.as_deref() {
        validate_enum("type", value, &TIMELINE_TYPES)?;
    }
    if let Some(value) = body.title.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("时间线事件标题不能为空"));
        }
    }
    if let Some(value) = body.order {
        if value < 0 {
            return Err(AppError::bad_request("order 不能为负数"));
        }
    }
    validate_chapter(&body)?;
    validate_json_fields(&body)?;

    let event_type = body.event_type.unwrap_or(existing.event_type);
    let title = body.title.unwrap_or(existing.title);
    let order = body.order.unwrap_or(existing.order);
    let chapter = match body.chapter {
        Some(value) => value,
        None => existing.chapter,
    };

    sqlx::query(
        "UPDATE timeline_events SET title = ?, description = ?, chapter = ?, timestamp = ?, \
         \"order\" = ?, character_ids = ?, type = ?, color = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&title)
    .bind(body.description.or(existing.description))
    .bind(chapter)
    .bind(body.timestamp.or(existing.timestamp))
    .bind(order)
    .bind(common::merge_json_field(
        &body.character_ids,
        existing.character_ids,
    ))
    .bind(&event_type)
    .bind(body.color.or(existing.color))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_event(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("时间线事件更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": TimelineEvent::from(row) })),
    ))
}

async fn delete_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM timeline_events WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

async fn dedupe_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<DedupeInput>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let threshold = body.threshold.unwrap_or(0.7);
    if !(0.0..=1.0).contains(&threshold) {
        return Err(AppError::bad_request("threshold 必须在 0 到 1 之间"));
    }

    let pool = common::open_project(&state, &project_id).await?;
    let events = load_all(&pool, &project_id).await?;
    let result = dedupe(events, threshold);

    for id in &result.removed_ids {
        sqlx::query("DELETE FROM timeline_events WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await?;
    }
    for event in &result.kept {
        if let Some(original) = result
            .originals
            .iter()
            .find(|original| original.id == event.id)
        {
            if original.description != event.description
                || original.character_ids != event.character_ids
            {
                sqlx::query(
                    "UPDATE timeline_events SET description = ?, character_ids = ?, updated_at = ? \
                     WHERE id = ?",
                )
                .bind(&event.description)
                .bind(serde_json::to_string(&event.character_ids)?)
                .bind(now_sec())
                .bind(&event.id)
                .execute(&pool)
                .await?;
            }
        }
    }

    let final_events = load_all(&pool, &project_id).await?;
    Ok(Json(json!({
        "data": {
            "removedCount": result.removed_ids.len(),
            "removedIds": result.removed_ids,
            "events": final_events,
        }
    })))
}

struct DedupeResult {
    kept: Vec<TimelineEvent>,
    removed_ids: Vec<String>,
    originals: Vec<TimelineEvent>,
}

/// 对应 TS `dedupeEvents`：按 chapter 分组、组内按 order 升序，
/// 标题/描述相似度超过阈值的事件合并到已保留事件。
fn dedupe(events: Vec<TimelineEvent>, threshold: f64) -> DedupeResult {
    let originals = events.clone();
    if events.len() < 2 {
        return DedupeResult {
            kept: events,
            removed_ids: Vec::new(),
            originals,
        };
    }

    // 分组并保留首次出现顺序（对应 JS Map 的插入顺序）。
    let mut group_keys: Vec<Option<i64>> = Vec::new();
    let mut groups: HashMap<Option<i64>, Vec<usize>> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        let key = event.chapter;
        if !groups.contains_key(&key) {
            group_keys.push(key);
        }
        groups.entry(key).or_default().push(index);
    }

    let mut kept: Vec<TimelineEvent> = Vec::new();
    let mut removed_ids: Vec<String> = Vec::new();

    for key in group_keys {
        let mut indices = groups.remove(&key).unwrap_or_default();
        // 稳定排序，保持同 order 的原始插入顺序。
        indices.sort_by_key(|&index| events[index].order);

        for index in indices {
            let event = events[index].clone();
            let mut is_duplicate = false;

            for existing in kept.iter_mut() {
                if existing.chapter != event.chapter {
                    continue;
                }
                let title_similarity = string_similarity(&existing.title, &event.title);
                let desc_similarity = string_similarity(
                    existing.description.as_deref().unwrap_or(""),
                    event.description.as_deref().unwrap_or(""),
                );
                if title_similarity >= threshold
                    || (desc_similarity >= threshold && title_similarity > 0.3)
                {
                    is_duplicate = true;
                    removed_ids.push(event.id.clone());
                    merge_description(existing, &event);
                    merge_character_ids(existing, &event);
                    break;
                }
            }

            if !is_duplicate {
                kept.push(event);
            }
        }
    }

    DedupeResult {
        kept,
        removed_ids,
        originals,
    }
}

fn merge_description(target: &mut TimelineEvent, source: &TimelineEvent) {
    let Some(source_description) = source.description.as_deref() else {
        return;
    };
    // TS：`if (ev.description && !k.description)`；空串在 JS 中为假值。
    if source_description.is_empty() {
        return;
    }
    match target.description.as_deref() {
        None => target.description = Some(source_description.to_string()),
        Some(existing) if existing.is_empty() => {
            target.description = Some(source_description.to_string())
        }
        Some(existing) if source_description.chars().count() > existing.chars().count() => {
            target.description = Some(source_description.to_string())
        }
        _ => {}
    }
}

fn merge_character_ids(target: &mut TimelineEvent, source: &TimelineEvent) {
    let Some(source_items) = source.character_ids.as_array() else {
        return;
    };
    if source_items.is_empty() {
        return;
    }
    let mut merged = target
        .character_ids
        .as_array()
        .cloned()
        .unwrap_or_default();
    for item in source_items {
        if !merged.contains(item) {
            merged.push(item.clone());
        }
    }
    target.character_ids = Value::Array(merged);
}

/// 对应 TS `normalizeText`：小写并仅保留中文、a-z、0-9。
fn normalize_text(text: &str) -> Vec<char> {
    text.chars()
        .flat_map(|character| character.to_lowercase())
        .filter(|character| {
            matches!(*character, '\u{4e00}'..='\u{9fa5}' | 'a'..='z' | '0'..='9')
        })
        .collect()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            current[j] = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

fn string_similarity(left: &str, right: &str) -> f64 {
    let a = normalize_text(left);
    let b = normalize_text(right);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let max_len = a.len().max(b.len()) as f64;
    1.0 - levenshtein(&a, &b) as f64 / max_len
}

fn require_type(body: &TimelineInput) -> AppResult<String> {
    let value = body
        .event_type
        .as_deref()
        .ok_or_else(|| AppError::bad_request("缺少 type"))?;
    validate_enum("type", value, &TIMELINE_TYPES)?;
    Ok(value.to_string())
}

fn require_title(body: &TimelineInput) -> AppResult<String> {
    body.title
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::bad_request("时间线事件标题不能为空"))
}

fn require_order(body: &TimelineInput) -> AppResult<i64> {
    match body.order {
        Some(value) if value >= 0 => Ok(value),
        Some(_) => Err(AppError::bad_request("order 不能为负数")),
        None => Err(AppError::bad_request("缺少 order")),
    }
}

fn validate_chapter(body: &TimelineInput) -> AppResult<()> {
    if let Some(Some(value)) = body.chapter {
        if value < 0 {
            return Err(AppError::bad_request("chapter 不能为负数"));
        }
    }
    Ok(())
}

fn validate_json_fields(body: &TimelineInput) -> AppResult<()> {
    common::validate_string_array(&body.character_ids, "characterIds")
}

fn validate_enum(field: &str, value: &str, allowed: &[&str]) -> AppResult<()> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(AppError::bad_request(format!("{field} 无效")))
    }
}

async fn load_all(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> AppResult<Vec<TimelineEvent>> {
    let rows = sqlx::query_as::<_, TimelineRow>(&format!(
        "{SELECT_TIMELINE} WHERE project_id = ? ORDER BY \"order\" ASC, rowid ASC"
    ))
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(TimelineEvent::from).collect())
}

async fn insert_event(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    event_type: &str,
    title: &str,
    order: i64,
    body: &TimelineInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO timeline_events (id, project_id, title, description, chapter, timestamp, \
         \"order\", character_ids, type, color, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(title)
    .bind(&body.description)
    .bind(body.chapter.flatten())
    .bind(&body.timestamp)
    .bind(order)
    .bind(common::json_or_default(&body.character_ids, "[]"))
    .bind(event_type)
    .bind(&body.color)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_event(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<TimelineRow>> {
    let row = sqlx::query_as::<_, TimelineRow>(&format!("{SELECT_TIMELINE} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

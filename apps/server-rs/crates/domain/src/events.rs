//! 事件（story_events）路由：与 TS `modules/events.ts` + `event-service.ts` 对齐。
//!
//! 已覆盖：列表、详情、创建、更新（含 PUT upsert）、删除。删除为硬删除（TS service）。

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

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/events/projects/{project_id}", get(list_events))
        .route("/api/events", post(create_event))
        .route(
            "/api/events/{id}",
            get(get_event).put(update_event).delete(delete_event),
        )
}

#[derive(Debug, FromRow)]
struct EventRow {
    id: String,
    project_id: String,
    title: String,
    description: Option<String>,
    chapter: i64,
    participants: Option<String>,
    related_items: Option<String>,
    related_locations: Option<String>,
    consequences: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoryEvent {
    id: String,
    project_id: String,
    title: String,
    description: Option<String>,
    chapter: i64,
    participants: Value,
    related_items: Value,
    related_locations: Value,
    consequences: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<EventRow> for StoryEvent {
    fn from(row: EventRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            title: row.title,
            description: row.description,
            chapter: row.chapter,
            participants: common::parse_json_array(&row.participants),
            related_items: common::parse_json_array(&row.related_items),
            related_locations: common::parse_json_array(&row.related_locations),
            consequences: common::parse_json_array(&row.consequences),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_EVENT: &str = "SELECT id, project_id, title, description, chapter, participants, \
     related_items, related_locations, consequences, tags, created_at, updated_at FROM story_events";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub chapter: Option<i64>,
    pub participants: Option<Value>,
    pub related_items: Option<Value>,
    pub related_locations: Option<Value>,
    pub consequences: Option<Value>,
    pub tags: Option<Value>,
}

async fn list_events(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, EventRow>(&format!(
        "{SELECT_EVENT} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<StoryEvent> = rows.into_iter().map(StoryEvent::from).collect();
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
        .ok_or_else(|| AppError::not_found("事件不存在"))?;
    Ok(Json(json!({ "data": StoryEvent::from(row) })))
}

async fn create_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<EventInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    if body
        .project_id
        .as_deref()
        .map(|value| value.trim().is_empty())
        .unwrap_or(true)
    {
        return Err(AppError::bad_request("projectId 不能为空"));
    }
    let title = validate_title(&body)?;
    let chapter = validate_chapter(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_event(&pool, &id, &project_id, &title, chapter, &body).await?;
    let row = fetch_event(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("事件写入后读取失败"))?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": StoryEvent::from(row) })),
    ))
}

async fn update_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<EventInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_event(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：按完整 create 语义再校验一次（缺必填 → 400），与 TS 一致。
        let title = validate_title(&body)?;
        let chapter = validate_chapter(&body)?;
        insert_event(&pool, &id, &project_id, &title, chapter, &body).await?;
        let row = fetch_event(&pool, &id)
            .await?
            .ok_or_else(|| AppError::internal("事件写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": StoryEvent::from(row) })),
        ));
    };

    let title = match body.title.as_deref() {
        Some(value) if value.trim().is_empty() => {
            return Err(AppError::bad_request("事件标题不能为空"))
        }
        Some(value) => value.to_string(),
        None => existing.title,
    };
    let chapter = match body.chapter {
        Some(value) if value < 0 => {
            return Err(AppError::bad_request("chapter 不能为负数"));
        }
        Some(value) => value,
        None => existing.chapter,
    };

    sqlx::query(
        "UPDATE story_events SET title = ?, description = ?, chapter = ?, participants = ?, \
         related_items = ?, related_locations = ?, consequences = ?, tags = ?, updated_at = ? \
         WHERE id = ?",
    )
    .bind(&title)
    .bind(body.description.or(existing.description))
    .bind(chapter)
    .bind(common::merge_json_field(
        &body.participants,
        existing.participants,
    ))
    .bind(common::merge_json_field(
        &body.related_items,
        existing.related_items,
    ))
    .bind(common::merge_json_field(
        &body.related_locations,
        existing.related_locations,
    ))
    .bind(common::merge_json_field(
        &body.consequences,
        existing.consequences,
    ))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_event(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("事件更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": StoryEvent::from(row) })),
    ))
}

async fn delete_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    sqlx::query("DELETE FROM story_events WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn validate_title(body: &EventInput) -> AppResult<String> {
    body.title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::bad_request("事件标题不能为空"))
}

fn validate_chapter(body: &EventInput) -> AppResult<i64> {
    match body.chapter {
        Some(value) if value < 0 => Err(AppError::bad_request("chapter 不能为负数")),
        Some(value) => Ok(value),
        None => Err(AppError::bad_request("缺少 chapter")),
    }
}

async fn insert_event(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    title: &str,
    chapter: i64,
    body: &EventInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO story_events (id, project_id, title, description, chapter, participants, \
         related_items, related_locations, consequences, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(title)
    .bind(&body.description)
    .bind(chapter)
    .bind(common::json_or_default(&body.participants, "[]"))
    .bind(common::json_or_default(&body.related_items, "[]"))
    .bind(common::json_or_default(&body.related_locations, "[]"))
    .bind(common::json_or_default(&body.consequences, "[]"))
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_event(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<EventRow>> {
    let row = sqlx::query_as::<_, EventRow>(&format!("{SELECT_EVENT} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}
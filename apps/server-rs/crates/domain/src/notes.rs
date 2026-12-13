//! 笔记（notes）路由：与 TS `modules/notes.ts` + `note-service.ts` 对齐。
//!
//! 已覆盖：列表、详情、创建、更新（含 PUT upsert）、删除。删除为硬删除（TS service）。
//!
//! 与 TS 的已知差异：TS 用 zod 校验，失败时返回 `VALIDATION_ERROR`；本实现统一返回
//! 400 `BAD_REQUEST` + 中文提示。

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
        .route("/api/notes/projects/{project_id}", get(list_notes))
        .route("/api/notes", post(create_note))
        .route(
            "/api/notes/{id}",
            get(get_note).put(update_note).delete(delete_note),
        )
}

#[derive(Debug, FromRow)]
struct NoteRow {
    id: String,
    project_id: String,
    title: Option<String>,
    content: String,
    tags: Option<String>,
    pinned: bool,
    linked_chapter_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Note {
    id: String,
    project_id: String,
    title: Option<String>,
    content: String,
    tags: Value,
    pinned: bool,
    linked_chapter_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<NoteRow> for Note {
    fn from(row: NoteRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            title: row.title,
            content: row.content,
            tags: common::parse_json_array(&row.tags),
            pinned: row.pinned,
            linked_chapter_id: row.linked_chapter_id,
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_NOTE: &str = "SELECT id, project_id, title, content, tags, pinned, \
     linked_chapter_id, created_at, updated_at FROM notes";

/// 创建响应：TS `createNote` 展开请求 DTO，未提供的 title/linkedChapterId 是
/// undefined → 省略键；content/tags/pinned 有默认值，始终保留。
fn created_note(row: NoteRow) -> AppResult<Value> {
    common::omit_null_keys(&Note::from(row), &["title", "linkedChapterId"])
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub tags: Option<Value>,
    pub pinned: Option<bool>,
    pub linked_chapter_id: Option<String>,
}

async fn list_notes(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, NoteRow>(&format!(
        "{SELECT_NOTE} WHERE project_id = ? ORDER BY rowid ASC"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<Note> = rows.into_iter().map(Note::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_note(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("笔记不存在"))?;
    Ok(Json(json!({ "data": Note::from(row) })))
}

async fn create_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<NoteInput>,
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
    validate_json_fields(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_note(&pool, &id, &project_id, &body).await?;
    let row = fetch_note(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("笔记写入后读取失败"))?;
    let data = created_note(row)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<NoteInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_note(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则按创建语义新建（TS `{ id, ...data, projectId }`）。
        if let Some(value) = body.project_id.as_deref() {
            if value.is_empty() {
                return Err(AppError::bad_request("projectId 不能为空"));
            }
        }
        validate_json_fields(&body)?;
        let create_id = common::resolve_entity_id(body.id.clone().or(Some(id.clone())));
        insert_note(&pool, &create_id, &project_id, &body).await?;
        let row = fetch_note(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("笔记写入后读取失败"))?;
        let data = created_note(row)?;
        return Ok((StatusCode::CREATED, Json(json!({ "data": data }))));
    };

    if let Some(value) = body.project_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("projectId 不能为空"));
        }
    }
    validate_json_fields(&body)?;

    sqlx::query(
        "UPDATE notes SET title = ?, content = ?, tags = ?, pinned = ?, linked_chapter_id = ?, \
         updated_at = ? WHERE id = ?",
    )
    .bind(body.title.or(existing.title))
    .bind(body.content.unwrap_or(existing.content))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(body.pinned.unwrap_or(existing.pinned))
    .bind(body.linked_chapter_id.or(existing.linked_chapter_id))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_note(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("笔记更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Note::from(row) })),
    ))
}

async fn delete_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM notes WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn validate_json_fields(body: &NoteInput) -> AppResult<()> {
    common::validate_string_array(&body.tags, "tags")
}

async fn insert_note(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    body: &NoteInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO notes (id, project_id, title, content, tags, pinned, linked_chapter_id, \
         created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(&body.title)
    .bind(body.content.as_deref().unwrap_or(""))
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(body.pinned.unwrap_or(false))
    .bind(&body.linked_chapter_id)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_note(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<NoteRow>> {
    let row = sqlx::query_as::<_, NoteRow>(&format!("{SELECT_NOTE} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

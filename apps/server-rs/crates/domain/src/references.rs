//! 参考书（reference_books）路由：与 TS `modules/references.ts` + `reference-service.ts` 对齐。
//!
//! 已覆盖：列表、详情、创建、更新（含 PUT upsert）、删除。删除为硬删除（TS service）。
//!
//! 与 TS 的已知差异：TS 用 zod 校验，失败时返回 `VALIDATION_ERROR`；本实现统一返回
//! 400 `BAD_REQUEST` + 中文提示。

use axum::extract::{DefaultBodyLimit, Path, State};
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
        .route(
            "/api/references/projects/{project_id}",
            get(list_books),
        )
        .route("/api/references", post(create_book))
        .route(
            "/api/references/{id}",
            get(get_book).put(update_book).delete(delete_book),
        )
        // 整本参考书正文可能超过 Axum 默认 2MB（百万字级 + chapters 副本）。
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
}

#[derive(Debug, FromRow)]
struct ReferenceRow {
    id: String,
    project_id: String,
    title: String,
    author: Option<String>,
    content: String,
    chapters: Option<String>,
    current_chapter: i64,
    source: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReferenceBook {
    id: String,
    project_id: String,
    title: String,
    author: Option<String>,
    content: String,
    chapters: Value,
    current_chapter: i64,
    source: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<ReferenceRow> for ReferenceBook {
    fn from(row: ReferenceRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            title: row.title,
            author: row.author,
            content: row.content,
            chapters: common::parse_json_array(&row.chapters),
            current_chapter: row.current_chapter,
            source: row.source,
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_REFERENCE: &str = "SELECT id, project_id, title, author, content, chapters, \
     current_chapter, source, created_at, updated_at FROM reference_books";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub content: Option<String>,
    pub chapters: Option<Value>,
    pub current_chapter: Option<i64>,
    pub source: Option<String>,
}

async fn list_books(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, ReferenceRow>(&format!(
        "{SELECT_REFERENCE} WHERE project_id = ? ORDER BY rowid ASC"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<ReferenceBook> = rows.into_iter().map(ReferenceBook::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_book(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_book(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("参考书不存在"))?;
    Ok(Json(json!({ "data": ReferenceBook::from(row) })))
}

async fn create_book(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ReferenceInput>,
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
    let title = body
        .title
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("参考书标题不能为空"))?
        .to_string();
    validate_current_chapter(body.current_chapter)?;
    let chapters = normalize_chapters(&body.chapters)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_book(&pool, &id, &project_id, &title, &chapters, &body).await?;
    let row = fetch_book(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("参考书写入后读取失败"))?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": ReferenceBook::from(row) })),
    ))
}

async fn update_book(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<ReferenceInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_book(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则创建（TS 在此路径下 title 缺省为 ''）。
        if let Some(value) = body.project_id.as_deref() {
            if value.is_empty() {
                return Err(AppError::bad_request("projectId 不能为空"));
            }
        }
        let title = match body.title.as_deref() {
            Some("") => return Err(AppError::bad_request("参考书标题不能为空")),
            Some(value) => value.to_string(),
            None => String::new(),
        };
        validate_current_chapter(body.current_chapter)?;
        let chapters = normalize_chapters(&body.chapters)?;
        let create_id = common::resolve_entity_id(body.id.clone().or(Some(id.clone())));
        insert_book(
            &pool,
            &create_id,
            &project_id,
            &title,
            &chapters,
            &body,
        )
        .await?;
        let row = fetch_book(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("参考书写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": ReferenceBook::from(row) })),
        ));
    };

    if let Some(value) = body.project_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("projectId 不能为空"));
        }
    }
    if let Some(value) = body.title.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("参考书标题不能为空"));
        }
    }
    validate_current_chapter(body.current_chapter)?;
    let chapters = if body.chapters.is_some() {
        serde_json::to_string(&normalize_chapters(&body.chapters)?)?
    } else {
        existing.chapters.unwrap_or_else(|| "[]".to_string())
    };

    sqlx::query(
        "UPDATE reference_books SET title = ?, author = ?, content = ?, chapters = ?, \
         current_chapter = ?, source = ?, updated_at = ? WHERE id = ?",
    )
    .bind(body.title.unwrap_or(existing.title))
    .bind(body.author.or(existing.author))
    .bind(body.content.unwrap_or(existing.content))
    .bind(chapters)
    .bind(body.current_chapter.unwrap_or(existing.current_chapter))
    .bind(body.source.or(existing.source))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_book(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("参考书更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": ReferenceBook::from(row) })),
    ))
}

async fn delete_book(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM reference_books WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn validate_current_chapter(value: Option<i64>) -> AppResult<()> {
    match value {
        Some(chapter) if chapter < 0 => {
            Err(AppError::bad_request("currentChapter 不能为负数"))
        }
        _ => Ok(()),
    }
}

/// 校验并规范化 chapters：必须是 `{ title, content }` 字符串对象数组，
/// 与 zod `z.array(z.object({...}))` 一样剔除多余字段。
fn normalize_chapters(value: &Option<Value>) -> AppResult<Value> {
    let Some(value) = value else {
        return Ok(Value::Array(Vec::new()));
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::bad_request("chapters 必须是数组"))?;
    let mut normalized = Vec::with_capacity(items.len());
    for item in items {
        let object = item
            .as_object()
            .ok_or_else(|| AppError::bad_request("chapters 的每一项必须是对象"))?;
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::bad_request("chapters.title 必须是字符串"))?;
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::bad_request("chapters.content 必须是字符串"))?;
        normalized.push(json!({ "title": title, "content": content }));
    }
    Ok(Value::Array(normalized))
}

async fn insert_book(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    title: &str,
    chapters: &Value,
    body: &ReferenceInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO reference_books (id, project_id, title, author, content, chapters, \
         current_chapter, source, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(title)
    .bind(&body.author)
    .bind(body.content.as_deref().unwrap_or(""))
    .bind(serde_json::to_string(chapters)?)
    .bind(body.current_chapter.unwrap_or(0))
    .bind(&body.source)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_book(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<ReferenceRow>> {
    let row = sqlx::query_as::<_, ReferenceRow>(&format!("{SELECT_REFERENCE} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

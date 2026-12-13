//! 大纲（outline_nodes）路由：与 TS `modules/outline.ts` + `outline-service.ts` 对齐。
//!
//! 已覆盖：列表（按 order 升序）、详情、创建、更新（含 PUT upsert）、删除。
//! 删除为硬删除（TS service）。
//!
//! 与 TS 的已知差异：TS 用 zod 校验，失败时返回
//! `{ error: { code: 'VALIDATION_ERROR', ... } }`；本实现因 `AppError` 暂无
//! validation 变体，统一返回 400 `BAD_REQUEST` + 中文提示。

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

const OUTLINE_TYPES: [&str; 5] = ["act", "chapter", "scene", "beat", "note"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/outline/projects/{project_id}", get(list_nodes))
        .route("/api/outline", post(create_node))
        .route(
            "/api/outline/{id}",
            get(get_node).put(update_node).delete(delete_node),
        )
}

#[derive(Debug, FromRow)]
struct OutlineRow {
    id: String,
    project_id: String,
    parent_id: Option<String>,
    #[sqlx(rename = "type")]
    outline_type: String,
    title: String,
    description: Option<String>,
    story_time: Option<String>,
    #[sqlx(rename = "order")]
    order: i64,
    linked_chapter_ids: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct OutlineNode {
    id: String,
    project_id: String,
    parent_id: Option<String>,
    #[serde(rename = "type")]
    outline_type: String,
    title: String,
    description: Option<String>,
    story_time: Option<String>,
    order: i64,
    linked_chapter_ids: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<OutlineRow> for OutlineNode {
    fn from(row: OutlineRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            parent_id: row.parent_id,
            outline_type: row.outline_type,
            title: row.title,
            description: row.description,
            story_time: row.story_time,
            order: row.order,
            linked_chapter_ids: common::parse_json_array(&row.linked_chapter_ids),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_OUTLINE: &str = "SELECT id, project_id, parent_id, type, title, description, \
     story_time, \"order\", linked_chapter_ids, tags, created_at, updated_at FROM outline_nodes";

/// 创建响应：TS `createOutlineNode` 展开请求 DTO，未提供的可选字段是 undefined → 省略键。
fn created_node(row: OutlineRow) -> AppResult<Value> {
    common::omit_null_keys(
        &OutlineNode::from(row),
        &["parentId", "description", "storyTime"],
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub parent_id: Option<String>,
    #[serde(rename = "type")]
    pub outline_type: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub story_time: Option<String>,
    pub order: Option<i64>,
    pub linked_chapter_ids: Option<Value>,
    pub tags: Option<Value>,
}

async fn list_nodes(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, OutlineRow>(&format!(
        "{SELECT_OUTLINE} WHERE project_id = ? ORDER BY \"order\" ASC, rowid ASC"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<OutlineNode> = rows.into_iter().map(OutlineNode::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_node(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_node(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("大纲节点不存在"))?;
    Ok(Json(json!({ "data": OutlineNode::from(row) })))
}

async fn create_node(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<OutlineInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    // zod 的 createOutlineSchema 要求 body.projectId 非空；实际作用域仍以 URL/header 为准。
    if body
        .project_id
        .as_deref()
        .map(|value| value.is_empty())
        .unwrap_or(true)
    {
        return Err(AppError::bad_request("projectId 不能为空"));
    }
    let outline_type = require_type(&body)?;
    let title = require_title(&body)?;
    let order = require_order(&body)?;
    validate_json_fields(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_node(&pool, &id, &project_id, &outline_type, &title, order, &body).await?;
    let row = fetch_node(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("大纲节点写入后读取失败"))?;
    let data = created_node(row)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_node(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<OutlineInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_node(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则按完整 create 语义再校验一次（缺必填 → 400），与 TS 一致。
        let outline_type = require_type(&body)?;
        let title = require_title(&body)?;
        let order = require_order(&body)?;
        validate_json_fields(&body)?;
        // TS 合并顺序 `{ id, ...data, projectId }`：body.id 会覆盖路径 id。
        let create_id = common::resolve_entity_id(body.id.clone().or(Some(id.clone())));
        insert_node(
            &pool,
            &create_id,
            &project_id,
            &outline_type,
            &title,
            order,
            &body,
        )
        .await?;
        let row = fetch_node(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("大纲节点写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": OutlineNode::from(row) })),
        ));
    };

    // 部分更新：仅当调用方提供字段时才校验。
    if let Some(value) = body.project_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("projectId 不能为空"));
        }
    }
    if let Some(value) = body.outline_type.as_deref() {
        validate_enum("type", value, &OUTLINE_TYPES)?;
    }
    if let Some(value) = body.title.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("大纲标题不能为空"));
        }
    }
    validate_order(body.order)?;
    validate_json_fields(&body)?;

    let outline_type = body.outline_type.unwrap_or(existing.outline_type);
    let title = body.title.unwrap_or(existing.title);
    let order = body.order.unwrap_or(existing.order);
    // 故事时间：显式传空串表示清空（存 NULL），未传则保留原值。
    let story_time = match body.story_time {
        Some(value) if value.trim().is_empty() => None,
        Some(value) => Some(value),
        None => existing.story_time,
    };

    sqlx::query(
        "UPDATE outline_nodes SET parent_id = ?, type = ?, title = ?, description = ?, \
         story_time = ?, \"order\" = ?, linked_chapter_ids = ?, tags = ?, updated_at = ? \
         WHERE id = ?",
    )
    .bind(body.parent_id.or(existing.parent_id))
    .bind(&outline_type)
    .bind(&title)
    .bind(body.description.or(existing.description))
    .bind(&story_time)
    .bind(order)
    .bind(common::merge_json_field(
        &body.linked_chapter_ids,
        existing.linked_chapter_ids,
    ))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_node(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("大纲节点更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": OutlineNode::from(row) })),
    ))
}

async fn delete_node(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM outline_nodes WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn require_type(body: &OutlineInput) -> AppResult<String> {
    let value = body
        .outline_type
        .as_deref()
        .ok_or_else(|| AppError::bad_request("缺少 type"))?;
    validate_enum("type", value, &OUTLINE_TYPES)?;
    Ok(value.to_string())
}

fn require_title(body: &OutlineInput) -> AppResult<String> {
    body.title
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::bad_request("大纲标题不能为空"))
}

fn require_order(body: &OutlineInput) -> AppResult<i64> {
    match body.order {
        Some(value) if value >= 0 => Ok(value),
        Some(_) => Err(AppError::bad_request("order 不能为负数")),
        None => Err(AppError::bad_request("缺少 order")),
    }
}

fn validate_order(order: Option<i64>) -> AppResult<()> {
    match order {
        Some(value) if value < 0 => Err(AppError::bad_request("order 不能为负数")),
        _ => Ok(()),
    }
}

fn validate_enum(field: &str, value: &str, allowed: &[&str]) -> AppResult<()> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(AppError::bad_request(format!("{field} 无效")))
    }
}

fn validate_json_fields(body: &OutlineInput) -> AppResult<()> {
    common::validate_string_array(&body.linked_chapter_ids, "linkedChapterIds")?;
    common::validate_string_array(&body.tags, "tags")
}

async fn insert_node(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    outline_type: &str,
    title: &str,
    order: i64,
    body: &OutlineInput,
) -> AppResult<()> {
    let now = now_sec();
    // 空串按「未填写」处理，存 NULL 而不是 ''，读取侧统一当无值。
    let story_time = body
        .story_time
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    sqlx::query(
        "INSERT INTO outline_nodes (id, project_id, parent_id, type, title, description, \
         story_time, \"order\", linked_chapter_ids, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(&body.parent_id)
    .bind(outline_type)
    .bind(title)
    .bind(&body.description)
    .bind(story_time)
    .bind(order)
    .bind(common::json_or_default(&body.linked_chapter_ids, "[]"))
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_node(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<OutlineRow>> {
    let row = sqlx::query_as::<_, OutlineRow>(&format!("{SELECT_OUTLINE} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

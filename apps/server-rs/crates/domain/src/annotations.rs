//! 标注（annotations）路由：与 TS `modules/annotations.ts` + `annotation-service.ts` 对齐。
//!
//! 已覆盖：列表、详情、创建、更新（含 PUT upsert）、删除。删除为硬删除（TS service）。
//!
//! 与 TS 的唯一已知差异：TS 用 zod 校验，失败时返回 `VALIDATION_ERROR`；
//! 本实现因 `AppError` 暂无 validation 变体，统一返回 400 `BAD_REQUEST`。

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

const ANNOTATION_TYPES: [&str; 7] = [
    "character",
    "item",
    "location",
    "foreshadow",
    "event",
    "relation",
    "custom",
];
const TARGET_TYPES: [&str; 5] = ["character", "item", "location", "event", "foreshadow"];
const FORESHADOW_TYPES: [&str; 6] = ["identity", "motivation", "relation", "trauma", "turning", "fate"];
const FORESHADOW_STATUSES: [&str; 4] = ["planted", "hinted", "payed_off", "abandoned"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/annotations/projects/{project_id}",
            get(list_annotations),
        )
        .route("/api/annotations", post(create_annotation))
        .route(
            "/api/annotations/{id}",
            get(get_annotation)
                .put(update_annotation)
                .delete(delete_annotation),
        )
}

#[derive(Debug, FromRow)]
struct AnnotationRow {
    id: String,
    project_id: String,
    chapter_id: String,
    #[sqlx(rename = "type")]
    annotation_type: String,
    start_offset: i64,
    end_offset: i64,
    selected_text: String,
    color: Option<String>,
    target_id: Option<String>,
    target_type: Option<String>,
    description: Option<String>,
    foreshadow_type: Option<String>,
    foreshadow_status: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Annotation {
    id: String,
    project_id: String,
    chapter_id: String,
    #[serde(rename = "type")]
    annotation_type: String,
    start_offset: i64,
    end_offset: i64,
    selected_text: String,
    color: Option<String>,
    target_id: Option<String>,
    target_type: Option<String>,
    description: Option<String>,
    foreshadow_type: Option<String>,
    foreshadow_status: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<AnnotationRow> for Annotation {
    fn from(row: AnnotationRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            chapter_id: row.chapter_id,
            annotation_type: row.annotation_type,
            start_offset: row.start_offset,
            end_offset: row.end_offset,
            selected_text: row.selected_text,
            color: row.color,
            target_id: row.target_id,
            target_type: row.target_type,
            description: row.description,
            foreshadow_type: row.foreshadow_type,
            foreshadow_status: row.foreshadow_status,
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_ANNOTATION: &str = "SELECT id, project_id, chapter_id, type, start_offset, \
     end_offset, selected_text, color, target_id, target_type, description, foreshadow_type, \
     foreshadow_status, created_at, updated_at FROM annotations";

/// 创建响应：TS `createAnnotation` 展开请求 DTO，未提供的可选字段是 undefined → 省略键。
fn created_annotation(row: AnnotationRow) -> AppResult<Value> {
    common::omit_null_keys(
        &Annotation::from(row),
        &[
            "color",
            "targetId",
            "targetType",
            "description",
            "foreshadowType",
            "foreshadowStatus",
        ],
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub chapter_id: Option<String>,
    #[serde(rename = "type")]
    pub annotation_type: Option<String>,
    pub start_offset: Option<i64>,
    pub end_offset: Option<i64>,
    pub selected_text: Option<String>,
    pub color: Option<String>,
    pub target_id: Option<String>,
    pub target_type: Option<String>,
    pub description: Option<String>,
    pub foreshadow_type: Option<String>,
    pub foreshadow_status: Option<String>,
}

async fn list_annotations(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, AnnotationRow>(&format!(
        "{SELECT_ANNOTATION} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<Annotation> = rows.into_iter().map(Annotation::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_annotation(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("标注不存在"))?;
    Ok(Json(json!({ "data": Annotation::from(row) })))
}

async fn create_annotation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AnnotationInput>,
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
    let chapter_id = require_chapter_id(&body)?;
    let annotation_type = require_type(&body)?;
    let start_offset = require_offset(&body.start_offset, "startOffset")?;
    let end_offset = require_offset(&body.end_offset, "endOffset")?;
    let selected_text = body
        .selected_text
        .clone()
        .ok_or_else(|| AppError::bad_request("缺少 selectedText"))?;
    validate_optional_enums(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_annotation(
        &pool,
        &id,
        &project_id,
        &chapter_id,
        &annotation_type,
        start_offset,
        end_offset,
        &selected_text,
        &body,
    )
    .await?;
    let row = fetch_annotation(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("标注写入后读取失败"))?;
    let data = created_annotation(row)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<AnnotationInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_annotation(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：按完整 create 语义再校验一次（缺必填 → 400），与 TS 一致。
        let chapter_id = require_chapter_id(&body)?;
        let annotation_type = require_type(&body)?;
        let start_offset = require_offset(&body.start_offset, "startOffset")?;
        let end_offset = require_offset(&body.end_offset, "endOffset")?;
        let selected_text = body
            .selected_text
            .clone()
            .ok_or_else(|| AppError::bad_request("缺少 selectedText"))?;
        validate_optional_enums(&body)?;
        // TS 合并顺序 `{ id, ...body, projectId }`：body.id 会覆盖路径 id。
        let create_id = common::resolve_entity_id(
            body.id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .or(Some(id.clone())),
        );
        insert_annotation(
            &pool,
            &create_id,
            &project_id,
            &chapter_id,
            &annotation_type,
            start_offset,
            end_offset,
            &selected_text,
            &body,
        )
        .await?;
        let row = fetch_annotation(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("标注写入后读取失败"))?;
        let data = created_annotation(row)?;
        return Ok((StatusCode::CREATED, Json(json!({ "data": data }))));
    };

    // 部分更新的字段校验：仅当调用方提供时才校验。
    if let Some(value) = body.chapter_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("chapterId 不能为空"));
        }
    }
    if let Some(value) = body.annotation_type.as_deref() {
        validate_enum("type", value, &ANNOTATION_TYPES)?;
    }
    if let Some(value) = body.start_offset {
        if value < 0 {
            return Err(AppError::bad_request("startOffset 不能为负数"));
        }
    }
    if let Some(value) = body.end_offset {
        if value < 0 {
            return Err(AppError::bad_request("endOffset 不能为负数"));
        }
    }
    validate_optional_enums(&body)?;

    let chapter_id = body.chapter_id.unwrap_or(existing.chapter_id);
    let annotation_type = body.annotation_type.unwrap_or(existing.annotation_type);
    let start_offset = body.start_offset.unwrap_or(existing.start_offset);
    let end_offset = body.end_offset.unwrap_or(existing.end_offset);
    let selected_text = body.selected_text.unwrap_or(existing.selected_text);

    sqlx::query(
        "UPDATE annotations SET chapter_id = ?, type = ?, start_offset = ?, end_offset = ?, \
         selected_text = ?, color = ?, target_id = ?, target_type = ?, description = ?, \
         foreshadow_type = ?, foreshadow_status = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&chapter_id)
    .bind(&annotation_type)
    .bind(start_offset)
    .bind(end_offset)
    .bind(&selected_text)
    .bind(body.color.or(existing.color))
    .bind(body.target_id.or(existing.target_id))
    .bind(body.target_type.or(existing.target_type))
    .bind(body.description.or(existing.description))
    .bind(body.foreshadow_type.or(existing.foreshadow_type))
    .bind(body.foreshadow_status.or(existing.foreshadow_status))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_annotation(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("标注更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Annotation::from(row) })),
    ))
}

async fn delete_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM annotations WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn require_chapter_id(body: &AnnotationInput) -> AppResult<String> {
    body.chapter_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::bad_request("chapterId 不能为空"))
}

fn require_type(body: &AnnotationInput) -> AppResult<String> {
    let value = body
        .annotation_type
        .as_deref()
        .ok_or_else(|| AppError::bad_request("缺少 type"))?;
    validate_enum("type", value, &ANNOTATION_TYPES)?;
    Ok(value.to_string())
}

fn require_offset(value: &Option<i64>, field: &str) -> AppResult<i64> {
    match value {
        Some(value) if *value < 0 => Err(AppError::bad_request(format!("{field} 不能为负数"))),
        Some(value) => Ok(*value),
        None => Err(AppError::bad_request(format!("缺少 {field}"))),
    }
}

fn validate_optional_enums(body: &AnnotationInput) -> AppResult<()> {
    if let Some(value) = body.target_type.as_deref() {
        validate_enum("targetType", value, &TARGET_TYPES)?;
    }
    if let Some(value) = body.foreshadow_type.as_deref() {
        validate_enum("foreshadowType", value, &FORESHADOW_TYPES)?;
    }
    if let Some(value) = body.foreshadow_status.as_deref() {
        validate_enum("foreshadowStatus", value, &FORESHADOW_STATUSES)?;
    }
    Ok(())
}

fn validate_enum(field: &str, value: &str, allowed: &[&str]) -> AppResult<()> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(AppError::bad_request(format!("{field} 无效")))
    }
}

#[allow(clippy::too_many_arguments)]
async fn insert_annotation(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    chapter_id: &str,
    annotation_type: &str,
    start_offset: i64,
    end_offset: i64,
    selected_text: &str,
    body: &AnnotationInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO annotations (id, project_id, chapter_id, type, start_offset, end_offset, \
         selected_text, color, target_id, target_type, description, foreshadow_type, \
         foreshadow_status, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(chapter_id)
    .bind(annotation_type)
    .bind(start_offset)
    .bind(end_offset)
    .bind(selected_text)
    .bind(body.color.as_deref())
    .bind(body.target_id.as_deref())
    .bind(body.target_type.as_deref())
    .bind(body.description.as_deref())
    .bind(body.foreshadow_type.as_deref())
    .bind(body.foreshadow_status.as_deref())
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_annotation(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> AppResult<Option<AnnotationRow>> {
    let row = sqlx::query_as::<_, AnnotationRow>(&format!(
        "{SELECT_ANNOTATION} WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

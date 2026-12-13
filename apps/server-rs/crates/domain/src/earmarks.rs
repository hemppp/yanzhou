//! 书角标记（earmarks）路由：与 TS `modules/earmarks.ts` + `earmark-service.ts` 对齐。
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

const EARMARK_TYPES: [&str; 3] = ["foreshadow_seed", "foreshadow_payoff", "possibility"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/earmarks/projects/{project_id}", get(list_earmarks))
        .route("/api/earmarks", post(create_earmark))
        .route(
            "/api/earmarks/{id}",
            get(get_earmark).put(update_earmark).delete(delete_earmark),
        )
}

#[derive(Debug, FromRow)]
struct EarmarkRow {
    id: String,
    project_id: String,
    chapter_id: String,
    #[sqlx(rename = "type")]
    earmark_type: String,
    foreshadow_id: Option<String>,
    description: Option<String>,
    outcome: Option<String>,
    probability: Option<f64>,
    related_characters: Option<String>,
    related_items: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Earmark {
    id: String,
    project_id: String,
    chapter_id: String,
    #[serde(rename = "type")]
    earmark_type: String,
    foreshadow_id: Option<String>,
    description: Option<String>,
    outcome: Option<String>,
    probability: Option<f64>,
    related_characters: Value,
    related_items: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<EarmarkRow> for Earmark {
    fn from(row: EarmarkRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            chapter_id: row.chapter_id,
            earmark_type: row.earmark_type,
            foreshadow_id: row.foreshadow_id,
            description: row.description,
            outcome: row.outcome,
            probability: row.probability,
            related_characters: common::parse_json_array(&row.related_characters),
            related_items: common::parse_json_array(&row.related_items),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_EARMARK: &str = "SELECT id, project_id, chapter_id, type, foreshadow_id, description, \
     outcome, probability, related_characters, related_items, tags, created_at, updated_at \
     FROM earmarks";

/// 创建响应：TS `createEarmark` 展开请求 DTO，未提供的可选字段为 undefined → 省略键。
fn created_earmark(row: EarmarkRow) -> AppResult<Value> {
    common::omit_null_keys(
        &Earmark::from(row),
        &["foreshadowId", "description", "outcome", "probability"],
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EarmarkInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub chapter_id: Option<String>,
    #[serde(rename = "type")]
    pub earmark_type: Option<String>,
    pub foreshadow_id: Option<String>,
    pub description: Option<String>,
    pub outcome: Option<String>,
    pub probability: Option<f64>,
    pub related_characters: Option<Value>,
    pub related_items: Option<Value>,
    pub tags: Option<Value>,
}

async fn list_earmarks(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, EarmarkRow>(&format!(
        "{SELECT_EARMARK} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<Earmark> = rows.into_iter().map(Earmark::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_earmark(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_earmark(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("书角标记不存在"))?;
    Ok(Json(json!({ "data": Earmark::from(row) })))
}

async fn create_earmark(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<EarmarkInput>,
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
    let earmark_type = require_type(&body)?;
    validate_probability(body.probability)?;
    validate_json_fields(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_earmark(&pool, &id, &project_id, &chapter_id, &earmark_type, &body).await?;
    let row = fetch_earmark(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("书角标记写入后读取失败"))?;
    let data = created_earmark(row)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_earmark(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<EarmarkInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_earmark(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：按完整 create 语义再校验一次（缺必填 → 400），与 TS 一致。
        let chapter_id = require_chapter_id(&body)?;
        let earmark_type = require_type(&body)?;
        validate_probability(body.probability)?;
        validate_json_fields(&body)?;
        // TS 合并顺序 `{ id, ...body, projectId }`：body.id 会覆盖路径 id。
        let create_id = common::resolve_entity_id(
            body.id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .or(Some(id.clone())),
        );
        insert_earmark(
            &pool,
            &create_id,
            &project_id,
            &chapter_id,
            &earmark_type,
            &body,
        )
        .await?;
        let row = fetch_earmark(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("书角标记写入后读取失败"))?;
        let data = created_earmark(row)?;
        return Ok((StatusCode::CREATED, Json(json!({ "data": data }))));
    };

    if let Some(value) = body.chapter_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("chapterId 不能为空"));
        }
    }
    if let Some(value) = body.earmark_type.as_deref() {
        validate_enum("type", value, &EARMARK_TYPES)?;
    }
    validate_probability(body.probability)?;
    validate_json_fields(&body)?;

    let chapter_id = body.chapter_id.unwrap_or(existing.chapter_id);
    let earmark_type = body.earmark_type.unwrap_or(existing.earmark_type);

    sqlx::query(
        "UPDATE earmarks SET chapter_id = ?, type = ?, foreshadow_id = ?, description = ?, \
         outcome = ?, probability = ?, related_characters = ?, related_items = ?, tags = ?, \
         updated_at = ? WHERE id = ?",
    )
    .bind(&chapter_id)
    .bind(&earmark_type)
    .bind(body.foreshadow_id.or(existing.foreshadow_id))
    .bind(body.description.or(existing.description))
    .bind(body.outcome.or(existing.outcome))
    .bind(body.probability.or(existing.probability))
    .bind(common::merge_json_field(
        &body.related_characters,
        existing.related_characters,
    ))
    .bind(common::merge_json_field(
        &body.related_items,
        existing.related_items,
    ))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_earmark(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("书角标记更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Earmark::from(row) })),
    ))
}

async fn delete_earmark(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM earmarks WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn require_chapter_id(body: &EarmarkInput) -> AppResult<String> {
    body.chapter_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::bad_request("chapterId 不能为空"))
}

fn require_type(body: &EarmarkInput) -> AppResult<String> {
    let value = body
        .earmark_type
        .as_deref()
        .ok_or_else(|| AppError::bad_request("缺少 type"))?;
    validate_enum("type", value, &EARMARK_TYPES)?;
    Ok(value.to_string())
}

fn validate_probability(value: Option<f64>) -> AppResult<()> {
    if let Some(value) = value {
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return Err(AppError::bad_request("probability 必须在 0 到 100 之间"));
        }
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

fn validate_json_fields(body: &EarmarkInput) -> AppResult<()> {
    common::validate_string_array(&body.related_characters, "relatedCharacters")?;
    common::validate_string_array(&body.related_items, "relatedItems")?;
    common::validate_string_array(&body.tags, "tags")
}

async fn insert_earmark(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    chapter_id: &str,
    earmark_type: &str,
    body: &EarmarkInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO earmarks (id, project_id, chapter_id, type, foreshadow_id, description, \
         outcome, probability, related_characters, related_items, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(chapter_id)
    .bind(earmark_type)
    .bind(body.foreshadow_id.as_deref())
    .bind(body.description.as_deref())
    .bind(body.outcome.as_deref())
    .bind(body.probability)
    .bind(common::json_or_default(&body.related_characters, "[]"))
    .bind(common::json_or_default(&body.related_items, "[]"))
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_earmark(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> AppResult<Option<EarmarkRow>> {
    let row = sqlx::query_as::<_, EarmarkRow>(&format!("{SELECT_EARMARK} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

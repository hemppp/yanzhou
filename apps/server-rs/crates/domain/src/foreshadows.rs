//! 伏笔（foreshadows）路由：与 TS `modules/foreshadows.ts` + `foreshadow-service.ts` 对齐。
//!
//! 已覆盖：列表、活跃列表、逾期列表、详情、创建、更新（含 PUT upsert）、删除。
//! 删除为硬删除（TS service）。
//!
//! 与 TS 的唯一已知差异：TS 用 zod 校验，失败时返回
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

const FORESHADOW_TYPES: [&str; 6] = ["identity", "motivation", "relation", "trauma", "turning", "fate"];
const FORESHADOW_STATUSES: [&str; 4] = ["planted", "hinted", "payed_off", "abandoned"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/foreshadows/projects/{project_id}",
            get(list_foreshadows),
        )
        .route(
            "/api/foreshadows/projects/{project_id}/active",
            get(list_active),
        )
        .route(
            "/api/foreshadows/projects/{project_id}/overdue",
            get(list_overdue),
        )
        .route("/api/foreshadows", post(create_foreshadow))
        .route(
            "/api/foreshadows/{id}",
            get(get_foreshadow)
                .put(update_foreshadow)
                .delete(delete_foreshadow),
        )
}

#[derive(Debug, FromRow)]
struct ForeshadowRow {
    id: String,
    project_id: String,
    description: String,
    #[sqlx(rename = "type")]
    foreshadow_type: String,
    status: String,
    seed_chapter: i64,
    seed_text: Option<String>,
    seed_annotation_id: Option<String>,
    hints: Option<String>,
    payoff_chapter: Option<i64>,
    payoff_text: Option<String>,
    payoff_annotation_id: Option<String>,
    related_characters: Option<String>,
    related_items: Option<String>,
    related_events: Option<String>,
    earmarks: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Foreshadow {
    id: String,
    project_id: String,
    description: String,
    #[serde(rename = "type")]
    foreshadow_type: String,
    status: String,
    seed_chapter: i64,
    seed_text: Option<String>,
    seed_annotation_id: Option<String>,
    hints: Value,
    payoff_chapter: Option<i64>,
    payoff_text: Option<String>,
    payoff_annotation_id: Option<String>,
    related_characters: Value,
    related_items: Value,
    related_events: Value,
    earmarks: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<ForeshadowRow> for Foreshadow {
    fn from(row: ForeshadowRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            description: row.description,
            foreshadow_type: row.foreshadow_type,
            status: row.status,
            seed_chapter: row.seed_chapter,
            seed_text: row.seed_text,
            seed_annotation_id: row.seed_annotation_id,
            hints: common::parse_json_array(&row.hints),
            payoff_chapter: row.payoff_chapter,
            payoff_text: row.payoff_text,
            payoff_annotation_id: row.payoff_annotation_id,
            related_characters: common::parse_json_array(&row.related_characters),
            related_items: common::parse_json_array(&row.related_items),
            related_events: common::parse_json_array(&row.related_events),
            earmarks: common::parse_json_array(&row.earmarks),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_FORESHADOW: &str = "SELECT id, project_id, description, type, status, seed_chapter, \
     seed_text, seed_annotation_id, hints, payoff_chapter, payoff_text, payoff_annotation_id, \
     related_characters, related_items, related_events, earmarks, tags, created_at, updated_at \
     FROM foreshadows";

/// 创建响应：与 TS `createForeshadow` 展开请求 DTO 的语义对齐。
///
/// `payoffChapter` 是 `nullish()`：请求未带该字段时省略，显式 null 时保留 null。
fn created_foreshadow(row: ForeshadowRow, body: &ForeshadowInput) -> AppResult<Value> {
    let mut keys = vec![
        "seedText",
        "seedAnnotationId",
        "payoffText",
        "payoffAnnotationId",
    ];
    if body.payoff_chapter.is_none() {
        keys.push("payoffChapter");
    }
    common::omit_null_keys(&Foreshadow::from(row), &keys)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeshadowInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub foreshadow_type: Option<String>,
    pub status: Option<String>,
    pub seed_chapter: Option<i64>,
    pub seed_text: Option<String>,
    pub seed_annotation_id: Option<String>,
    pub hints: Option<Value>,
    #[serde(default, deserialize_with = "common::double_option")]
    pub payoff_chapter: Option<Option<i64>>,
    pub payoff_text: Option<String>,
    pub payoff_annotation_id: Option<String>,
    pub related_characters: Option<Value>,
    pub related_items: Option<Value>,
    pub related_events: Option<Value>,
    pub earmarks: Option<Value>,
    pub tags: Option<Value>,
}

async fn list_foreshadows(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = load_all(&pool, &project_id).await?;
    let data: Vec<Foreshadow> = rows.into_iter().map(Foreshadow::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn list_active(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = load_all(&pool, &project_id).await?;
    let data: Vec<Foreshadow> = rows
        .into_iter()
        .map(Foreshadow::from)
        .filter(|item| item.status == "planted" || item.status == "hinted")
        .collect();
    Ok(Json(json!({ "data": data })))
}

async fn list_overdue(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = load_all(&pool, &project_id).await?;
    let data: Vec<Foreshadow> = rows
        .into_iter()
        .map(Foreshadow::from)
        .filter(|item| {
            // TS 用 `!f.payoffChapter`：缺失 / null / 0 都算未回收。
            (item.status == "planted" || item.status == "hinted")
                && item.payoff_chapter.map(|value| value == 0).unwrap_or(true)
        })
        .collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_foreshadow(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_foreshadow(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("伏笔不存在"))?;
    Ok(Json(json!({ "data": Foreshadow::from(row) })))
}

async fn create_foreshadow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ForeshadowInput>,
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
    let description = require_description(&body)?;
    let foreshadow_type = require_type(&body)?;
    let seed_chapter = require_seed_chapter(&body)?;
    let status = validate_status(&body)?;
    validate_payoff_chapter(&body)?;
    validate_json_fields(&body)?;

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    let status = status.unwrap_or_else(|| "planted".to_string());
    insert_foreshadow(
        &pool,
        &id,
        &project_id,
        &description,
        &foreshadow_type,
        &status,
        seed_chapter,
        &body,
    )
    .await?;
    let row = fetch_foreshadow(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("伏笔写入后读取失败"))?;
    let data = created_foreshadow(row, &body)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_foreshadow(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<ForeshadowInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_foreshadow(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则按完整 create 语义再校验一次（缺必填 → 400），与 TS 一致。
        let description = require_description(&body)?;
        let foreshadow_type = require_type(&body)?;
        let seed_chapter = require_seed_chapter(&body)?;
        let status = validate_status(&body)?;
        validate_payoff_chapter(&body)?;
        validate_json_fields(&body)?;
        // TS 合并顺序 `{ id, ...body, projectId }`：body.id 会覆盖路径 id。
        let create_id = common::resolve_entity_id(
            body.id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .or(Some(id.clone())),
        );
        let status = status.unwrap_or_else(|| "planted".to_string());
        insert_foreshadow(
            &pool,
            &create_id,
            &project_id,
            &description,
            &foreshadow_type,
            &status,
            seed_chapter,
            &body,
        )
        .await?;
        let row = fetch_foreshadow(&pool, &create_id)
            .await?
            .ok_or_else(|| AppError::internal("伏笔写入后读取失败"))?;
        let data = created_foreshadow(row, &body)?;
        return Ok((StatusCode::CREATED, Json(json!({ "data": data }))));
    };

    // 部分更新的字段校验：仅当调用方提供时才校验。
    if let Some(description) = body.description.as_deref() {
        if description.is_empty() {
            return Err(AppError::bad_request("伏笔描述不能为空"));
        }
    }
    if let Some(value) = body.foreshadow_type.as_deref() {
        validate_enum("type", value, &FORESHADOW_TYPES)?;
    }
    validate_status(&body)?;
    if let Some(value) = body.seed_chapter {
        if value < 0 {
            return Err(AppError::bad_request("seedChapter 不能为负数"));
        }
    }
    validate_payoff_chapter(&body)?;
    validate_json_fields(&body)?;

    let description = body.description.unwrap_or(existing.description);
    let foreshadow_type = body.foreshadow_type.unwrap_or(existing.foreshadow_type);
    let status = body.status.unwrap_or(existing.status);
    let seed_chapter = body.seed_chapter.unwrap_or(existing.seed_chapter);
    let payoff_chapter = match body.payoff_chapter {
        Some(value) => value,
        None => existing.payoff_chapter,
    };

    sqlx::query(
        "UPDATE foreshadows SET description = ?, type = ?, status = ?, seed_chapter = ?, \
         seed_text = ?, seed_annotation_id = ?, hints = ?, payoff_chapter = ?, payoff_text = ?, \
         payoff_annotation_id = ?, related_characters = ?, related_items = ?, related_events = ?, \
         earmarks = ?, tags = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&description)
    .bind(&foreshadow_type)
    .bind(&status)
    .bind(seed_chapter)
    .bind(body.seed_text.or(existing.seed_text))
    .bind(body.seed_annotation_id.or(existing.seed_annotation_id))
    .bind(common::merge_json_field(&body.hints, existing.hints))
    .bind(payoff_chapter)
    .bind(body.payoff_text.or(existing.payoff_text))
    .bind(
        body.payoff_annotation_id
            .or(existing.payoff_annotation_id),
    )
    .bind(common::merge_json_field(
        &body.related_characters,
        existing.related_characters,
    ))
    .bind(common::merge_json_field(
        &body.related_items,
        existing.related_items,
    ))
    .bind(common::merge_json_field(
        &body.related_events,
        existing.related_events,
    ))
    .bind(common::merge_json_field(&body.earmarks, existing.earmarks))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_foreshadow(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("伏笔更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Foreshadow::from(row) })),
    ))
}

async fn delete_foreshadow(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM foreshadows WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn require_description(body: &ForeshadowInput) -> AppResult<String> {
    body.description
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| AppError::bad_request("伏笔描述不能为空"))
}

fn require_type(body: &ForeshadowInput) -> AppResult<String> {
    let value = body
        .foreshadow_type
        .as_deref()
        .ok_or_else(|| AppError::bad_request("缺少 type"))?;
    validate_enum("type", value, &FORESHADOW_TYPES)?;
    Ok(value.to_string())
}

fn require_seed_chapter(body: &ForeshadowInput) -> AppResult<i64> {
    match body.seed_chapter {
        Some(value) if value < 0 => Err(AppError::bad_request("seedChapter 不能为负数")),
        Some(value) => Ok(value),
        None => Err(AppError::bad_request("缺少 seedChapter")),
    }
}

fn validate_status(body: &ForeshadowInput) -> AppResult<Option<String>> {
    match body.status.as_deref() {
        Some(value) => {
            validate_enum("status", value, &FORESHADOW_STATUSES)?;
            Ok(Some(value.to_string()))
        }
        None => Ok(None),
    }
}

fn validate_payoff_chapter(body: &ForeshadowInput) -> AppResult<()> {
    if let Some(Some(value)) = body.payoff_chapter {
        if value < 0 {
            return Err(AppError::bad_request("payoffChapter 不能为负数"));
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

fn validate_json_fields(body: &ForeshadowInput) -> AppResult<()> {
    common::validate_string_array(&body.related_characters, "relatedCharacters")?;
    common::validate_string_array(&body.related_items, "relatedItems")?;
    common::validate_string_array(&body.related_events, "relatedEvents")?;
    common::validate_string_array(&body.earmarks, "earmarks")?;
    common::validate_string_array(&body.tags, "tags")?;
    validate_hints(&body.hints)
}

fn validate_hints(value: &Option<Value>) -> AppResult<()> {
    let Some(value) = value else {
        return Ok(());
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::bad_request("hints 必须是数组"))?;
    for item in items {
        let object = item
            .as_object()
            .ok_or_else(|| AppError::bad_request("hints 的每一项必须是对象"))?;
        match object.get("chapter") {
            Some(Value::Number(_)) => {}
            _ => return Err(AppError::bad_request("hints.chapter 不能为空")),
        }
        for key in ["text", "annotationId", "earmarkId"] {
            if let Some(value) = object.get(key) {
                if !value.is_string() {
                    return Err(AppError::bad_request(format!(
                        "hints.{key} 必须是字符串"
                    )));
                }
            }
        }
    }
    Ok(())
}

async fn load_all(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> AppResult<Vec<ForeshadowRow>> {
    let rows = sqlx::query_as::<_, ForeshadowRow>(&format!(
        "{SELECT_FORESHADOW} WHERE project_id = ?"
    ))
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

#[allow(clippy::too_many_arguments)]
async fn insert_foreshadow(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    description: &str,
    foreshadow_type: &str,
    status: &str,
    seed_chapter: i64,
    body: &ForeshadowInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO foreshadows (id, project_id, description, type, status, seed_chapter, \
         seed_text, seed_annotation_id, hints, payoff_chapter, payoff_text, payoff_annotation_id, \
         related_characters, related_items, related_events, earmarks, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(description)
    .bind(foreshadow_type)
    .bind(status)
    .bind(seed_chapter)
    .bind(body.seed_text.as_deref())
    .bind(body.seed_annotation_id.as_deref())
    .bind(common::json_or_default(&body.hints, "[]"))
    .bind(body.payoff_chapter.flatten())
    .bind(body.payoff_text.as_deref())
    .bind(body.payoff_annotation_id.as_deref())
    .bind(common::json_or_default(&body.related_characters, "[]"))
    .bind(common::json_or_default(&body.related_items, "[]"))
    .bind(common::json_or_default(&body.related_events, "[]"))
    .bind(common::json_or_default(&body.earmarks, "[]"))
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_foreshadow(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> AppResult<Option<ForeshadowRow>> {
    let row = sqlx::query_as::<_, ForeshadowRow>(&format!(
        "{SELECT_FORESHADOW} WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

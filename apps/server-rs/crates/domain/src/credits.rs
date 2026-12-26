//! 系统积分流水（credit_transactions）路由：与 TS `modules/credits.ts` +
//! `credit-service.ts` 对齐。
//!
//! 已覆盖：项目列表、详情、创建、更新（含 PUT upsert）、删除。删除为硬删除。
//! 结余不入库、实时派生（前端计算），本模块只存流水。
//!
//! 与 TS 的已知差异：
//! - zod 校验失败原返回 `VALIDATION_ERROR`，本实现统一 400 `BAD_REQUEST`；
//! - POST 的 gift 校验与 TS `superRefine` 一致；
//! - PUT 到不存在的记录时走 upsert：TS 的 partial schema 不执行 gift 交叉校验，本实现
//!   同样不执行交叉校验；但对缺失 `type`（或非 gift 缺失 `amount`）返回 400，而 TS 会在
//!   写库时触发 NOT NULL 约束变成 500（对齐为更友好的 400，已在报告中说明）；
//! - 创建响应对缺省的 `reason` / `relatedItemId` 予以省略（TS 中为 undefined 被 JSON
//!   丢弃）；详情/列表/更新响应保留数据库中的 `null`。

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
        .route("/api/credits/projects/{project_id}", get(list_credits))
        .route("/api/credits", post(create_credit))
        .route(
            "/api/credits/{id}",
            get(get_credit).put(update_credit).delete(delete_credit),
        )
}

#[derive(Debug, FromRow)]
struct CreditRow {
    id: String,
    project_id: String,
    character_id: Option<String>,
    chapter: i64,
    chapter_id: Option<String>,
    #[sqlx(rename = "type")]
    type_: String,
    amount: f64,
    reason: Option<String>,
    related_item_id: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

/// 详情/列表/更新响应：数据库中的 NULL 原样序列化为 null。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Credit {
    id: String,
    project_id: String,
    character_id: Option<String>,
    chapter: Option<i64>,
    chapter_id: Option<String>,
    #[serde(rename = "type")]
    type_: String,
    amount: Value,
    reason: Option<String>,
    related_item_id: Option<String>,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl Credit {
    fn from_row(row: CreditRow, chapters: &common::ChapterIndex) -> Self {
        let chapter = match row.chapter_id.as_deref() {
            Some(chapter_id) => chapters.active_order_by_id.get(chapter_id).copied(),
            None => Some(row.chapter),
        };
        Self {
            id: row.id,
            project_id: row.project_id,
            character_id: row.character_id,
            chapter,
            chapter_id: row.chapter_id,
            type_: row.type_,
            amount: json_number(row.amount),
            reason: row.reason,
            related_item_id: row.related_item_id,
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

/// 创建响应：TS 返回内存对象，缺省可选字段为 undefined → JSON 省略。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreditCreated {
    id: String,
    project_id: String,
    character_id: Option<String>,
    chapter: Option<i64>,
    chapter_id: Option<String>,
    #[serde(rename = "type")]
    type_: String,
    amount: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    related_item_id: Option<String>,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

const SELECT_CREDIT: &str = "SELECT id, project_id, character_id, chapter, chapter_id, type, \
     amount, reason, related_item_id, tags, created_at, updated_at FROM credit_transactions";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreditInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub character_id: Option<String>,
    pub chapter: Option<i64>,
    pub chapter_id: Option<String>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub amount: Option<f64>,
    pub reason: Option<String>,
    pub related_item_id: Option<String>,
    pub tags: Option<Value>,
}

async fn list_credits(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, CreditRow>(&format!(
        "{SELECT_CREDIT} WHERE project_id = ? ORDER BY rowid ASC"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let data: Vec<Credit> = rows
        .into_iter()
        .map(|row| Credit::from_row(row, &chapters))
        .collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_credit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_credit(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("积分流水不存在"))?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    Ok(Json(json!({
        "data": Credit::from_row(row, &chapters)
    })))
}

async fn create_credit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreditInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    // body.projectId 由 zod 要求 min(1)，但最终以 URL/header 为准。
    body.project_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("projectId 不能为空"))?;

    let character_id = body
        .character_id
        .clone()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("积分持有者不能为空"))?;
    let type_ = body
        .type_
        .clone()
        .ok_or_else(|| AppError::bad_request("type 不能为空"))?;
    if !is_valid_type(&type_) {
        return Err(AppError::bad_request("type 必须为 gain、spend 或 gift"));
    }
    let amount = body
        .amount
        .ok_or_else(|| AppError::bad_request("amount 不能为空"))?;
    if amount < 0.0 {
        return Err(AppError::bad_request("积分数额不能为负"));
    }
    if let Some(order) = body.chapter {
        if order < 1 {
            return Err(AppError::bad_request("chapter 必须为正整数"));
        }
    }
    common::validate_string_array(&body.tags, "tags")?;

    // TS `superRefine`：gift 必须 amount=0 且需奖励内容/关联物品；其余必须 amount>0。
    if type_ == "gift" {
        if amount != 0.0 {
            return Err(AppError::bad_request("赠予不消耗积分，amount 必须为 0"));
        }
        let has_reason = body
            .reason
            .as_deref()
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
        let has_item = body
            .related_item_id
            .as_deref()
            .map(|value| !value.is_empty())
            .unwrap_or(false);
        if !has_reason && !has_item {
            return Err(AppError::bad_request("赠予需要填写奖励内容或关联物品"));
        }
    } else if amount <= 0.0 {
        return Err(AppError::bad_request("积分数额必须为正数"));
    }

    let pool = common::open_project(&state, &project_id).await?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let (chapter_id, chapter) =
        resolve_create_anchor(&body.chapter_id, body.chapter, &chapters)?;
    let id = common::resolve_entity_id(body.id.clone());
    let now = now_sec();
    let final_amount = if type_ == "gift" { 0.0 } else { amount };
    let tags = body
        .tags
        .clone()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    insert_credit(
        &pool,
        &id,
        &project_id,
        &character_id,
        chapter,
        &chapter_id,
        &type_,
        final_amount,
        &body.reason,
        &body.related_item_id,
        &tags,
        now,
        now,
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": CreditCreated {
                id,
                project_id,
                character_id: Some(character_id),
                chapter: Some(chapter),
                chapter_id,
                type_,
                amount: json_number(final_amount),
                reason: body.reason,
                related_item_id: body.related_item_id,
                tags,
                created_at: db_ts_to_ms(now),
                updated_at: db_ts_to_ms(now),
            }
        })),
    ))
}

async fn update_credit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<CreditInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    // partial schema 的字段级校验（即使更新也生效）。
    if let Some(value) = body.project_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("projectId 不能为空"));
        }
    }
    if let Some(value) = body.character_id.as_deref() {
        if value.is_empty() {
            return Err(AppError::bad_request("积分持有者不能为空"));
        }
    }
    if let Some(value) = body.chapter {
        if value < 1 {
            return Err(AppError::bad_request("chapter 必须为正整数"));
        }
    }
    if let Some(value) = body.chapter_id.as_deref() {
        if value.trim().is_empty() {
            return Err(AppError::bad_request("chapterId 不能为空"));
        }
    }
    if let Some(value) = body.type_.as_deref() {
        if !is_valid_type(value) {
            return Err(AppError::bad_request("type 必须为 gain、spend 或 gift"));
        }
    }
    if let Some(value) = body.amount {
        if value < 0.0 {
            return Err(AppError::bad_request("积分数额不能为负"));
        }
    }
    common::validate_string_array(&body.tags, "tags")?;

    let existing = fetch_credit(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：TS 用 partial schema（不做 gift 交叉校验），按创建语义新建。
        let type_ = body
            .type_
            .clone()
            .ok_or_else(|| AppError::bad_request("type 不能为空"))?;
        let amount = if type_ == "gift" {
            0.0
        } else {
            body.amount
                .ok_or_else(|| AppError::bad_request("amount 不能为空"))?
        };
        let character_id = body
            .character_id
            .clone()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("积分持有者不能为空"))?;
        let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
        let (chapter_id, chapter) =
            resolve_create_anchor(&body.chapter_id, body.chapter, &chapters)?;
        let tags = body
            .tags
            .clone()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let now = now_sec();
        insert_credit(
            &pool,
            &id,
            &project_id,
            &character_id,
            chapter,
            &chapter_id,
            &type_,
            amount,
            &body.reason,
            &body.related_item_id,
            &tags,
            now,
            now,
        )
        .await?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "data": CreditCreated {
                    id,
                    project_id,
                    character_id: Some(character_id),
                    chapter: Some(chapter),
                    chapter_id,
                    type_,
                    amount: json_number(amount),
                    reason: body.reason,
                    related_item_id: body.related_item_id,
                    tags,
                    created_at: db_ts_to_ms(now),
                    updated_at: db_ts_to_ms(now),
                }
            })),
        ));
    };

    // 部分更新时用合并后的 type/amount 做交叉校验（与 TS 一致）。
    let next_type = body.type_.clone().unwrap_or_else(|| existing.type_.clone());
    let next_amount = body.amount.unwrap_or(existing.amount);
    if next_type == "gift" {
        if next_amount != 0.0 {
            return Err(AppError::bad_request("赠予不消耗积分，amount 必须为 0"));
        }
    } else if next_amount <= 0.0 {
        return Err(AppError::bad_request("积分数额必须为正数"));
    }

    let new_project_id = body
        .project_id
        .clone()
        .unwrap_or_else(|| existing.project_id.clone());
    let character_id = body
        .character_id
        .clone()
        .or_else(|| existing.character_id.clone());
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let (chapter_id, chapter) = resolve_update_anchor(&body, &existing, &chapters)?;
    let amount = if next_type == "gift" { 0.0 } else { next_amount };
    let reason = body.reason.clone().or_else(|| existing.reason.clone());
    let related_item_id = body
        .related_item_id
        .clone()
        .or_else(|| existing.related_item_id.clone());
    let tags = common::merge_json_field(&body.tags, existing.tags.clone());

    sqlx::query(
        "UPDATE credit_transactions SET project_id = ?, character_id = ?, chapter = ?, chapter_id = ?, \
         type = ?, amount = ?, reason = ?, related_item_id = ?, tags = ?, updated_at = ? \
         WHERE id = ?",
    )
    .bind(&new_project_id)
    .bind(&character_id)
    .bind(chapter)
    .bind(&chapter_id)
    .bind(&next_type)
    .bind(amount)
    .bind(&reason)
    .bind(&related_item_id)
    .bind(&tags)
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_credit(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("积分流水更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": Credit::from_row(row, &chapters)
        })),
    ))
}

async fn delete_credit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    sqlx::query("DELETE FROM credit_transactions WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

fn is_valid_type(value: &str) -> bool {
    matches!(value, "gain" | "spend" | "gift")
}

/// 让整数值的 f64 序列化为 `10` 而非 `10.0`（对齐 JS `JSON.stringify`）。
fn json_number(value: f64) -> Value {
    if value.is_finite()
        && value.fract() == 0.0
        && value >= i64::MIN as f64
        && value <= i64::MAX as f64
    {
        return Value::Number(serde_json::Number::from(value as i64));
    }
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

#[allow(clippy::too_many_arguments)]
async fn insert_credit(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    character_id: &str,
    chapter: i64,
    chapter_id: &Option<String>,
    type_: &str,
    amount: f64,
    reason: &Option<String>,
    related_item_id: &Option<String>,
    tags: &Value,
    created_at: i64,
    updated_at: i64,
) -> AppResult<()> {
    let tags_json = serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string());
    sqlx::query(
        "INSERT INTO credit_transactions (id, project_id, character_id, chapter, chapter_id, type, \
         amount, reason, related_item_id, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(character_id)
    .bind(chapter)
    .bind(chapter_id)
    .bind(type_)
    .bind(amount)
    .bind(reason)
    .bind(related_item_id)
    .bind(tags_json)
    .bind(created_at)
    .bind(updated_at)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_credit(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<CreditRow>> {
    let row = sqlx::query_as::<_, CreditRow>(&format!("{SELECT_CREDIT} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

/// 创建语义：`chapterId` 必须是活跃章节；只给 `chapter` 时映射到活跃章节，
/// 映射不到则保留数字并让 `chapter_id = NULL`；两者都不给 → 400。
fn resolve_create_anchor(
    chapter_id: &Option<String>,
    chapter: Option<i64>,
    chapters: &common::ChapterIndex,
) -> AppResult<(Option<String>, i64)> {
    if let Some(raw) = chapter_id {
        let chapter_id = raw.trim();
        if chapter_id.is_empty() {
            return Err(AppError::bad_request("chapterId 不能为空"));
        }
        let order = chapters
            .active_order_by_id
            .get(chapter_id)
            .copied()
            .ok_or_else(|| AppError::bad_request("章节不存在"))?;
        return Ok((Some(chapter_id.to_string()), order));
    }
    let order = chapter.ok_or_else(|| AppError::bad_request("chapter 不能为空"))?;
    if order < 1 {
        return Err(AppError::bad_request("chapter 必须为正整数"));
    }
    Ok((
        chapters.active_id_by_order.get(&order).cloned(),
        order,
    ))
}

/// 更新语义：显式 `chapterId` 优先；只给 `chapter` 时重新映射；都不给时保留锚点并
/// 用活跃章节重解析数字。
fn resolve_update_anchor(
    body: &CreditInput,
    existing: &CreditRow,
    chapters: &common::ChapterIndex,
) -> AppResult<(Option<String>, i64)> {
    if let Some(raw) = &body.chapter_id {
        let chapter_id = raw.trim();
        if chapter_id.is_empty() {
            return Err(AppError::bad_request("chapterId 不能为空"));
        }
        let order = chapters
            .active_order_by_id
            .get(chapter_id)
            .copied()
            .ok_or_else(|| AppError::bad_request("章节不存在"))?;
        return Ok((Some(chapter_id.to_string()), order));
    }
    if let Some(order) = body.chapter {
        if order < 1 {
            return Err(AppError::bad_request("chapter 必须为正整数"));
        }
        return Ok((
            chapters.active_id_by_order.get(&order).cloned(),
            order,
        ));
    }
    if let Some(chapter_id) = existing.chapter_id.as_deref() {
        if let Some(order) = chapters.active_order_by_id.get(chapter_id) {
            return Ok((Some(chapter_id.to_string()), *order));
        }
    }
    Ok((existing.chapter_id.clone(), existing.chapter))
}

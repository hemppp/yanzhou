//! 物品路由：与 TS `modules/items.ts` + `item-service.ts` 对齐。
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
        .route("/api/items/projects/{project_id}", get(list_items))
        .route("/api/items", post(create_item))
        .route(
            "/api/items/{id}",
            get(get_item).put(update_item).delete(delete_item),
        )
}

#[derive(Debug, FromRow)]
struct ItemRow {
    id: String,
    project_id: String,
    name: String,
    #[sqlx(rename = "type")]
    r#type: Option<String>,
    description: Option<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    credit_price: Option<f64>,
    states: Option<String>,
    holders: Option<String>,
    current_holders: Option<String>,
    relations: Option<String>,
    chapters: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    project_id: String,
    name: String,
    #[serde(rename = "type")]
    r#type: Option<String>,
    description: Option<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    credit_price: Option<f64>,
    states: Value,
    holders: Value,
    current_holders: Value,
    relations: Value,
    chapters: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<ItemRow> for Item {
    fn from(row: ItemRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            name: row.name,
            r#type: row.r#type,
            description: row.description,
            thumbnail: row.thumbnail,
            color: row.color,
            credit_price: row.credit_price,
            states: common::parse_json_array(&row.states),
            holders: common::parse_json_array(&row.holders),
            current_holders: common::parse_json_array(&row.current_holders),
            relations: common::parse_json_array(&row.relations),
            chapters: common::parse_json_array(&row.chapters),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_ITEM: &str = "SELECT id, project_id, name, type, description, thumbnail, color, \
     credit_price, states, holders, current_holders, relations, chapters, tags, created_at, \
     updated_at FROM items";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub item_type: Option<String>,
    pub description: Option<String>,
    pub thumbnail: Option<String>,
    pub color: Option<String>,
    pub credit_price: Option<f64>,
    pub states: Option<Value>,
    pub holders: Option<Value>,
    pub current_holders: Option<Value>,
    pub relations: Option<Value>,
    pub chapters: Option<Value>,
    pub tags: Option<Value>,
}

async fn list_items(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, ItemRow>(&format!("{SELECT_ITEM} WHERE project_id = ?"))
        .bind(&project_id)
        .fetch_all(&pool)
        .await?;
    let data: Vec<Item> = rows.into_iter().map(Item::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_item(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_item(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("物品不存在"))?;
    Ok(Json(json!({ "data": Item::from(row) })))
}

async fn create_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ItemInput>,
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
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("物品名称不能为空"))?
        .to_string();
    if let Some(price) = body.credit_price {
        if price <= 0.0 {
            return Err(AppError::bad_request("积分定价必须为正数"));
        }
    }

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_item(&pool, &id, &project_id, &name, &body).await?;
    let row = fetch_item(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("物品写入后读取失败"))?;
    // TS createItem 展开请求 DTO，未提供的可选字段是 undefined → 省略键。
    let data = common::omit_null_keys(
        &Item::from(row),
        &["type", "description", "thumbnail", "color", "creditPrice"],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_item(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<ItemInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_item(&pool, &id).await?;
    let Some(existing) = existing else {
        let name = body
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("物品名称不能为空"))?
            .to_string();
        insert_item(&pool, &id, &project_id, &name, &body).await?;
        let row = fetch_item(&pool, &id)
            .await?
            .ok_or_else(|| AppError::internal("物品写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": Item::from(row) })),
        ));
    };

    if let Some(price) = body.credit_price {
        if price <= 0.0 {
            return Err(AppError::bad_request("积分定价必须为正数"));
        }
    }
    let name = match body.name.as_deref() {
        Some(value) if value.trim().is_empty() => {
            return Err(AppError::bad_request("物品名称不能为空"))
        }
        Some(value) => value.to_string(),
        None => existing.name,
    };

    sqlx::query(
        "UPDATE items SET name = ?, type = ?, description = ?, thumbnail = ?, color = ?, \
         credit_price = ?, states = ?, holders = ?, current_holders = ?, relations = ?, \
         chapters = ?, tags = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&name)
    .bind(body.item_type.or(existing.r#type))
    .bind(body.description.or(existing.description))
    .bind(body.thumbnail.or(existing.thumbnail))
    .bind(body.color.or(existing.color))
    .bind(body.credit_price.or(existing.credit_price))
    .bind(common::merge_json_field(&body.states, existing.states))
    .bind(common::merge_json_field(&body.holders, existing.holders))
    .bind(common::merge_json_field(
        &body.current_holders,
        existing.current_holders,
    ))
    .bind(common::merge_json_field(
        &body.relations,
        existing.relations,
    ))
    .bind(common::merge_json_field(&body.chapters, existing.chapters))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_item(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("物品更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Item::from(row) })),
    ))
}

async fn delete_item(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    sqlx::query("DELETE FROM items WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

async fn insert_item(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    name: &str,
    body: &ItemInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO items (id, project_id, name, type, description, thumbnail, color, \
         credit_price, states, holders, current_holders, relations, chapters, tags, created_at, \
         updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(name)
    .bind(&body.item_type)
    .bind(&body.description)
    .bind(&body.thumbnail)
    .bind(&body.color)
    .bind(body.credit_price)
    .bind(common::json_or_default(&body.states, "[]"))
    .bind(common::json_or_default(&body.holders, "[]"))
    .bind(common::json_or_default(&body.current_holders, "[]"))
    .bind(common::json_or_default(&body.relations, "[]"))
    .bind(common::json_or_default(&body.chapters, "[]"))
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_item(pool: &sqlx::SqlitePool, id: &str) -> AppResult<Option<ItemRow>> {
    let row = sqlx::query_as::<_, ItemRow>(&format!("{SELECT_ITEM} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}
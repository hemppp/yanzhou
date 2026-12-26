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
use std::collections::HashSet;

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
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|row| item_json(Item::from(row), chapters.active()))
        .collect::<AppResult<_>>()?;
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
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    Ok(Json(json!({
        "data": item_json(Item::from(row), chapters.active())?
    })))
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
    common::validate_string_array(&body.current_holders, "currentHolders")?;

    let pool = common::open_project(&state, &project_id).await?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_item(&pool, &id, &project_id, &name, &body, &chapters).await?;
    let row = fetch_item(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("物品写入后读取失败"))?;
    // TS createItem 展开请求 DTO，未提供的可选字段是 undefined → 省略键。
    let data = common::omit_null_keys(
        &item_json(Item::from(row), chapters.active())?,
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
        common::validate_string_array(&body.current_holders, "currentHolders")?;
        let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
        insert_item(&pool, &id, &project_id, &name, &body, &chapters).await?;
        let row = fetch_item(&pool, &id)
            .await?
            .ok_or_else(|| AppError::internal("物品写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "data": item_json(Item::from(row), chapters.active())?
            })),
        ));
    };

    if let Some(price) = body.credit_price {
        if price <= 0.0 {
            return Err(AppError::bad_request("积分定价必须为正数"));
        }
    }
    common::validate_string_array(&body.current_holders, "currentHolders")?;
    let name = match body.name.as_deref() {
        Some(value) if value.trim().is_empty() => {
            return Err(AppError::bad_request("物品名称不能为空"))
        }
        Some(value) => value.to_string(),
        None => existing.name,
    };

    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let states = sanitize_anchored_entries(&body.states, &chapters, "states")?;
    let holders = sanitize_anchored_entries(&body.holders, &chapters, "holders")?;
    let item_chapters = sanitize_item_chapters(&body.chapters, &chapters)?;
    let current_holders = match (&body.current_holders, &holders) {
        (Some(value), _) => Some(value.clone()),
        (None, Some(holders)) => Some(Value::Array(common::recompute_current_holders(
            holders.as_array().map(Vec::as_slice).unwrap_or(&[]),
            &chapters.all_order_by_id,
        ))),
        (None, None) => None,
    };
    let states_json = states
        .as_ref()
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string()))
        .or(existing.states);
    let holders_json = holders
        .as_ref()
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string()))
        .or(existing.holders);
    let current_holders_json = current_holders
        .as_ref()
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string()))
        .or(existing.current_holders);
    let chapters_json = item_chapters
        .as_ref()
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string()))
        .or(existing.chapters);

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
    .bind(states_json)
    .bind(holders_json)
    .bind(current_holders_json)
    .bind(common::merge_json_field(
        &body.relations,
        existing.relations,
    ))
    .bind(chapters_json)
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
        Json(json!({
            "data": item_json(Item::from(row), chapters.active())?
        })),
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
    chapters: &common::ChapterIndex,
) -> AppResult<()> {
    let now = now_sec();
    let states = sanitize_anchored_entries(&body.states, chapters, "states")?
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let holders = sanitize_anchored_entries(&body.holders, chapters, "holders")?
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let item_chapters = sanitize_item_chapters(&body.chapters, chapters)?
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let current_holders = match &body.current_holders {
        Some(value) => value.clone(),
        None if body.holders.is_some() => Value::Array(common::recompute_current_holders(
            holders.as_array().map(Vec::as_slice).unwrap_or(&[]),
            &chapters.all_order_by_id,
        )),
        None => Value::Array(Vec::new()),
    };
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
    .bind(
        serde_json::to_string(&states)
            .map_err(|err| AppError::internal(format!("序列化物品状态失败: {err}")))?,
    )
    .bind(
        serde_json::to_string(&holders)
            .map_err(|err| AppError::internal(format!("序列化物品流转失败: {err}")))?,
    )
    .bind(
        serde_json::to_string(&current_holders)
            .map_err(|err| AppError::internal(format!("序列化当前持有者失败: {err}")))?,
    )
    .bind(common::json_or_default(&body.relations, "[]"))
    .bind(
        serde_json::to_string(&item_chapters)
            .map_err(|err| AppError::internal(format!("序列化物品章节失败: {err}")))?,
    )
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

/// 序列化物品并按活跃章节投影 `holders` / `states` 的 `chapter` 数字。
fn item_json(item: Item, active: &std::collections::HashMap<String, i64>) -> AppResult<Value> {
    let mut value = serde_json::to_value(item)?;
    common::project_chapter_arrays(&mut value, active);
    Ok(value)
}

/// `chapters[]` 写入规范化：字符串必须是本项目章节 id（含回收站），数字映射为 id；
/// 其余丢弃，去重保序。
fn sanitize_item_chapters(
    value: &Option<Value>,
    chapters: &common::ChapterIndex,
) -> AppResult<Option<Value>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::bad_request("chapters 必须是数组"))?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let chapter_id = if let Some(chapter_id) = item.as_str().map(str::trim) {
            chapters
                .all_order_by_id
                .contains_key(chapter_id)
                .then(|| chapter_id.to_string())
        } else {
            item.as_i64()
                .and_then(|order| chapters.all_id_by_order.get(&order).cloned())
        };
        if let Some(chapter_id) = chapter_id {
            if seen.insert(chapter_id.clone()) {
                out.push(Value::String(chapter_id));
            }
        }
    }
    Ok(Some(Value::Array(out)))
}

/// `holders[]` / `states[]` 写入规范化：`chapterId` 优先，兼容数字 `chapter`；
/// 有锚点但无效时丢弃该条，无锚点 / 非对象保持原样。
fn sanitize_anchored_entries(
    value: &Option<Value>,
    chapters: &common::ChapterIndex,
    field: &str,
) -> AppResult<Option<Value>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::bad_request(format!("{field} 必须是数组")))?;
    let mut out = Vec::new();
    for item in items {
        let Some(object) = item.as_object() else {
            out.push(item.clone());
            continue;
        };
        if !object.contains_key("chapterId") && !object.contains_key("chapter") {
            out.push(item.clone());
            continue;
        }
        let Some((chapter_id, _)) = common::normalize_anchor(item, chapters, false) else {
            continue;
        };
        let mut object = object.clone();
        object.insert("chapterId".to_string(), Value::String(chapter_id));
        object.remove("chapter");
        out.push(Value::Object(object));
    }
    Ok(Some(Value::Array(out)))
}

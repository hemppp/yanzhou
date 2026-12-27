//! 地点路由：与 TS `modules/locations.ts` + `location-service.ts` 对齐。
//!
//! 已覆盖：列表、详情、创建、更新（含 PUT upsert）、删除、自动分配坐标
//! （`POST /api/locations/assign-coords`，移植 `location-coords-service.ts`）。
//! 删除为硬删除（TS service）。

use std::collections::{BTreeMap, HashMap, HashSet};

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
        .route("/api/locations/projects/{project_id}", get(list_locations))
        .route("/api/locations/assign-coords", post(assign_coords))
        .route("/api/locations", post(create_location))
        .route(
            "/api/locations/{id}",
            get(get_location)
                .put(update_location)
                .delete(delete_location),
        )
}

#[derive(Debug, Clone, FromRow)]
struct LocationRow {
    id: String,
    project_id: String,
    name: String,
    description: Option<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    map_zoom: Option<i64>,
    world: Option<String>,
    states: Option<String>,
    relations: Option<String>,
    chapters: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    id: String,
    project_id: String,
    name: String,
    description: Option<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    map_zoom: Option<i64>,
    world: Option<String>,
    states: Value,
    relations: Value,
    chapters: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<LocationRow> for Location {
    fn from(row: LocationRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            name: row.name,
            description: row.description,
            thumbnail: row.thumbnail,
            color: row.color,
            latitude: row.latitude,
            longitude: row.longitude,
            map_zoom: row.map_zoom,
            world: row.world,
            states: common::parse_json_array(&row.states),
            relations: common::parse_json_array(&row.relations),
            chapters: common::parse_json_array(&row.chapters),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_LOCATION: &str = "SELECT id, project_id, name, description, thumbnail, color, \
     latitude, longitude, map_zoom, world, states, relations, chapters, tags, created_at, \
     updated_at FROM locations";

fn project_location_relations(value: &mut Value, active: &HashMap<String, i64>) {
    let Some(relations) = value.get_mut("relations").and_then(Value::as_array_mut) else {
        return;
    };
    for relation in relations {
        common::project_chapter_fields(relation, active);
    }
}

fn location_json(location: Location, active: &HashMap<String, i64>) -> AppResult<Value> {
    let mut value = serde_json::to_value(location)?;
    project_location_relations(&mut value, active);
    Ok(value)
}

fn chapter_order(value: &Value) -> Option<i64> {
    if let Some(order) = value.as_i64() {
        return Some(order);
    }
    let number = value.as_f64()?;
    if !number.is_finite()
        || number.fract() != 0.0
        || number < i64::MIN as f64
        || number > i64::MAX as f64
    {
        return None;
    }
    Some(number as i64)
}

fn normalize_location_relation_anchor(
    value: &Value,
    chapters: &common::ChapterIndex,
) -> Option<String> {
    if value.get("chapterId").is_some() {
        let chapter_id = value
            .get("chapterId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())?;
        return chapters
            .all_order_by_id
            .contains_key(chapter_id)
            .then(|| chapter_id.to_string());
    }
    chapter_order(value.get("chapter")?)
        .and_then(|order| chapters.all_id_by_order.get(&order).cloned())
}

/// `chapters[]` 写入规范化：字符串必须是本项目章节 id（含回收站），
/// 数字章序映射为 id；其余丢弃，去重保序。
fn sanitize_location_chapters(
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
            chapter_order(item)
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

/// 地点关系写入规范化：只规范 `chapterId` / 数字 `chapter` 锚点，
/// 其它字段（包括未知扩展字段）原样保留。无效锚点删除但保留关系本身。
fn sanitize_location_relations(
    value: &Option<Value>,
    chapters: &common::ChapterIndex,
) -> AppResult<Option<Value>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::bad_request("relations 必须是数组"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(object) = item.as_object() else {
            out.push(item.clone());
            continue;
        };
        if !object.contains_key("chapterId") && !object.contains_key("chapter") {
            out.push(item.clone());
            continue;
        }
        let mut object = object.clone();
        if let Some(chapter_id) = normalize_location_relation_anchor(item, chapters) {
            object.insert("chapterId".to_string(), Value::String(chapter_id));
        } else {
            object.remove("chapterId");
        }
        object.remove("chapter");
        out.push(Value::Object(object));
    }
    Ok(Some(Value::Array(out)))
}

/// 创建响应：与 TS `createLocation` 展开请求 DTO 的语义对齐。
///
/// 普通可选字段未提供时省略；`latitude` / `longitude` / `mapZoom` 是
/// `nullable().optional()`，只有请求完全没带该字段时才省略，显式 null 仍保留。
fn created_location(
    row: LocationRow,
    body: &LocationInput,
    active: &HashMap<String, i64>,
) -> AppResult<Value> {
    let mut keys = vec!["description", "thumbnail", "color", "world"];
    if body.latitude.is_none() {
        keys.push("latitude");
    }
    if body.longitude.is_none() {
        keys.push("longitude");
    }
    if body.map_zoom.is_none() {
        keys.push("mapZoom");
    }
    let value = location_json(Location::from(row), active)?;
    common::omit_null_keys(&value, &keys)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub thumbnail: Option<String>,
    pub color: Option<String>,
    #[serde(default, deserialize_with = "common::double_option")]
    pub latitude: Option<Option<f64>>,
    #[serde(default, deserialize_with = "common::double_option")]
    pub longitude: Option<Option<f64>>,
    #[serde(default, deserialize_with = "common::double_option")]
    pub map_zoom: Option<Option<i64>>,
    pub world: Option<String>,
    pub states: Option<Value>,
    pub relations: Option<Value>,
    pub chapters: Option<Value>,
    pub tags: Option<Value>,
}

async fn list_locations(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, LocationRow>(&format!(
        "{SELECT_LOCATION} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|row| location_json(Location::from(row), chapters.active()))
        .collect::<AppResult<_>>()?;
    Ok(Json(json!({ "data": data })))
}

async fn get_location(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_location(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("地点不存在"))?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    Ok(Json(json!({
        "data": location_json(Location::from(row), chapters.active())?
    })))
}

async fn create_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LocationInput>,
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
        .ok_or_else(|| AppError::bad_request("地点名称不能为空"))?
        .to_string();

    let pool = common::open_project(&state, &project_id).await?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_location(&pool, &id, &project_id, &name, &body, &chapters).await?;
    let row = fetch_location(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("地点写入后读取失败"))?;
    let data = created_location(row, &body, chapters.active())?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_location(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<LocationInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;

    let existing = fetch_location(&pool, &id).await?;
    let Some(existing) = existing else {
        let name = body
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("地点名称不能为空"))?
            .to_string();
        insert_location(&pool, &id, &project_id, &name, &body, &chapters).await?;
        let row = fetch_location(&pool, &id)
            .await?
            .ok_or_else(|| AppError::internal("地点写入后读取失败"))?;
        let data = created_location(row, &body, chapters.active())?;
        return Ok((StatusCode::CREATED, Json(json!({ "data": data }))));
    };

    let name = match body.name.as_deref() {
        Some(value) if value.trim().is_empty() => {
            return Err(AppError::bad_request("地点名称不能为空"))
        }
        Some(value) => value.to_string(),
        None => existing.name,
    };
    // None = 未提供（保留旧值）；Some(None) = 显式 null；Some(Some(v)) = 新值。
    let latitude = match body.latitude {
        Some(value) => value,
        None => existing.latitude,
    };
    let longitude = match body.longitude {
        Some(value) => value,
        None => existing.longitude,
    };
    let map_zoom = match body.map_zoom {
        Some(value) => value,
        None => existing.map_zoom,
    };
    let relations = sanitize_location_relations(&body.relations, &chapters)?;
    let location_chapters = sanitize_location_chapters(&body.chapters, &chapters)?;

    sqlx::query(
        "UPDATE locations SET name = ?, description = ?, thumbnail = ?, color = ?, latitude = ?, \
         longitude = ?, map_zoom = ?, world = ?, states = ?, relations = ?, chapters = ?, \
         tags = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&name)
    .bind(body.description.or(existing.description))
    .bind(body.thumbnail.or(existing.thumbnail))
    .bind(body.color.or(existing.color))
    .bind(latitude)
    .bind(longitude)
    .bind(map_zoom)
    .bind(body.world.or(existing.world))
    .bind(common::merge_json_field(&body.states, existing.states))
    .bind(common::merge_json_field(&relations, existing.relations))
    .bind(common::merge_json_field(
        &location_chapters,
        existing.chapters,
    ))
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .execute(&pool)
    .await?;

    let row = fetch_location(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("地点更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": location_json(Location::from(row), chapters.active())?
        })),
    ))
}

async fn delete_location(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    sqlx::query("DELETE FROM locations WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

// ---------------------------------------------------------------------------
// 自动坐标分配：逐行移植 `services/location-coords-service.ts`
// ---------------------------------------------------------------------------

const MAP_MIN_LAT: f64 = -60.0;
const MAP_MAX_LAT: f64 = 60.0;
const MAP_MIN_LNG: f64 = -170.0;
const MAP_MAX_LNG: f64 = 170.0;

fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

fn clamp_lat(value: f64) -> f64 {
    clamp(value, MAP_MIN_LAT, MAP_MAX_LAT)
}

fn clamp_lng(value: f64) -> f64 {
    clamp(value, MAP_MIN_LNG, MAP_MAX_LNG)
}

fn round4(value: f64) -> f64 {
    (value * 10000.0).round() / 10000.0
}

fn location_chapters(row: &LocationRow) -> Vec<Value> {
    common::parse_json_array(&row.chapters)
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn location_group_key(row: &LocationRow) -> String {
    if let Some(world) = row.world.as_deref().map(str::trim).filter(|world| !world.is_empty()) {
        return format!("world:{world}");
    }
    // 地图只按 world 分画布；无 world 的地点全部属于「未分世界」。
    // 不能再按首章拆成多个独立坐标系，否则它们会从同一原点重叠铺开。
    "__none__".to_string()
}

fn location_first_chapter_order(
    row: &LocationRow,
    chapter_orders: &HashMap<String, i64>,
) -> Option<i64> {
    let chapters = location_chapters(row);
    match chapters.first() {
        Some(value) => {
            if let Some(chapter_id) = value
                .as_str()
                .map(str::trim)
                .filter(|chapter_id| !chapter_id.is_empty())
            {
                return chapter_orders.get(chapter_id).copied();
            }
            chapter_order(value)
        }
        None => None,
    }
}

const GOLDEN_ANGLE: f64 = 2.399963229728653;
const MIN_COORD_GAP: f64 = 2.0;
const MAX_COORD_ATTEMPTS: usize = 4096;
const GRID_STEP: f64 = 4.0;
const GRID_LAT_COUNT: usize = 31;
const GRID_LNG_COUNT: usize = 86;

fn coord_candidate(index: usize, count: usize, attempt: usize) -> (f64, f64) {
    let (fraction, angle) = if attempt == 0 {
        let fraction = if count <= 1 {
            0.0
        } else {
            (index as f64 / (count - 1) as f64).sqrt()
        };
        (fraction, index as f64 * GOLDEN_ANGLE)
    } else {
        let ordinal = attempt as f64;
        ((ordinal / 24.0).sqrt().min(1.0), ordinal * GOLDEN_ANGLE)
    };
    let latitude = round4(clamp_lat(45.0 * fraction * angle.cos()));
    let longitude = round4(clamp_lng(120.0 * fraction * angle.sin()));
    (latitude, longitude)
}

fn coord_is_free(point: (f64, f64), occupied: &[(f64, f64)]) -> bool {
    occupied.iter().all(|&other| {
        let latitude_delta = point.0 - other.0;
        let longitude_delta = point.1 - other.1;
        latitude_delta.hypot(longitude_delta) >= MIN_COORD_GAP
    })
}

fn grid_candidate(ordinal: usize) -> (f64, f64) {
    let latitude_index = ordinal % GRID_LAT_COUNT;
    let longitude_index = ordinal / GRID_LAT_COUNT;
    let latitude = round4(MAP_MIN_LAT + latitude_index as f64 * GRID_STEP);
    let longitude = round4(MAP_MIN_LNG + longitude_index as f64 * GRID_STEP);
    (latitude, longitude)
}

fn find_free_coord(
    index: usize,
    count: usize,
    occupied: &[(f64, f64)],
) -> (f64, f64) {
    for attempt in 0..MAX_COORD_ATTEMPTS {
        let candidate = coord_candidate(index, count, attempt);
        if coord_is_free(candidate, occupied) {
            return candidate;
        }
    }
    // 极端拥挤时穷举 4° 网格，避免落回一个与已有坐标冲突的点。
    for ordinal in 0..GRID_LAT_COUNT * GRID_LNG_COUNT {
        let candidate = grid_candidate(ordinal);
        if coord_is_free(candidate, occupied) {
            return candidate;
        }
    }
    coord_candidate(index, count, MAX_COORD_ATTEMPTS - 1)
}

/// 地点自动坐标 v2：按 world 分组（无 world 共用「未分世界」），
/// 每组独立金色角螺旋。只补缺坐标，已有完整坐标不覆盖，也不把新点
/// 放在已有坐标或本次已分配点 2° 以内；返回 id → (latitude, longitude)。
fn assign_auto_coords(
    locations: &[LocationRow],
    chapter_orders: &HashMap<String, i64>,
) -> HashMap<String, (f64, f64)> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut occupied: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    for (index, location) in locations.iter().enumerate() {
        let key = location_group_key(location);
        match (location.latitude, location.longitude) {
            (Some(latitude), Some(longitude)) => {
                occupied.entry(key).or_default().push((latitude, longitude));
            }
            _ => {
                groups.entry(key).or_default().push(index);
            }
        }
    }

    let mut assigned = HashMap::new();
    for (key, mut members) in groups {
        members.sort_by(|&left, &right| {
            let left_order = location_first_chapter_order(&locations[left], chapter_orders)
                .unwrap_or(i64::MAX);
            let right_order = location_first_chapter_order(&locations[right], chapter_orders)
                .unwrap_or(i64::MAX);
            left_order
                .cmp(&right_order)
                .then_with(|| locations[left].id.cmp(&locations[right].id))
        });
        let count = members.len();
        let mut occupied_points = occupied.remove(&key).unwrap_or_default();
        for (index, location_index) in members.into_iter().enumerate() {
            let point = find_free_coord(index, count, &occupied_points);
            occupied_points.push(point);
            assigned.insert(locations[location_index].id.clone(), point);
        }
    }
    assigned
}

/// `POST /api/locations/assign-coords`
async fn assign_coords(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let mut rows = sqlx::query_as::<_, LocationRow>(&format!(
        "{SELECT_LOCATION} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let originals = rows.clone();
    let chapters = common::ChapterIndex::load(&pool, &project_id).await?;

    let assigned = assign_auto_coords(&rows, &chapters.all_order_by_id);
    let now = now_sec();
    let assigned_count = assigned.len();

    for row in &mut rows {
        let Some(&(latitude, longitude)) = assigned.get(&row.id) else {
            continue;
        };
        let original = originals.iter().find(|candidate| candidate.id == row.id);
        let changed = original
            .map(|original| {
                original.latitude != Some(latitude) || original.longitude != Some(longitude)
            })
            .unwrap_or(true);
        if !changed {
            continue;
        }
        row.latitude = Some(latitude);
        row.longitude = Some(longitude);
        row.map_zoom = Some(8);
        row.updated_at = now;
        // 与 TS updateLocation(loc.id, {latitude, longitude, mapZoom}) 一致。
        sqlx::query(
            "UPDATE locations SET latitude = ?, longitude = ?, map_zoom = ?, updated_at = ? \
             WHERE id = ?",
        )
        .bind(latitude)
        .bind(longitude)
        .bind(8_i64)
        .bind(now)
        .bind(&row.id)
        .execute(&pool)
        .await?;
    }

    let data: Vec<Value> = rows
        .into_iter()
        .map(|row| location_json(Location::from(row), chapters.active()))
        .collect::<AppResult<_>>()?;
    Ok(Json(json!({
        "data": {
            "assignedCount": assigned_count,
            "locations": data,
        }
    })))
}

async fn insert_location(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    name: &str,
    body: &LocationInput,
    chapters: &common::ChapterIndex,
) -> AppResult<()> {
    let now = now_sec();
    let relations = sanitize_location_relations(&body.relations, chapters)?
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let location_chapters = sanitize_location_chapters(&body.chapters, chapters)?
        .unwrap_or_else(|| Value::Array(Vec::new()));
    sqlx::query(
        "INSERT INTO locations (id, project_id, name, description, thumbnail, color, latitude, \
         longitude, map_zoom, world, states, relations, chapters, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(name)
    .bind(&body.description)
    .bind(&body.thumbnail)
    .bind(&body.color)
    .bind(body.latitude.flatten())
    .bind(body.longitude.flatten())
    .bind(body.map_zoom.flatten())
    .bind(&body.world)
    .bind(common::json_or_default(&body.states, "[]"))
    .bind(
        serde_json::to_string(&relations)
            .map_err(|err| AppError::internal(format!("序列化地点关系失败: {err}")))?,
    )
    .bind(
        serde_json::to_string(&location_chapters)
            .map_err(|err| AppError::internal(format!("序列化地点章节失败: {err}")))?,
    )
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_location(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> AppResult<Option<LocationRow>> {
    let row = sqlx::query_as::<_, LocationRow>(&format!("{SELECT_LOCATION} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location_row(id: &str, world: Option<&str>, chapters: Option<Value>) -> LocationRow {
        LocationRow {
            id: id.to_string(),
            project_id: "p".to_string(),
            name: id.to_string(),
            description: None,
            thumbnail: None,
            color: None,
            latitude: None,
            longitude: None,
            map_zoom: None,
            world: world.map(str::to_string),
            states: None,
            relations: None,
            chapters: chapters.map(|value| value.to_string()),
            tags: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn assign_coords_v2_keeps_fifty_members_spaced_and_deterministic() {
        let rows: Vec<LocationRow> = (0..50)
            .map(|index| {
                location_row(
                    &format!("loc-{index:02}"),
                    Some("玄界"),
                    Some(json!([])),
                )
            })
            .collect();
        let assigned = assign_auto_coords(&rows, &HashMap::new());
        assert_eq!(assigned.len(), 50);
        let coords: Vec<(f64, f64)> = rows
            .iter()
            .map(|row| assigned.get(&row.id).copied().unwrap())
            .collect();
        for left in 0..coords.len() {
            for right in (left + 1)..coords.len() {
                let dx = coords[left].0 - coords[right].0;
                let dy = coords[left].1 - coords[right].1;
                assert!(
                    (dx * dx + dy * dy).sqrt() >= 2.0,
                    "同组两点过近: {left} / {right}"
                );
            }
        }
        assert_eq!(assign_auto_coords(&rows, &HashMap::new()), assigned);
    }
}

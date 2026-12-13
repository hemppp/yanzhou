//! 地点路由：与 TS `modules/locations.ts` + `location-service.ts` 对齐。
//!
//! 已覆盖：列表、详情、创建、更新（含 PUT upsert）、删除、自动分配坐标
//! （`POST /api/locations/assign-coords`，移植 `location-coords-service.ts`）。
//! 删除为硬删除（TS service）。

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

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

/// 创建响应：与 TS `createLocation` 展开请求 DTO 的语义对齐。
///
/// 普通可选字段未提供时省略；`latitude` / `longitude` / `mapZoom` 是
/// `nullable().optional()`，只有请求完全没带该字段时才省略，显式 null 仍保留。
fn created_location(row: LocationRow, body: &LocationInput) -> AppResult<Value> {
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
    common::omit_null_keys(&Location::from(row), &keys)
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
    let data: Vec<Location> = rows.into_iter().map(Location::from).collect();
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
    Ok(Json(json!({ "data": Location::from(row) })))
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
    let id = common::resolve_entity_id(body.id.clone());
    insert_location(&pool, &id, &project_id, &name, &body).await?;
    let row = fetch_location(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("地点写入后读取失败"))?;
    let data = created_location(row, &body)?;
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

    let existing = fetch_location(&pool, &id).await?;
    let Some(existing) = existing else {
        let name = body
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("地点名称不能为空"))?
            .to_string();
        insert_location(&pool, &id, &project_id, &name, &body).await?;
        let row = fetch_location(&pool, &id)
            .await?
            .ok_or_else(|| AppError::internal("地点写入后读取失败"))?;
        let data = created_location(row, &body)?;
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

    let row = fetch_location(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("地点更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Location::from(row) })),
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

#[derive(Clone, Copy)]
struct CoordRegion {
    center_lat: f64,
    center_lng: f64,
    radius: f64,
}

const COORD_REGIONS: [CoordRegion; 8] = [
    CoordRegion { center_lat: -30.0, center_lng: -120.0, radius: 40.0 },
    CoordRegion { center_lat: -30.0, center_lng: 120.0, radius: 40.0 },
    CoordRegion { center_lat: 30.0, center_lng: -120.0, radius: 40.0 },
    CoordRegion { center_lat: 30.0, center_lng: 120.0, radius: 40.0 },
    CoordRegion { center_lat: 0.0, center_lng: 0.0, radius: 50.0 },
    CoordRegion { center_lat: -50.0, center_lng: 0.0, radius: 30.0 },
    CoordRegion { center_lat: 0.0, center_lng: -60.0, radius: 30.0 },
    CoordRegion { center_lat: 0.0, center_lng: 60.0, radius: 30.0 },
];

fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

fn clamp_lat(value: f64) -> f64 {
    clamp(value, MAP_MIN_LAT, MAP_MAX_LAT)
}

fn clamp_lng(value: f64) -> f64 {
    clamp(value, MAP_MIN_LNG, MAP_MAX_LNG)
}

/// djb2 哈希 → [0, 1)，与 TS `deterministicFraction` 一致（按 UTF-16 码元）。
fn deterministic_fraction(seed: &str) -> f64 {
    let mut hash: i32 = 5381;
    for unit in seed.encode_utf16() {
        hash = hash
            .wrapping_shl(5)
            .wrapping_add(hash)
            .wrapping_add(i32::from(unit));
    }
    let unsigned = hash as u32;
    f64::from(unsigned % 10000) / 10000.0
}

fn location_chapters(row: &LocationRow) -> Vec<Value> {
    common::parse_json_array(&row.chapters)
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// `loc.chapters[0] ?? 1`（仅数值参与分组；非数值回退 1）。
fn first_chapter_order(chapters: &[Value]) -> f64 {
    match chapters.first() {
        Some(value) if value.is_number() => value.as_f64().unwrap_or(1.0),
        _ => 1.0,
    }
}

/// JS 数组负索引返回 undefined，调用处再回退 `regions[0]`。
fn region_at(index: i64) -> CoordRegion {
    if index < 0 {
        COORD_REGIONS[0]
    } else {
        COORD_REGIONS[(index as usize) % COORD_REGIONS.len()]
    }
}

/// 移植 `assignAutoCoords`：返回 id → (latitude, longitude)。
fn assign_auto_coords(locations: &[LocationRow]) -> HashMap<String, (f64, f64)> {
    let chapter_lists: Vec<Vec<Value>> =
        locations.iter().map(location_chapters).collect();

    let without_coords: Vec<usize> = locations
        .iter()
        .enumerate()
        .filter(|(index, location)| {
            (location.latitude.is_none() || location.longitude.is_none())
                && !chapter_lists[*index].is_empty()
        })
        .map(|(index, _)| index)
        .collect();
    if without_coords.is_empty() {
        return HashMap::new();
    }

    // 保持首次出现顺序的分组（等价 JS Map 的插入顺序）。
    let mut world_groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut chapter_groups: Vec<(f64, Vec<usize>)> = Vec::new();

    for &index in &without_coords {
        let location = &locations[index];
        match location.world.as_deref().filter(|world| !world.is_empty()) {
            Some(world) => match world_groups.iter_mut().find(|(key, _)| key == world) {
                Some((_, members)) => members.push(index),
                None => world_groups.push((world.to_string(), vec![index])),
            },
            None => {
                let order = first_chapter_order(&chapter_lists[index]);
                match chapter_groups
                    .iter_mut()
                    .find(|(key, _)| *key == order)
                {
                    Some((_, members)) => members.push(index),
                    None => chapter_groups.push((order, vec![index])),
                }
            }
        }
    }

    let mut used_regions: HashSet<i64> = HashSet::new();
    let mut group_idx: i64 = 0;
    let mut assigned: HashMap<String, (f64, f64)> = HashMap::new();

    for (world, group) in &world_groups {
        let region_idx = group_idx % COORD_REGIONS.len() as i64;
        used_regions.insert(region_idx);
        let region = region_at(region_idx);
        let angle_step = 2.0 * PI / group.len().max(1) as f64;
        let world_offset = deterministic_fraction(&format!("world:{world}")) * 0.5;

        for (i, &index) in group.iter().enumerate() {
            let angle = angle_step * i as f64 + world_offset;
            let distance = region.radius
                * (0.3 + deterministic_fraction(&format!("loc:{}", locations[index].id)) * 0.7);
            let lat = region.center_lat + distance * angle.cos();
            let lng = region.center_lng + distance * angle.sin();
            assigned.insert(
                locations[index].id.clone(),
                (clamp_lat(lat), clamp_lng(lng)),
            );
        }
        group_idx += 1;
    }

    for (order, group) in &chapter_groups {
        let mut region_idx =
            ((*order - 1.0) as i64 + group_idx) % COORD_REGIONS.len() as i64;
        for offset in 0..COORD_REGIONS.len() {
            let index = (region_idx + offset as i64) % COORD_REGIONS.len() as i64;
            if !used_regions.contains(&index) {
                region_idx = index;
                break;
            }
        }
        used_regions.insert(region_idx);

        let region = region_at(region_idx);
        let angle_step = 2.0 * PI / group.len().max(1) as f64;

        for (i, &index) in group.iter().enumerate() {
            let angle = angle_step * i as f64 + order * 0.5;
            let distance = region.radius
                * (0.3 + deterministic_fraction(&format!("loc:{}", locations[index].id)) * 0.7);
            let lat = region.center_lat + distance * angle.cos();
            let lng = region.center_lng + distance * angle.sin();
            assigned.insert(
                locations[index].id.clone(),
                (clamp_lat(lat), clamp_lng(lng)),
            );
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

    let assigned = assign_auto_coords(&rows);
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

    let data: Vec<Location> = rows.into_iter().map(Location::from).collect();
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
) -> AppResult<()> {
    let now = now_sec();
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
    .bind(common::json_or_default(&body.relations, "[]"))
    .bind(common::json_or_default(&body.chapters, "[]"))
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
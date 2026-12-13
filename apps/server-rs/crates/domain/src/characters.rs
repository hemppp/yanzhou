//! 角色路由：与 TS `modules/characters.ts` + `character-service.ts` 对齐。
//!
//! 已覆盖：列表、搜索、详情、创建、更新（含 PUT upsert）、删除、关系增删、
//! 相似角色自动合并（`POST /merge-similar`，移植 `character-merge-service.ts`）、
//! 手动合并（`POST /:id/merge/:targetId`）。

use std::collections::HashSet;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;

use crate::common;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/characters/projects/{project_id}",
            get(list_characters),
        )
        .route("/api/characters/search", get(search_characters))
        .route("/api/characters/merge-similar", post(merge_similar_characters))
        .route("/api/characters", post(create_character))
        .route(
            "/api/characters/{id}",
            get(get_character)
                .put(update_character)
                .delete(delete_character),
        )
        .route(
            "/api/characters/{id}/merge/{target_id}",
            post(merge_character_into),
        )
        .route("/api/characters/{id}/relations", post(add_relation))
        .route(
            "/api/characters/{id}/relations/{target_id}",
            delete(remove_relation),
        )
}

#[derive(Debug, FromRow)]
struct CharacterRow {
    id: String,
    project_id: String,
    name: String,
    aliases: Option<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    role: Option<String>,
    desire: Option<String>,
    fear: Option<String>,
    belief: Option<String>,
    weakness: Option<String>,
    appearance: Option<String>,
    personality: Option<String>,
    backstory: Option<String>,
    speech_style: Option<String>,
    states: Option<String>,
    relations: Option<String>,
    chapters: Option<String>,
    tags: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Character {
    id: String,
    project_id: String,
    name: String,
    aliases: Value,
    thumbnail: Option<String>,
    color: Option<String>,
    role: Option<String>,
    desire: Option<String>,
    fear: Option<String>,
    belief: Option<String>,
    weakness: Option<String>,
    appearance: Option<String>,
    personality: Option<String>,
    backstory: Option<String>,
    speech_style: Option<String>,
    states: Value,
    relations: Value,
    chapters: Value,
    tags: Value,
    created_at: i64,
    updated_at: i64,
}

impl From<CharacterRow> for Character {
    fn from(row: CharacterRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            name: row.name,
            aliases: common::parse_json_array(&row.aliases),
            thumbnail: row.thumbnail,
            color: row.color,
            role: row.role,
            desire: row.desire,
            fear: row.fear,
            belief: row.belief,
            weakness: row.weakness,
            appearance: row.appearance,
            personality: row.personality,
            backstory: row.backstory,
            speech_style: row.speech_style,
            states: common::parse_json_array(&row.states),
            relations: common::parse_json_array(&row.relations),
            chapters: common::parse_json_array(&row.chapters),
            tags: common::parse_json_array(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_CHARACTER: &str = "SELECT id, project_id, name, aliases, thumbnail, color, role, \
     desire, fear, belief, weakness, appearance, personality, backstory, speech_style, states, \
     relations, chapters, tags, created_at, updated_at FROM characters";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub name: Option<String>,
    pub aliases: Option<Value>,
    pub thumbnail: Option<String>,
    pub color: Option<String>,
    pub role: Option<String>,
    pub desire: Option<String>,
    pub fear: Option<String>,
    pub belief: Option<String>,
    pub weakness: Option<String>,
    pub appearance: Option<String>,
    pub personality: Option<String>,
    pub backstory: Option<String>,
    pub speech_style: Option<String>,
    pub states: Option<Value>,
    pub relations: Option<Value>,
    pub chapters: Option<Value>,
    pub tags: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    q: Option<String>,
}

async fn list_characters(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<Character> = rows.into_iter().map(Character::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn search_characters(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let query = params.q.unwrap_or_default().to_lowercase();
    let data: Vec<Character> = rows
        .into_iter()
        .map(Character::from)
        .filter(|character| matches_query(character, &query))
        .collect();
    Ok(Json(json!({ "data": data })))
}

fn matches_query(character: &Character, query: &str) -> bool {
    if character.name.to_lowercase().contains(query) {
        return true;
    }
    json_strings_contain(&character.aliases, query) || json_strings_contain(&character.tags, query)
}

fn json_strings_contain(value: &Value, query: &str) -> bool {
    value
        .as_array()
        .map(|items| {
            items.iter().any(|item| {
                item.as_str()
                    .map(|text| text.to_lowercase().contains(query))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

async fn get_character(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    Ok(Json(json!({ "data": Character::from(row) })))
}

async fn create_character(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CharacterInput>,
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
        .ok_or_else(|| AppError::bad_request("角色名称不能为空"))?
        .to_string();

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    insert_character(&pool, &id, &project_id, &name, &body).await?;
    let row = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色写入后读取失败"))?;
    // TS createCharacter 展开请求 DTO，未提供的可选字段是 undefined → 省略键。
    let data = common::omit_null_keys(
        &Character::from(row),
        &[
            "thumbnail",
            "color",
            "role",
            "desire",
            "fear",
            "belief",
            "weakness",
            "appearance",
            "personality",
            "backstory",
            "speechStyle",
        ],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_character(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<CharacterInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let existing = fetch_character(&pool, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则按创建语义新建。
        let name = body
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("角色名称不能为空"))?
            .to_string();
        insert_character(&pool, &id, &project_id, &name, &body).await?;
        let row = fetch_character(&pool, &id)
            .await?
            .ok_or_else(|| AppError::internal("角色写入后读取失败"))?;
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": Character::from(row) })),
        ));
    };

    let name = match body.name.as_deref() {
        Some(value) if value.trim().is_empty() => {
            return Err(AppError::bad_request("角色名称不能为空"))
        }
        Some(value) => value.to_string(),
        None => existing.name,
    };

    sqlx::query(
        "UPDATE characters SET name = ?, aliases = ?, thumbnail = ?, color = ?, role = ?, \
         desire = ?, fear = ?, belief = ?, weakness = ?, appearance = ?, personality = ?, \
         backstory = ?, speech_style = ?, states = ?, relations = ?, chapters = ?, tags = ?, \
         updated_at = ? WHERE id = ?",
    )
    .bind(&name)
    .bind(common::merge_json_field(&body.aliases, existing.aliases))
    .bind(body.thumbnail.or(existing.thumbnail))
    .bind(body.color.or(existing.color))
    .bind(body.role.or(existing.role))
    .bind(body.desire.or(existing.desire))
    .bind(body.fear.or(existing.fear))
    .bind(body.belief.or(existing.belief))
    .bind(body.weakness.or(existing.weakness))
    .bind(body.appearance.or(existing.appearance))
    .bind(body.personality.or(existing.personality))
    .bind(body.backstory.or(existing.backstory))
    .bind(body.speech_style.or(existing.speech_style))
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

    let row = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色更新后读取失败"))?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": Character::from(row) })),
    ))
}

async fn delete_character(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // TS service 为硬删除。
    sqlx::query("DELETE FROM characters WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

async fn add_relation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let existing = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;

    let target_id = body
        .get("targetId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if target_id.is_empty() {
        return Err(AppError::bad_request("缺少 targetId"));
    }

    let mut relations = json_array(existing.relations.as_deref());
    relations.push(body);
    let serialized = serde_json::to_string(&Value::Array(relations))?;
    sqlx::query("UPDATE characters SET relations = ?, updated_at = ? WHERE id = ?")
        .bind(serialized)
        .bind(now_sec())
        .bind(&id)
        .execute(&pool)
        .await?;

    let row = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色更新后读取失败"))?;
    Ok(Json(json!({ "data": Character::from(row) })))
}

async fn remove_relation(
    State(state): State<AppState>,
    Path((id, target_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let existing = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    if target_id.is_empty() {
        return Err(AppError::bad_request("缺少 targetId"));
    }

    let relations: Vec<Value> = json_array(existing.relations.as_deref())
        .into_iter()
        .filter(|relation| {
            relation
                .get("targetId")
                .and_then(Value::as_str)
                .map(|value| value != target_id)
                .unwrap_or(true)
        })
        .collect();
    let serialized = serde_json::to_string(&Value::Array(relations))?;
    sqlx::query("UPDATE characters SET relations = ?, updated_at = ? WHERE id = ?")
        .bind(serialized)
        .bind(now_sec())
        .bind(&id)
        .execute(&pool)
        .await?;

    let row = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色更新后读取失败"))?;
    Ok(Json(json!({ "data": Character::from(row) })))
}

// ---------------------------------------------------------------------------
// 角色合并：逐行移植 `services/character-merge-service.ts`
// ---------------------------------------------------------------------------

/// 合并算法使用的角色内存表示（JSON 列解析为数组，保持 TS 的数组语义）。
#[derive(Debug, Clone)]
struct MergeCharacter {
    id: String,
    project_id: String,
    name: String,
    aliases: Vec<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    role: Option<String>,
    desire: Option<String>,
    fear: Option<String>,
    belief: Option<String>,
    weakness: Option<String>,
    appearance: Option<String>,
    personality: Option<String>,
    backstory: Option<String>,
    speech_style: Option<String>,
    states: Vec<Value>,
    relations: Vec<Value>,
    /// TS 只保留 `typeof === 'number'` 的章节。
    chapters: Vec<Value>,
    tags: Vec<Value>,
    created_at: i64,
    updated_at: i64,
}

impl From<CharacterRow> for MergeCharacter {
    fn from(row: CharacterRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            name: row.name,
            aliases: json_string_values(&row.aliases),
            thumbnail: row.thumbnail,
            color: row.color,
            role: row.role,
            desire: row.desire,
            fear: row.fear,
            belief: row.belief,
            weakness: row.weakness,
            appearance: row.appearance,
            personality: row.personality,
            backstory: row.backstory,
            speech_style: row.speech_style,
            states: json_values(&row.states),
            relations: json_values(&row.relations),
            // 原始值保留；仅在真正合并时按 TS 过滤 `typeof === 'number'`，
            // 这样未参与合并的角色回写时不会丢失异常数据。
            chapters: json_values(&row.chapters),
            tags: json_values(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

fn json_values(raw: &Option<String>) -> Vec<Value> {
    raw.as_deref()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}

fn json_string_values(raw: &Option<String>) -> Vec<String> {
    json_values(raw)
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect()
}

fn character_json(character: &MergeCharacter) -> Value {
    json!({
        "id": character.id,
        "projectId": character.project_id,
        "name": character.name,
        "aliases": character.aliases,
        "thumbnail": character.thumbnail,
        "color": character.color,
        "role": character.role,
        "desire": character.desire,
        "fear": character.fear,
        "belief": character.belief,
        "weakness": character.weakness,
        "appearance": character.appearance,
        "personality": character.personality,
        "backstory": character.backstory,
        "speechStyle": character.speech_style,
        "states": character.states,
        "relations": character.relations,
        "chapters": character.chapters,
        "tags": character.tags,
        "createdAt": character.created_at,
        "updatedAt": character.updated_at,
    })
}

/// 物品内存表示（仅合并流程使用；字段与 `items.rs` 的 `Item` 序列化一致）。
#[derive(Debug, Clone)]
struct MergeItem {
    id: String,
    project_id: String,
    name: String,
    item_type: Option<String>,
    description: Option<String>,
    thumbnail: Option<String>,
    color: Option<String>,
    credit_price: Option<f64>,
    states: Vec<Value>,
    holders: Vec<Value>,
    current_holders: Vec<Value>,
    relations: Vec<Value>,
    chapters: Vec<Value>,
    tags: Vec<Value>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, FromRow)]
struct MergeItemRow {
    id: String,
    project_id: String,
    name: String,
    #[sqlx(rename = "type")]
    item_type: Option<String>,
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

const SELECT_MERGE_ITEM: &str = "SELECT id, project_id, name, type, description, thumbnail, \
     color, credit_price, states, holders, current_holders, relations, chapters, tags, \
     created_at, updated_at FROM items";

impl From<MergeItemRow> for MergeItem {
    fn from(row: MergeItemRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            name: row.name,
            item_type: row.item_type,
            description: row.description,
            thumbnail: row.thumbnail,
            color: row.color,
            credit_price: row.credit_price,
            states: json_values(&row.states),
            holders: json_values(&row.holders),
            current_holders: json_values(&row.current_holders),
            relations: json_values(&row.relations),
            chapters: json_values(&row.chapters),
            tags: json_values(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

fn item_json(item: &MergeItem) -> Value {
    json!({
        "id": item.id,
        "projectId": item.project_id,
        "name": item.name,
        "type": item.item_type,
        "description": item.description,
        "thumbnail": item.thumbnail,
        "color": item.color,
        "creditPrice": item.credit_price,
        "states": item.states,
        "holders": item.holders,
        "currentHolders": item.current_holders,
        "relations": item.relations,
        "chapters": item.chapters,
        "tags": item.tags,
        "createdAt": item.created_at,
        "updatedAt": item.updated_at,
    })
}

/// JS `String.prototype.length`（UTF-16 码元数）。
fn js_len(value: &str) -> usize {
    value.encode_utf16().count()
}

/// 逐字移植 `levenshteinDistance`（按 UTF-16 码元比较，与 JS `charAt` 一致）。
fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    let m = a.len();
    let n = b.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

fn name_similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let max_len = js_len(a).max(js_len(b));
    1.0 - levenshtein_distance(a, b) as f64 / max_len as f64
}

fn common_char_ratio(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let set_a: HashSet<char> = a.chars().collect();
    let set_b: HashSet<char> = b.chars().collect();
    let common = set_a.iter().filter(|c| set_b.contains(c)).count();
    let min_len = set_a.len().min(set_b.len());
    if min_len == 0 {
        0.0
    } else {
        common as f64 / min_len as f64
    }
}

fn is_reduplicated_nickname(full: &str, nick: &str) -> bool {
    if full.is_empty() || nick.is_empty() {
        return false;
    }
    let nick_chars: Vec<char> = nick.chars().collect();
    let full_chars: Vec<char> = full.chars().collect();
    if nick_chars.len() != 2 || full_chars.len() < 2 {
        return false;
    }
    let c0 = nick_chars[0];
    let c1 = nick_chars[1];
    if c0 != c1 {
        return false;
    }
    full_chars.contains(&c0)
}

fn is_name_similar(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let lower_a = a.to_lowercase();
    let lower_b = b.to_lowercase();
    if lower_a == lower_b {
        return true;
    }

    let len_a = js_len(&lower_a);
    let len_b = js_len(&lower_b);
    let min_len = len_a.min(len_b);
    let max_len = len_a.max(len_b);

    if min_len < 2 {
        return false;
    }

    if lower_a.contains(&lower_b) || lower_b.contains(&lower_a) {
        let (short, long) = if len_a <= len_b {
            (lower_a.as_str(), lower_b.as_str())
        } else {
            (lower_b.as_str(), lower_a.as_str())
        };
        if long.starts_with(short) || long.ends_with(short) {
            return true;
        }
    }

    if is_reduplicated_nickname(&lower_a, &lower_b) {
        return true;
    }
    if is_reduplicated_nickname(&lower_b, &lower_a) {
        return true;
    }

    if min_len == max_len && min_len <= 3 {
        let sim = name_similarity(&lower_a, &lower_b);
        if min_len == 2 {
            return false;
        }
        if min_len == 3 && sim >= 2.0 / 3.0 {
            return true;
        }
    }

    if max_len - min_len >= 1 {
        let ratio = common_char_ratio(&lower_a, &lower_b);
        if ratio >= 0.8 {
            return true;
        }
    }

    if name_similarity(&lower_a, &lower_b) >= 0.8 {
        return true;
    }

    false
}

fn should_merge_characters(a: &MergeCharacter, b: &MergeCharacter) -> bool {
    if a.id == b.id {
        return false;
    }
    if a.name == b.name {
        return true;
    }
    if a.aliases.iter().any(|alias| alias == &b.name) {
        return true;
    }
    if b.aliases.iter().any(|alias| alias == &a.name) {
        return true;
    }
    if a
        .aliases
        .iter()
        .any(|alias| b.aliases.iter().any(|other| other == alias))
    {
        return true;
    }
    if is_name_similar(&a.name, &b.name) {
        return true;
    }
    if a
        .aliases
        .iter()
        .any(|alias| is_name_similar(alias, &b.name))
    {
        return true;
    }
    if b
        .aliases
        .iter()
        .any(|alias| is_name_similar(alias, &a.name))
    {
        return true;
    }
    false
}

fn pick_primary_character<'a>(
    a: &'a MergeCharacter,
    b: &'a MergeCharacter,
) -> &'a MergeCharacter {
    let len_a = js_len(&a.name);
    let len_b = js_len(&b.name);
    if len_a > len_b {
        return a;
    }
    if len_b > len_a {
        return b;
    }
    if a.created_at != 0 && b.created_at != 0 {
        return if a.created_at < b.created_at { a } else { b };
    }
    a
}

fn merge_two_characters(primary: &MergeCharacter, secondary: &MergeCharacter) -> MergeCharacter {
    // 别名：主角色别名 + 被合并角色别名 + 被合并角色名；移除主角色名。
    let mut aliases: Vec<String> = Vec::new();
    for alias in primary.aliases.iter().chain(secondary.aliases.iter()) {
        if !aliases.contains(alias) {
            aliases.push(alias.clone());
        }
    }
    if secondary.name != primary.name && !aliases.contains(&secondary.name) {
        aliases.push(secondary.name.clone());
    }
    aliases.retain(|alias| alias != &primary.name);

    // 章节：并集后按数值升序。
    let mut chapters: Vec<Value> = Vec::new();
    for chapter in primary.chapters.iter().chain(secondary.chapters.iter()) {
        if !chapter.is_number() {
            continue;
        }
        let duplicate = chapters.iter().any(|existing| {
            existing.as_f64().map(f64::to_bits) == chapter.as_f64().map(f64::to_bits)
        });
        if !duplicate {
            chapters.push(chapter.clone());
        }
    }
    chapters.sort_by(|a, b| {
        a.as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b.as_f64().unwrap_or(0.0))
    });

    // 标签：并集（保持首次出现顺序）。
    let mut tags: Vec<Value> = Vec::new();
    let mut seen_tags: HashSet<String> = HashSet::new();
    for tag in primary.tags.iter().chain(secondary.tags.iter()) {
        let key = serde_json::to_string(tag).unwrap_or_default();
        if seen_tags.insert(key) {
            tags.push(tag.clone());
        }
    }

    // 状态：以 field 为键，主角色优先。
    let mut state_keys: Vec<Option<String>> = Vec::new();
    let mut states: Vec<Value> = Vec::new();
    for state in primary.states.iter().chain(secondary.states.iter()) {
        let key = state_field_key(state);
        if !state_keys.contains(&key) {
            state_keys.push(key);
            states.push(state.clone());
        }
    }

    // 关系：以 targetId 为键；重复目标拼接 description；最后移除指向自身的关系。
    let mut relation_keys: Vec<Option<String>> = Vec::new();
    let mut relations: Vec<Value> = Vec::new();
    for relation in primary.relations.iter().chain(secondary.relations.iter()) {
        let key = relation_target_id(relation).map(str::to_string);
        match relation_keys.iter().position(|existing| existing == &key) {
            Some(index) => {
                let description = relation
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !description.is_empty() {
                    let existing_description = relations[index]
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if !existing_description.contains(description) {
                        let combined = if existing_description.is_empty() {
                            description.to_string()
                        } else {
                            format!("{existing_description}；{description}")
                        };
                        if let Value::Object(map) = &mut relations[index] {
                            map.insert("description".to_string(), Value::String(combined));
                        }
                    }
                }
            }
            None => {
                relation_keys.push(key);
                relations.push(relation.clone());
            }
        }
    }
    relations.retain(|relation| {
        let target = relation_target_id(relation);
        target != Some(primary.id.as_str()) && target != Some(secondary.id.as_str())
    });

    // 背景故事：主角色在前，被合并角色不同则追加。
    let mut backstory_parts: Vec<&str> = Vec::new();
    if let Some(backstory) = primary.backstory.as_deref().filter(|text| !text.is_empty()) {
        backstory_parts.push(backstory);
    }
    if let Some(backstory) = secondary
        .backstory
        .as_deref()
        .filter(|text| !text.is_empty() && Some(*text) != primary.backstory.as_deref())
    {
        backstory_parts.push(backstory);
    }

    MergeCharacter {
        id: primary.id.clone(),
        project_id: primary.project_id.clone(),
        name: primary.name.clone(),
        aliases,
        thumbnail: primary.thumbnail.clone(),
        color: primary.color.clone(),
        role: primary.role.clone(),
        desire: primary.desire.clone(),
        fear: primary.fear.clone(),
        belief: primary.belief.clone(),
        weakness: primary.weakness.clone(),
        appearance: primary.appearance.clone(),
        personality: primary.personality.clone(),
        backstory: Some(backstory_parts.join("\n\n")),
        speech_style: primary.speech_style.clone(),
        states,
        relations,
        chapters,
        tags,
        created_at: primary.created_at,
        updated_at: now_ms(),
    }
}

fn state_field_key(state: &Value) -> Option<String> {
    state
        .get("field")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn relation_target_id(relation: &Value) -> Option<&str> {
    relation.get("targetId").and_then(Value::as_str)
}

/// JS 模板字符串中单个值的字符串化（用于去重键）。
fn js_value_text(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(other) => other.to_string(),
    }
}

fn holder_key(holder: &Value) -> String {
    format!(
        "{}-{}-{}",
        js_value_text(holder.get("chapter")),
        js_value_text(holder.get("action")),
        js_value_text(holder.get("characterId")),
    )
}

fn holder_character_id(holder: &Value) -> Option<&str> {
    holder.get("characterId").and_then(Value::as_str)
}

/// 移植 `updateItemHoldersForMerge`：原地修改，返回每个物品是否发生变化。
fn update_item_holders_for_merge(
    items: &mut [MergeItem],
    old_char_id: &str,
    new_char_id: &str,
) -> Vec<bool> {
    items
        .iter_mut()
        .map(|item| {
            if item.holders.is_empty() && item.current_holders.is_empty() {
                return false;
            }

            let original_holders = item.holders.clone();
            let original_current = item.current_holders.clone();

            let mut new_holders: Vec<Value> = original_holders
                .iter()
                .map(|holder| {
                    if holder_character_id(holder) == Some(old_char_id) {
                        let mut holder = holder.clone();
                        if let Value::Object(map) = &mut holder {
                            map.insert(
                                "characterId".to_string(),
                                Value::String(new_char_id.to_string()),
                            );
                        }
                        holder
                    } else {
                        holder.clone()
                    }
                })
                .collect();

            let mut seen: HashSet<String> = HashSet::new();
            new_holders.retain(|holder| seen.insert(holder_key(holder)));

            let mut current_set: Vec<Value> = Vec::new();
            let mut seen_current: HashSet<String> = HashSet::new();
            for value in &original_current {
                let key = serde_json::to_string(value).unwrap_or_default();
                if seen_current.insert(key) {
                    current_set.push(value.clone());
                }
            }
            if let Some(position) = current_set
                .iter()
                .position(|value| value.as_str() == Some(old_char_id))
            {
                current_set.remove(position);
                let replacement = Value::String(new_char_id.to_string());
                let replacement_key = serde_json::to_string(&replacement).unwrap_or_default();
                if !current_set
                    .iter()
                    .any(|value| serde_json::to_string(value).unwrap_or_default() == replacement_key)
                {
                    current_set.push(replacement);
                }
            }

            let unchanged = new_holders.len() == original_holders.len()
                && current_set.len() == original_current.len()
                && new_holders
                    .iter()
                    .zip(original_holders.iter())
                    .all(|(holder, original)| {
                        holder_character_id(holder) == holder_character_id(original)
                    });
            if unchanged {
                return false;
            }

            item.holders = new_holders;
            item.current_holders = current_set;
            item.updated_at = now_ms();
            true
        })
        .collect()
}

/// 并查集查找（含路径压缩，与 TS 实现一致）。
fn union_find_find(parent: &mut [usize], id: usize) -> usize {
    let mut root = id;
    while parent[root] != root {
        root = parent[root];
    }
    let mut current = id;
    while parent[current] != root {
        let next = parent[current];
        parent[current] = root;
        current = next;
    }
    root
}

fn union_find_union(parent: &mut [usize], a: usize, b: usize) {
    let root_a = union_find_find(parent, a);
    let root_b = union_find_find(parent, b);
    if root_a != root_b {
        parent[root_a] = root_b;
    }
}

/// 移植 `mergeSimilarCharacters`：返回合并后的角色、合并计数、合并日志；
/// 同时原地更新物品持有者。
fn merge_similar(
    characters: &[MergeCharacter],
    items: &mut Vec<MergeItem>,
) -> (Vec<MergeCharacter>, usize, Vec<Value>) {
    if characters.len() < 2 {
        return (characters.to_vec(), 0, Vec::new());
    }

    let mut parent: Vec<usize> = (0..characters.len()).collect();
    for i in 0..characters.len() {
        for j in (i + 1)..characters.len() {
            if should_merge_characters(&characters[i], &characters[j]) {
                union_find_union(&mut parent, i, j);
            }
        }
    }

    // 保持首次出现顺序的分组（等价 JS Map 的插入顺序）。
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in 0..characters.len() {
        let root = union_find_find(&mut parent, i);
        match groups.iter_mut().find(|(group_root, _)| *group_root == root) {
            Some((_, members)) => members.push(i),
            None => groups.push((root, vec![i])),
        }
    }

    let mut merged: Vec<MergeCharacter> = Vec::new();
    let mut merge_count = 0usize;
    let mut merge_log: Vec<Value> = Vec::new();

    for (_, group) in groups {
        if group.len() == 1 {
            merged.push(characters[group[0]].clone());
            continue;
        }

        let mut primary_index = group[0];
        for &candidate in &group[1..] {
            let picked = pick_primary_character(&characters[primary_index], &characters[candidate]);
            if picked.id != characters[primary_index].id {
                primary_index = candidate;
            }
        }
        let primary = characters[primary_index].clone();
        let mut result = primary.clone();
        for &member in &group {
            if member == primary_index {
                continue;
            }
            result = merge_two_characters(&result, &characters[member]);
            update_item_holders_for_merge(items, &characters[member].id, &primary.id);
            merge_log.push(json!({
                "from": characters[member].name,
                "into": primary.name,
            }));
            merge_count += 1;
        }
        merged.push(result);
    }

    (merged, merge_count, merge_log)
}

async fn save_merged_character(
    pool: &sqlx::SqlitePool,
    character: &MergeCharacter,
    updated_at: i64,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE characters SET project_id = ?, name = ?, aliases = ?, thumbnail = ?, color = ?, \
         role = ?, desire = ?, fear = ?, belief = ?, weakness = ?, appearance = ?, personality = ?, \
         backstory = ?, speech_style = ?, states = ?, relations = ?, chapters = ?, tags = ?, \
         updated_at = ? WHERE id = ?",
    )
    .bind(&character.project_id)
    .bind(&character.name)
    .bind(serde_json::to_string(&character.aliases)?)
    .bind(&character.thumbnail)
    .bind(&character.color)
    .bind(&character.role)
    .bind(&character.desire)
    .bind(&character.fear)
    .bind(&character.belief)
    .bind(&character.weakness)
    .bind(&character.appearance)
    .bind(&character.personality)
    .bind(&character.backstory)
    .bind(&character.speech_style)
    .bind(serde_json::to_string(&character.states)?)
    .bind(serde_json::to_string(&character.relations)?)
    .bind(serde_json::to_string(&character.chapters)?)
    .bind(serde_json::to_string(&character.tags)?)
    .bind(updated_at)
    .bind(&character.id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn save_merged_item(
    pool: &sqlx::SqlitePool,
    item: &MergeItem,
    updated_at: i64,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE items SET project_id = ?, name = ?, type = ?, description = ?, thumbnail = ?, \
         color = ?, credit_price = ?, states = ?, holders = ?, current_holders = ?, relations = ?, \
         chapters = ?, tags = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&item.project_id)
    .bind(&item.name)
    .bind(&item.item_type)
    .bind(&item.description)
    .bind(&item.thumbnail)
    .bind(&item.color)
    .bind(item.credit_price)
    .bind(serde_json::to_string(&item.states)?)
    .bind(serde_json::to_string(&item.holders)?)
    .bind(serde_json::to_string(&item.current_holders)?)
    .bind(serde_json::to_string(&item.relations)?)
    .bind(serde_json::to_string(&item.chapters)?)
    .bind(serde_json::to_string(&item.tags)?)
    .bind(updated_at)
    .bind(&item.id)
    .execute(pool)
    .await?;
    Ok(())
}

/// `POST /api/characters/merge-similar`
async fn merge_similar_characters(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;

    let character_rows = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let item_rows = sqlx::query_as::<_, MergeItemRow>(&format!(
        "{SELECT_MERGE_ITEM} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;

    let characters: Vec<MergeCharacter> = character_rows.into_iter().map(Into::into).collect();
    let original_ids: Vec<String> = characters.iter().map(|c| c.id.clone()).collect();
    let mut items: Vec<MergeItem> = item_rows.into_iter().map(Into::into).collect();

    let (merged_characters, merge_count, merge_log) = merge_similar(&characters, &mut items);

    let merged_ids: HashSet<&str> = merged_characters.iter().map(|c| c.id.as_str()).collect();
    let deleted_ids: Vec<String> = original_ids
        .into_iter()
        .filter(|id| !merged_ids.contains(id.as_str()))
        .collect();

    // TS 路由对 result.mergedCharacters 逐个 updateCharacter（含未合并的单角色）。
    for character in &merged_characters {
        save_merged_character(&pool, character, now_sec()).await?;
    }
    for id in &deleted_ids {
        sqlx::query("DELETE FROM characters WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await?;
    }
    // 与 TS 一致：合并后的完整物品列表全部回写。
    for item in &items {
        save_merged_item(&pool, item, now_sec()).await?;
    }

    Ok(Json(json!({
        "data": {
            "mergeCount": merge_count,
            "mergeLog": merge_log,
            "mergedCharacters": merged_characters.iter().map(character_json).collect::<Vec<_>>(),
            "mergedItems": items.iter().map(item_json).collect::<Vec<_>>(),
        }
    })))
}

/// `POST /api/characters/{id}/merge/{target_id}`
async fn merge_character_into(
    State(state): State<AppState>,
    Path((id, target_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    // zod `deleteMerged: z.boolean().optional().default(true)`：对象体，
    // 字段缺省为 true，显式提供时必须是布尔值。
    if !body.is_object() {
        return Err(AppError::validation("请求参数验证失败"));
    }
    let delete_merged = match body.get("deleteMerged") {
        None => true,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err(AppError::validation("请求参数验证失败")),
    };

    let character_a = fetch_character(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    let character_b = fetch_character(&pool, &target_id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    let character_a: MergeCharacter = character_a.into();
    let character_b: MergeCharacter = character_b.into();

    let item_rows = sqlx::query_as::<_, MergeItemRow>(&format!(
        "{SELECT_MERGE_ITEM} WHERE project_id = ?"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let mut items: Vec<MergeItem> = item_rows.into_iter().map(Into::into).collect();

    let primary = pick_primary_character(&character_a, &character_b);
    let secondary = if primary.id == character_a.id {
        &character_b
    } else {
        &character_a
    };
    let primary_id = primary.id.clone();
    let secondary_id = secondary.id.clone();

    let merged = merge_two_characters(primary, secondary);
    let changed = update_item_holders_for_merge(&mut items, &secondary_id, &primary_id);

    save_merged_character(&pool, &merged, now_sec()).await?;
    if delete_merged {
        sqlx::query("DELETE FROM characters WHERE id = ?")
            .bind(&secondary_id)
            .execute(&pool)
            .await?;
    }
    for (item, changed) in items.iter().zip(changed) {
        if changed {
            save_merged_item(&pool, item, now_sec()).await?;
        }
    }

    let result_row = fetch_character(&pool, &primary_id)
        .await?
        .ok_or_else(|| AppError::internal("角色合并后读取失败"))?;

    Ok(Json(json!({
        "data": {
            "primaryId": primary_id,
            "deletedId": if delete_merged { json!(secondary_id) } else { Value::Null },
            "character": Character::from(result_row),
            "mergedItems": items.iter().map(item_json).collect::<Vec<_>>(),
        }
    })))
}

async fn insert_character(
    pool: &sqlx::SqlitePool,
    id: &str,
    project_id: &str,
    name: &str,
    body: &CharacterInput,
) -> AppResult<()> {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO characters (id, project_id, name, aliases, thumbnail, color, role, desire, \
         fear, belief, weakness, appearance, personality, backstory, speech_style, states, \
         relations, chapters, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(project_id)
    .bind(name)
    .bind(common::json_or_default(&body.aliases, "[]"))
    .bind(&body.thumbnail)
    .bind(&body.color)
    .bind(&body.role)
    .bind(&body.desire)
    .bind(&body.fear)
    .bind(&body.belief)
    .bind(&body.weakness)
    .bind(&body.appearance)
    .bind(&body.personality)
    .bind(&body.backstory)
    .bind(&body.speech_style)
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

async fn fetch_character(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> AppResult<Option<CharacterRow>> {
    let row = sqlx::query_as::<_, CharacterRow>(&format!("{SELECT_CHARACTER} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

fn json_array(raw: Option<&str>) -> Vec<Value> {
    raw.and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}
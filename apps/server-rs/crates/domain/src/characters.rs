//! 角色路由：与 TS `modules/characters.ts` + `character-service.ts` 对齐。
//!
//! 已覆盖：列表、搜索、详情、创建、更新（含 PUT upsert）、删除、关系增删、
//! 相似角色自动合并（`POST /merge-similar`，移植 `character-merge-service.ts`）、
//! 手动合并（`POST /:id/merge/:targetId`）。

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqliteConnection};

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
        .route("/api/characters/merge-aliases", post(merge_aliases))
        .route("/api/characters/track-chapter", post(track_chapter))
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
        .route(
            "/api/characters/{id}/appearances",
            get(list_character_appearances),
        )
}

const MAX_RELATIONS_PER_CHARACTER: usize = 200;
const MAX_RELATION_TYPE_CHARS: usize = 64;
const MAX_RELATION_DESCRIPTION_CHARS: usize = 1000;

#[derive(Debug, Clone, FromRow)]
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
    back_relations: Value,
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
            back_relations: json!([]),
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

fn is_disallowed_relation_type_char(value: char) -> bool {
    value.is_control()
        || matches!(
            value,
            '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}

fn normalize_relation_type(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_RELATION_TYPE_CHARS
        || value.chars().any(is_disallowed_relation_type_char)
    {
        return None;
    }
    Some(value.to_string())
}

fn normalize_relation_direction(value: Option<&str>) -> String {
    match value.map(|value| value.trim().to_ascii_lowercase()).as_deref() {
        Some("from") => "from",
        Some("to") => "to",
        _ => "mutual",
    }
    .to_string()
}

fn truncated_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn sanitize_relation(
    owner_id: &str,
    value: &Value,
    valid_targets: &HashSet<String>,
    chapters: &common::ChapterIndex,
) -> Option<(String, Value)> {
    if value.get("mirror").and_then(Value::as_bool) == Some(true)
        || value.get("sourceId").is_some()
    {
        return None;
    }

    let target_id = value
        .get("targetId")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if target_id.is_empty() || target_id == owner_id || !valid_targets.contains(&target_id) {
        return None;
    }

    let relation_type = normalize_relation_type(value.get("type")?.as_str()?)?;
    let direction = normalize_relation_direction(value.get("direction").and_then(Value::as_str));

    let mut relation = serde_json::Map::new();
    relation.insert("targetId".to_string(), Value::String(target_id.clone()));
    relation.insert("type".to_string(), Value::String(relation_type.clone()));
    relation.insert("direction".to_string(), Value::String(direction));

    if let Some(description) = value.get("description").and_then(Value::as_str) {
        relation.insert(
            "description".to_string(),
            Value::String(truncated_chars(
                description.trim(),
                MAX_RELATION_DESCRIPTION_CHARS,
            )),
        );
    }
    if value.get("chapterId").is_some() || value.get("chapter").is_some() {
        if let Some((chapter_id, _)) = common::normalize_anchor(value, chapters, false) {
            relation.insert("chapterId".to_string(), Value::String(chapter_id));
        }
    }

    Some((
        format!("{target_id}\u{0}{relation_type}"),
        Value::Object(relation),
    ))
}

fn finalize_relations(relations: Vec<(String, Value)>) -> Vec<Value> {
    let mut last_positions: HashMap<String, usize> = HashMap::new();
    for (index, (key, _)) in relations.iter().enumerate() {
        last_positions.insert(key.clone(), index);
    }

    let mut deduplicated: Vec<Value> = relations
        .into_iter()
        .enumerate()
        .filter(|(index, (key, _))| last_positions.get(key) == Some(index))
        .map(|(_, (_, value))| value)
        .collect();
    if deduplicated.len() > MAX_RELATIONS_PER_CHARACTER {
        deduplicated.drain(0..deduplicated.len() - MAX_RELATIONS_PER_CHARACTER);
    }
    deduplicated
}

fn sanitize_relations(
    owner_id: &str,
    values: &[Value],
    valid_targets: &HashSet<String>,
    chapters: &common::ChapterIndex,
) -> Vec<Value> {
    finalize_relations(
        values
            .iter()
            .filter_map(|value| sanitize_relation(owner_id, value, valid_targets, chapters))
            .collect(),
    )
}

fn sanitize_states(values: &[Value], chapters: &common::ChapterIndex) -> Vec<Value> {
    let mut out = Vec::new();
    for value in values {
        let Some(object) = value.as_object() else {
            out.push(value.clone());
            continue;
        };
        let mut object = object.clone();
        if value.get("chapterId").is_some() || value.get("chapter").is_some() {
            match common::normalize_anchor(value, chapters, false) {
                Some((chapter_id, _)) => {
                    object.insert("chapterId".to_string(), Value::String(chapter_id));
                    object.remove("chapter");
                }
                None => continue,
            }
        }
        out.push(Value::Object(object));
    }
    out
}

fn sanitize_chapters(values: &[Value], valid_chapters: &HashSet<String>) -> Vec<Value> {
    let mut seen = HashSet::new();
    values
        .iter()
        .filter_map(|value| value.as_str())
        .map(str::trim)
        .filter(|value| valid_chapters.contains(*value))
        .filter(|value| seen.insert((*value).to_string()))
        .map(|value| Value::String(value.to_string()))
        .collect()
}

fn rewrite_relations_for_merge(
    owner_id: &str,
    values: &[Value],
    merged_into: &HashMap<String, String>,
    valid_targets: &HashSet<String>,
    chapters: &common::ChapterIndex,
) -> Vec<Value> {
    let rewritten: Vec<Value> = values
        .iter()
        .filter_map(|relation| {
            let mut relation = relation.as_object()?.clone();
            let target_id = relation.get("targetId")?.as_str()?.to_string();
            if let Some(primary_id) = merged_into.get(&target_id) {
                relation.insert(
                    "targetId".to_string(),
                    Value::String(primary_id.clone()),
                );
            }
            Some(Value::Object(relation))
        })
        .collect();
    sanitize_relations(owner_id, &rewritten, valid_targets, chapters)
}

fn flipped_direction(direction: &str) -> &str {
    match direction {
        "from" => "to",
        "to" => "from",
        _ => "mutual",
    }
}

fn back_relations_by_character(rows: &[CharacterRow]) -> HashMap<String, Vec<Value>> {
    let mut back_relations: HashMap<String, Vec<Value>> = HashMap::new();
    for row in rows {
        for relation in json_array(row.relations.as_deref()) {
            if relation.get("mirror").and_then(Value::as_bool) == Some(true)
                || relation.get("sourceId").is_some()
            {
                continue;
            }
            let Some(target_id) = relation.get("targetId").and_then(Value::as_str) else {
                continue;
            };
            let Some(relation_type) = relation.get("type").and_then(Value::as_str) else {
                continue;
            };
            let direction = normalize_relation_direction(
                relation.get("direction").and_then(Value::as_str),
            );
            let mut item = serde_json::Map::new();
            item.insert("sourceId".to_string(), Value::String(row.id.clone()));
            item.insert(
                "targetId".to_string(),
                Value::String(target_id.to_string()),
            );
            item.insert(
                "type".to_string(),
                Value::String(relation_type.to_string()),
            );
            item.insert(
                "direction".to_string(),
                Value::String(flipped_direction(&direction).to_string()),
            );
            if let Some(description) = relation.get("description") {
                item.insert("description".to_string(), description.clone());
            }
            if let Some(chapter) = relation.get("chapter") {
                item.insert("chapter".to_string(), chapter.clone());
            }
            if let Some(chapter_id) = relation.get("chapterId") {
                item.insert("chapterId".to_string(), chapter_id.clone());
            }
            item.insert("mirror".to_string(), Value::Bool(true));
            back_relations
                .entry(target_id.to_string())
                .or_default()
                .push(Value::Object(item));
        }
    }
    back_relations
}

fn character_from_row_with_back_relations(
    row: CharacterRow,
    back_relations: &HashMap<String, Vec<Value>>,
) -> Character {
    let mut character = Character::from(row);
    character.back_relations = back_relations
        .get(&character.id)
        .cloned()
        .map(Value::Array)
        .unwrap_or_else(|| json!([]));
    character
}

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

#[derive(Debug, Deserialize)]
struct RelationDeleteQuery {
    #[serde(rename = "type")]
    relation_type: Option<String>,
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
    let back_relations = back_relations_by_character(&rows);
    let data: Vec<Character> = rows
        .into_iter()
        .map(|row| character_from_row_with_back_relations(row, &back_relations))
        .collect();
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let data = data
        .iter()
        .map(|character| {
            let mut value = serde_json::to_value(character)?;
            common::project_chapter_arrays(&mut value, chapter_index.active());
            Ok::<Value, AppError>(value)
        })
        .collect::<AppResult<Vec<_>>>()?;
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
    let back_relations = back_relations_by_character(&rows);
    let data: Vec<Character> = rows
        .into_iter()
        .map(|row| character_from_row_with_back_relations(row, &back_relations))
        .filter(|character| matches_query(character, &query))
        .collect();
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let data = data
        .iter()
        .map(|character| {
            let mut value = serde_json::to_value(character)?;
            common::project_chapter_arrays(&mut value, chapter_index.active());
            Ok::<Value, AppError>(value)
        })
        .collect::<AppResult<Vec<_>>>()?;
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

const MIN_ALIAS_CHARS: usize = 2;
const MAX_ALIAS_CHARS: usize = 20;
const MAX_ALIASES_PER_CHARACTER: usize = 50;
const MAX_CHAPTER_CONTENT_CHARS: usize = 2_000_000;

/// 匹配归一化：全角 ASCII -> 半角、全角空格 -> 空格、去零宽字符、小写、空白折叠。
fn normalize_match_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;
    for raw in value.chars() {
        if matches!(raw, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}') {
            continue;
        }
        let ch = if ('\u{FF01}'..='\u{FF5E}').contains(&raw) {
            char::from_u32(raw as u32 - 0xFEE0).unwrap_or(raw)
        } else if raw == '\u{3000}' {
            ' '
        } else {
            raw
        };
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

/// 别名中禁止出现的字符：控制字符、HTML 尖括号、零宽字符。
fn is_unsafe_alias_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '<' | '>' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}'
        )
}

/// 去重/合并键：归一化后仅保留字母数字。
fn person_key(value: &str) -> String {
    normalize_match_text(value)
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

/// 按 created_at ASC、id ASC 稳定排序（与列表契约一致）。
fn sort_character_rows(rows: &mut [CharacterRow]) {
    rows.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// 角色名 + 全部别名（已归一化）；空值丢弃。
fn character_match_keys(row: &CharacterRow) -> Vec<String> {
    let mut keys = Vec::new();
    let name = normalize_match_text(&row.name);
    if !name.is_empty() {
        keys.push(name);
    }
    for alias in json_array(row.aliases.as_deref()) {
        let Some(alias) = alias.as_str() else {
            continue;
        };
        let key = normalize_match_text(alias);
        if !key.is_empty() {
            keys.push(key);
        }
    }
    keys
}

fn decode_html_entities_light(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&' {
            let mut end = i + 1;
            while end < chars.len() && end - i <= 12 && chars[end] != ';' {
                end += 1;
            }
            if end < chars.len() && chars[end] == ';' {
                let entity: String = chars[i + 1..end].iter().collect();
                let decoded = match entity.as_str() {
                    "nbsp" => Some(' '),
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "#39" | "#x27" | "#X27" => Some('\''),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        u32::from_str_radix(&entity[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if entity.starts_with('#') => {
                        entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 轻量 HTML 兜底：剥掉标签后解码常用实体（单次解码）。
fn html_to_text_light(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<'
            && i + 1 < chars.len()
            && (chars[i + 1].is_ascii_alphabetic() || chars[i + 1] == '/' || chars[i + 1] == '!')
        {
            let mut end = i + 1;
            while end < chars.len() && chars[end] != '>' {
                end += 1;
            }
            if end < chars.len() {
                i = end + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    decode_html_entities_light(&out)
}

fn optional_trimmed_string(body: &Value, key: &str) -> AppResult<Option<String>> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(_) => Err(AppError::validation("请求参数验证失败")),
    }
}

/// 合并别名：按 id 优先、否则精确 name 查找；只做并集，不删除已有别名。
async fn merge_aliases(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    if !body.is_object() {
        return Err(AppError::validation("请求参数验证失败"));
    }
    let id = optional_trimmed_string(&body, "id")?;
    let name = optional_trimmed_string(&body, "name")?;
    if id.is_none() && name.is_none() {
        return Err(AppError::bad_request("需要 id 或 name"));
    }
    let alias_items = match body.get("aliases") {
        Some(Value::Array(items)) => items,
        _ => return Err(AppError::bad_request("aliases 必须是数组")),
    };
    if alias_items.len() > MAX_ALIASES_PER_CHARACTER {
        return Err(AppError::bad_request(format!(
            "aliases 最多 {MAX_ALIASES_PER_CHARACTER} 个"
        )));
    }
    let mut requested = Vec::with_capacity(alias_items.len());
    for item in alias_items {
        let Some(alias) = item.as_str() else {
            return Err(AppError::bad_request("aliases 必须是字符串数组"));
        };
        requested.push(alias.to_string());
    }

    let pool = common::open_project(&state, &project_id).await?;
    let mut tx = pool.begin().await?;
    let mut rows = fetch_all_character_rows_conn(&mut tx, &project_id).await?;
    sort_character_rows(&mut rows);
    let index = match id.as_deref() {
        Some(id) => rows.iter().position(|row| row.id == id),
        None => {
            let name = name.as_deref().expect("name checked above");
            rows.iter().position(|row| row.name == name)
        }
    };
    let Some(index) = index else {
        return Err(AppError::not_found("角色不存在"));
    };
    let mut row = rows.remove(index);
    let mut aliases = json_array(row.aliases.as_deref());

    let name_text_key = normalize_match_text(&row.name);
    let name_person_key = person_key(&row.name);
    let mut seen: HashSet<String> = aliases
        .iter()
        .filter_map(Value::as_str)
        .map(person_key)
        .filter(|key| !key.is_empty())
        .collect();
    let remaining = MAX_ALIASES_PER_CHARACTER.saturating_sub(aliases.len());

    let mut added: Vec<String> = Vec::new();
    for raw in requested {
        let alias = raw.trim();
        if alias.chars().any(is_unsafe_alias_char) {
            continue;
        }
        let alias_len = alias.chars().count();
        if !(MIN_ALIAS_CHARS..=MAX_ALIAS_CHARS).contains(&alias_len) {
            continue;
        }
        let key = person_key(alias);
        if key.is_empty() {
            continue;
        }
        if normalize_match_text(alias) == name_text_key
            || (!name_person_key.is_empty() && key == name_person_key)
        {
            continue;
        }
        if !seen.insert(key) {
            continue;
        }
        if added.len() >= remaining {
            break;
        }
        added.push(alias.to_string());
    }

    if !added.is_empty() {
        for alias in &added {
            aliases.push(Value::String(alias.clone()));
        }
        let serialized = serde_json::to_string(&Value::Array(aliases))?;
        sqlx::query(
            "UPDATE characters SET aliases = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(&serialized)
        .bind(now_sec())
        .bind(&row.id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
        row.aliases = Some(serialized);
    }
    tx.commit().await?;

    let all_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&all_rows);
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let mut data = serde_json::to_value(character_from_row_with_back_relations(
        row,
        &back_relations,
    ))?;
    common::project_chapter_arrays(&mut data, chapter_index.active());

    Ok(Json(json!({
        "data": {
            "character": data,
            "added": added,
        }
    })))
}

/// 按 name + aliases 维护角色在当前章的出场引用；只影响当前章。
async fn track_chapter(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    if !body.is_object() {
        return Err(AppError::validation("请求参数验证失败"));
    }
    let chapter_id = match body.get("chapterId") {
        Some(Value::String(value)) if !value.trim().is_empty() => value.trim().to_string(),
        _ => return Err(AppError::bad_request("chapterId 不能为空")),
    };
    let raw_content = match body.get("chapterContent") {
        Some(Value::String(value)) => value.as_str(),
        _ => return Err(AppError::bad_request("chapterContent 必须是字符串")),
    };
    if raw_content.chars().count() > MAX_CHAPTER_CONTENT_CHARS {
        return Err(AppError::bad_request("chapterContent 过长"));
    }

    let pool = common::open_project(&state, &project_id).await?;
    let mut tx = pool.begin().await?;
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT id FROM chapters WHERE id = ? AND project_id = ? AND deleted_at IS NULL",
    )
    .bind(&chapter_id)
    .bind(&project_id)
    .fetch_optional(&mut *tx)
    .await?;
    if exists.is_none() {
        return Err(AppError::not_found("章节不存在"));
    }

    let text = if raw_content.contains('<') {
        html_to_text_light(raw_content)
    } else {
        raw_content.to_string()
    };
    if text.trim().is_empty() {
        return Ok(Json(json!({
            "data": { "added": [], "removed": [] }
        })));
    }
    let content = normalize_match_text(&text);
    if content.is_empty() {
        return Ok(Json(json!({
            "data": { "added": [], "removed": [] }
        })));
    }

    let mut rows = fetch_all_character_rows_conn(&mut tx, &project_id).await?;
    sort_character_rows(&mut rows);
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut updates: Vec<(String, Vec<Value>)> = Vec::new();
    for row in &rows {
        let matched = character_match_keys(row)
            .iter()
            .any(|key| content.contains(key.as_str()));
        let mut chapters = json_array(row.chapters.as_deref());
        let has_chapter = chapters
            .iter()
            .any(|value| value.as_str() == Some(chapter_id.as_str()));
        if matched && !has_chapter {
            chapters.push(Value::String(chapter_id.clone()));
            added.push(json!({ "id": row.id, "name": row.name }));
            updates.push((row.id.clone(), chapters));
        } else if !matched && has_chapter {
            chapters.retain(|value| value.as_str() != Some(chapter_id.as_str()));
            removed.push(json!({ "id": row.id, "name": row.name }));
            updates.push((row.id.clone(), chapters));
        }
    }

    for (character_id, chapters) in updates {
        sqlx::query(
            "UPDATE characters SET chapters = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(serde_json::to_string(&Value::Array(chapters))?)
        .bind(now_sec())
        .bind(character_id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    Ok(Json(json!({
        "data": {
            "added": added,
            "removed": removed,
        }
    })))
}

async fn get_character(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&rows);
    let row = rows
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let mut data = serde_json::to_value(character_from_row_with_back_relations(
        row,
        &back_relations,
    ))?;
    common::project_chapter_arrays(&mut data, chapter_index.active());
    Ok(Json(json!({ "data": data })))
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
    let valid_targets = project_character_ids(&pool, &project_id).await?;
    let valid_chapters = project_chapter_ids(&pool, &project_id).await?;
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let relations = sanitize_relations(
        &id,
        body.relations
            .as_ref()
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default(),
        &valid_targets,
        &chapter_index,
    );
    let chapters = sanitize_chapters(
        body.chapters
            .as_ref()
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default(),
        &valid_chapters,
    );
    let states = sanitize_states(
        body.states
            .as_ref()
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default(),
        &chapter_index,
    );
    insert_character(
        &pool,
        &id,
        &project_id,
        &name,
        &body,
        &relations,
        &chapters,
        &states,
    )
    .await?;
    let row = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色写入后读取失败"))?;
    let all_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&all_rows);
    let character = character_from_row_with_back_relations(row, &back_relations);
    // TS createCharacter 展开请求 DTO，未提供的可选字段是 undefined → 省略键。
    let mut data = common::omit_null_keys(
        &character,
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
    common::project_chapter_arrays(&mut data, chapter_index.active());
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

    let existing = fetch_character(&pool, &project_id, &id).await?;
    let Some(existing) = existing else {
        // PUT upsert：不存在则按创建语义新建。
        let name = body
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request("角色名称不能为空"))?
            .to_string();
        let valid_targets = project_character_ids(&pool, &project_id).await?;
        let valid_chapters = project_chapter_ids(&pool, &project_id).await?;
        let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
        let relations = sanitize_relations(
            &id,
            body.relations
                .as_ref()
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            &valid_targets,
            &chapter_index,
        );
        let chapters = sanitize_chapters(
            body.chapters
                .as_ref()
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            &valid_chapters,
        );
        let states = sanitize_states(
            body.states
                .as_ref()
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            &chapter_index,
        );
        insert_character(
            &pool,
            &id,
            &project_id,
            &name,
            &body,
            &relations,
            &chapters,
            &states,
        )
        .await?;
        let row = fetch_character(&pool, &project_id, &id)
            .await?
            .ok_or_else(|| AppError::internal("角色写入后读取失败"))?;
        let all_rows = fetch_all_character_rows(&pool, &project_id).await?;
        let back_relations = back_relations_by_character(&all_rows);
        let mut data = serde_json::to_value(character_from_row_with_back_relations(
            row,
            &back_relations,
        ))?;
        common::project_chapter_arrays(&mut data, chapter_index.active());
        return Ok((
            StatusCode::CREATED,
            Json(json!({ "data": data })),
        ));
    };

    let name = match body.name.as_deref() {
        Some(value) if value.trim().is_empty() => {
            return Err(AppError::bad_request("角色名称不能为空"))
        }
        Some(value) => value.trim().to_string(),
        None => existing.name,
    };

    let valid_targets = project_character_ids(&pool, &project_id).await?;
    let valid_chapters = project_chapter_ids(&pool, &project_id).await?;
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let relations = match body.relations.as_ref() {
        Some(Value::Array(values)) => {
            sanitize_relations(&id, values, &valid_targets, &chapter_index)
        }
        Some(_) => Vec::new(),
        None => json_array(existing.relations.as_deref()),
    };
    let chapters = match body.chapters.as_ref() {
        Some(Value::Array(values)) => sanitize_chapters(values, &valid_chapters),
        Some(_) => Vec::new(),
        None => json_array(existing.chapters.as_deref()),
    };
    let states = match body.states.as_ref() {
        Some(Value::Array(values)) => sanitize_states(values, &chapter_index),
        Some(_) => Vec::new(),
        None => json_array(existing.states.as_deref()),
    };

    sqlx::query(
        "UPDATE characters SET name = ?, aliases = ?, thumbnail = ?, color = ?, role = ?, \
         desire = ?, fear = ?, belief = ?, weakness = ?, appearance = ?, personality = ?, \
         backstory = ?, speech_style = ?, states = ?, relations = ?, chapters = ?, tags = ?, \
         updated_at = ? WHERE id = ? AND project_id = ?",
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
    .bind(serde_json::to_string(&Value::Array(states))?)
    .bind(serde_json::to_string(&relations)?)
    .bind(serde_json::to_string(&chapters)?)
    .bind(common::merge_json_field(&body.tags, existing.tags))
    .bind(now_sec())
    .bind(&id)
    .bind(&project_id)
    .execute(&pool)
    .await?;

    let row = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色更新后读取失败"))?;
    let all_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&all_rows);
    let mut data = serde_json::to_value(character_from_row_with_back_relations(
        row,
        &back_relations,
    ))?;
    common::project_chapter_arrays(&mut data, chapter_index.active());
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}

async fn delete_character(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let mut tx = pool.begin().await?;
    let rows = fetch_all_character_rows_conn(&mut tx, &project_id).await?;
    let mut removed_relations = 0usize;
    for row in rows.iter().filter(|row| row.id != id) {
        let relations = json_array(row.relations.as_deref());
        let retained: Vec<Value> = relations
            .iter()
            .filter(|relation| relation.get("targetId").and_then(Value::as_str) != Some(id.as_str()))
            .cloned()
            .collect();
        let removed = relations.len().saturating_sub(retained.len());
        if removed == 0 {
            continue;
        }
        removed_relations += removed;
        sqlx::query(
            "UPDATE characters SET relations = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(serde_json::to_string(&Value::Array(retained))?)
        .bind(now_sec())
        .bind(&row.id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query("DELETE FROM characters WHERE id = ? AND project_id = ?")
        .bind(&id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({
        "data": {
            "success": true,
            "removedRelations": removed_relations
        }
    })))
}

async fn add_relation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let existing = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;

    let target_id = body
        .get("targetId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if target_id.is_empty() {
        return Err(AppError::bad_request("缺少 targetId"));
    }
    if target_id == id {
        return Err(AppError::bad_request("不能建立与自身的关系"));
    }

    let raw_type = body
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let relation_type = normalize_relation_type(raw_type).ok_or_else(|| {
        if raw_type.trim().is_empty() {
            AppError::bad_request("关系类型不能为空")
        } else if raw_type.trim().chars().count() > MAX_RELATION_TYPE_CHARS {
            AppError::bad_request("关系类型过长")
        } else {
            AppError::bad_request("关系类型含非法字符")
        }
    })?;

    let valid_targets = project_character_ids(&pool, &project_id).await?;
    if !valid_targets.contains(&target_id) {
        return Err(AppError::not_found("目标角色不存在"));
    }
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;

    let mut relations = sanitize_relations(
        &id,
        &json_array(existing.relations.as_deref()),
        &valid_targets,
        &chapter_index,
    );
    let existing_index = relations.iter().position(|relation| {
        relation.get("targetId").and_then(Value::as_str) == Some(target_id.as_str())
            && relation.get("type").and_then(Value::as_str) == Some(relation_type.as_str())
    });

    let direction = normalize_relation_direction(body.get("direction").and_then(Value::as_str));
    let status = if let Some(index) = existing_index {
        let relation = relations[index]
            .as_object_mut()
            .ok_or_else(|| AppError::internal("关系数据格式错误"))?;
        relation.insert("direction".to_string(), Value::String(direction));
        if let Some(description) = body.get("description") {
            match description.as_str() {
                Some(description) => {
                    relation.insert(
                        "description".to_string(),
                        Value::String(truncated_chars(
                            description.trim(),
                            MAX_RELATION_DESCRIPTION_CHARS,
                        )),
                    );
                }
                None => {
                    relation.remove("description");
                }
            }
        }
        if body.get("chapterId").is_some() || body.get("chapter").is_some() {
            relation.remove("chapter");
            relation.remove("chapterId");
            if let Some((chapter_id, _)) = common::normalize_anchor(&body, &chapter_index, false) {
                relation.insert("chapterId".to_string(), Value::String(chapter_id));
            }
        }
        StatusCode::OK
    } else {
        if relations.len() >= MAX_RELATIONS_PER_CHARACTER {
            return Err(AppError::bad_request("关系数量已达上限"));
        }
        let mut relation = serde_json::Map::new();
        relation.insert("targetId".to_string(), Value::String(target_id));
        relation.insert("type".to_string(), Value::String(relation_type));
        relation.insert("direction".to_string(), Value::String(direction));
        if let Some(description) = body.get("description").and_then(Value::as_str) {
            relation.insert(
                "description".to_string(),
                Value::String(truncated_chars(
                    description.trim(),
                    MAX_RELATION_DESCRIPTION_CHARS,
                )),
            );
        }
        if body.get("chapterId").is_some() || body.get("chapter").is_some() {
            if let Some((chapter_id, _)) = common::normalize_anchor(&body, &chapter_index, false) {
                relation.insert("chapterId".to_string(), Value::String(chapter_id));
            }
        }
        relations.push(Value::Object(relation));
        StatusCode::CREATED
    };

    let serialized = serde_json::to_string(&Value::Array(relations))?;
    sqlx::query(
        "UPDATE characters SET relations = ?, updated_at = ? WHERE id = ? AND project_id = ?",
    )
        .bind(serialized)
        .bind(now_sec())
        .bind(&id)
        .bind(&project_id)
        .execute(&pool)
        .await?;

    let row = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色更新后读取失败"))?;
    let all_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&all_rows);
    let mut data = serde_json::to_value(character_from_row_with_back_relations(
        row,
        &back_relations,
    ))?;
    common::project_chapter_arrays(&mut data, chapter_index.active());
    Ok((status, Json(json!({ "data": data }))))
}

async fn remove_relation(
    State(state): State<AppState>,
    Path((id, target_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(query): Query<RelationDeleteQuery>,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let existing = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    if target_id.is_empty() {
        return Err(AppError::bad_request("缺少 targetId"));
    }
    let relation_type = query
        .relation_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let original_relations = json_array(existing.relations.as_deref());
    let relations: Vec<Value> = original_relations
        .iter()
        .into_iter()
        .filter(|relation| {
            if relation.get("targetId").and_then(Value::as_str) != Some(target_id.as_str()) {
                return true;
            }
            relation_type.is_some_and(|wanted| {
                relation.get("type").and_then(Value::as_str) != Some(wanted)
            })
        })
        .cloned()
        .collect();
    let deleted_count = original_relations.len().saturating_sub(relations.len());
    if deleted_count > 0 {
        let serialized = serde_json::to_string(&Value::Array(relations))?;
        sqlx::query(
            "UPDATE characters SET relations = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(serialized)
        .bind(now_sec())
        .bind(&id)
        .bind(&project_id)
        .execute(&pool)
        .await?;
    }

    let row = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::internal("角色更新后读取失败"))?;
    let all_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&all_rows);
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let mut data = serde_json::to_value(character_from_row_with_back_relations(
        row,
        &back_relations,
    ))?;
    common::project_chapter_arrays(&mut data, chapter_index.active());
    Ok(Json(json!({
        "data": data,
        "meta": { "deletedCount": deleted_count }
    })))
}

#[derive(Debug, FromRow)]
struct AppearanceChapterRow {
    id: String,
    title: String,
    #[sqlx(rename = "order")]
    order: i64,
    word_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CharacterAppearance {
    chapter_id: String,
    order: i64,
    title: String,
    word_count: i64,
}

async fn list_character_appearances(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let character = fetch_character(&pool, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;

    let chapter_ids: HashSet<String> = json_array(character.chapters.as_deref())
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect();

    let rows = sqlx::query_as::<_, AppearanceChapterRow>(
        "SELECT id, title, \"order\", word_count FROM chapters \
         WHERE project_id = ? AND deleted_at IS NULL \
         ORDER BY \"order\" ASC, created_at ASC",
    )
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let appearances: Vec<CharacterAppearance> = rows
        .into_iter()
        .filter(|row| chapter_ids.contains(&row.id))
        .map(|row| CharacterAppearance {
            chapter_id: row.id,
            order: row.order,
            title: row.title,
            word_count: row.word_count,
        })
        .collect();
    Ok(Json(json!({ "data": appearances })))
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
    chapters: Vec<Value>,
    tags: Vec<Value>,
    created_at: i64,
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
            chapters: json_values(&row.chapters),
            tags: json_values(&row.tags),
            created_at: db_ts_to_ms(row.created_at),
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

    // 章节：章节 id 并集，保持主角色在前并去重。
    let mut chapters: Vec<Value> = Vec::new();
    for chapter in primary.chapters.iter().chain(secondary.chapters.iter()) {
        let Some(chapter_id) = chapter.as_str() else {
            continue;
        };
        let duplicate = chapters
            .iter()
            .any(|existing| existing.as_str() == Some(chapter_id));
        if !duplicate {
            chapters.push(chapter.clone());
        }
    }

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

    // 关系：以 (targetId, type) 为键；重复键拼接 description；最后移除指向自身/被合并角色的关系。
    let mut relation_keys: Vec<Option<String>> = Vec::new();
    let mut relations: Vec<Value> = Vec::new();
    for relation in primary.relations.iter().chain(secondary.relations.iter()) {
        let key = relation_target_id(relation).and_then(|target_id| {
            relation_type_value(relation).map(|relation_type| {
                format!("{target_id}\u{0}{relation_type}")
            })
        });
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

fn relation_type_value(relation: &Value) -> Option<&str> {
    relation.get("type").and_then(Value::as_str)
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
) -> (
    Vec<MergeCharacter>,
    usize,
    Vec<Value>,
    HashMap<String, String>,
) {
    if characters.len() < 2 {
        return (characters.to_vec(), 0, Vec::new(), HashMap::new());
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
    let mut merged_into: HashMap<String, String> = HashMap::new();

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
            merged_into.insert(characters[member].id.clone(), primary.id.clone());
            update_item_holders_for_merge(items, &characters[member].id, &primary.id);
            merge_log.push(json!({
                "from": characters[member].name,
                "into": primary.name,
            }));
            merge_count += 1;
        }
        merged.push(result);
    }

    (merged, merge_count, merge_log, merged_into)
}

async fn save_merged_character(
    conn: &mut SqliteConnection,
    character: &MergeCharacter,
    updated_at: i64,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE characters SET project_id = ?, name = ?, aliases = ?, thumbnail = ?, color = ?, \
         role = ?, desire = ?, fear = ?, belief = ?, weakness = ?, appearance = ?, personality = ?, \
         backstory = ?, speech_style = ?, states = ?, relations = ?, chapters = ?, tags = ?, \
         updated_at = ? WHERE id = ? AND project_id = ?",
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
    .bind(&character.project_id)
    .execute(conn)
    .await?;
    Ok(())
}

async fn save_merged_item(
    conn: &mut SqliteConnection,
    item: &MergeItem,
    updated_at: i64,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE items SET project_id = ?, name = ?, type = ?, description = ?, thumbnail = ?, \
         color = ?, credit_price = ?, states = ?, holders = ?, current_holders = ?, relations = ?, \
         chapters = ?, tags = ?, updated_at = ? WHERE id = ? AND project_id = ?",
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
    .bind(&item.project_id)
    .execute(conn)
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
    let mut tx = pool.begin().await?;
    let character_rows = fetch_all_character_rows_conn(&mut tx, &project_id).await?;
    let item_rows = fetch_all_merge_items_conn(&mut tx, &project_id).await?;

    let characters: Vec<MergeCharacter> = character_rows.into_iter().map(Into::into).collect();
    let original_ids: Vec<String> = characters.iter().map(|c| c.id.clone()).collect();
    let mut items: Vec<MergeItem> = item_rows.into_iter().map(Into::into).collect();

    let (mut merged_characters, merge_count, merge_log, merged_into) =
        merge_similar(&characters, &mut items);

    let merged_ids: HashSet<String> = merged_characters
        .iter()
        .map(|character| character.id.clone())
        .collect();
    let deleted_ids: Vec<String> = original_ids
        .into_iter()
        .filter(|id| !merged_ids.contains(id))
        .collect();
    let valid_chapters = project_chapter_ids_conn(&mut tx, &project_id).await?;
    let chapter_index = common::ChapterIndex::load_conn(&mut tx, &project_id).await?;
    for character in &mut merged_characters {
        character.relations = rewrite_relations_for_merge(
            &character.id,
            &character.relations,
            &merged_into,
            &merged_ids,
            &chapter_index,
        );
        character.chapters = sanitize_chapters(&character.chapters, &valid_chapters);
    }

    // TS 路由对 result.mergedCharacters 逐个 updateCharacter（含未合并的单角色）。
    for character in &merged_characters {
        save_merged_character(&mut tx, character, now_sec()).await?;
    }
    for id in &deleted_ids {
        sqlx::query("DELETE FROM characters WHERE id = ? AND project_id = ?")
            .bind(id)
            .bind(&project_id)
            .execute(&mut *tx)
            .await?;
    }
    // 与 TS 一致：合并后的完整物品列表全部回写。
    for item in &items {
        save_merged_item(&mut tx, item, now_sec()).await?;
    }
    tx.commit().await?;

    let final_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&final_rows);
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let merged_responses: Vec<Value> = merged_characters
        .iter()
        .filter_map(|character| {
            final_rows
                .iter()
                .find(|row| row.id == character.id)
                .cloned()
                .map(|row| character_from_row_with_back_relations(row, &back_relations))
        })
        .map(|character| {
            let mut value = serde_json::to_value(&character)?;
            common::project_chapter_arrays(&mut value, chapter_index.active());
            Ok::<Value, AppError>(value)
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(Json(json!({
        "data": {
            "mergeCount": merge_count,
            "mergeLog": merge_log,
            "mergedCharacters": merged_responses,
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

    let mut tx = pool.begin().await?;
    let character_a = fetch_character_conn(&mut tx, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    let character_b = fetch_character_conn(&mut tx, &project_id, &target_id)
        .await?
        .ok_or_else(|| AppError::not_found("角色不存在"))?;
    let all_rows = fetch_all_character_rows_conn(&mut tx, &project_id).await?;
    let character_a: MergeCharacter = character_a.into();
    let character_b: MergeCharacter = character_b.into();

    let item_rows = fetch_all_merge_items_conn(&mut tx, &project_id).await?;
    let mut items: Vec<MergeItem> = item_rows.into_iter().map(Into::into).collect();

    let primary = pick_primary_character(&character_a, &character_b);
    let secondary = if primary.id == character_a.id {
        &character_b
    } else {
        &character_a
    };
    let primary_id = primary.id.clone();
    let secondary_id = secondary.id.clone();

    let mut merged = merge_two_characters(primary, secondary);
    let changed = update_item_holders_for_merge(&mut items, &secondary_id, &primary_id);
    let mut valid_targets: HashSet<String> = all_rows.iter().map(|row| row.id.clone()).collect();
    if delete_merged {
        valid_targets.remove(&secondary_id);
    }
    let valid_chapters = project_chapter_ids_conn(&mut tx, &project_id).await?;
    let chapter_index = common::ChapterIndex::load_conn(&mut tx, &project_id).await?;
    let merged_into = HashMap::from([(secondary_id.clone(), primary_id.clone())]);
    merged.relations = rewrite_relations_for_merge(
        &merged.id,
        &merged.relations,
        &merged_into,
        &valid_targets,
        &chapter_index,
    );
    merged.chapters = sanitize_chapters(&merged.chapters, &valid_chapters);

    save_merged_character(&mut tx, &merged, now_sec()).await?;
    for row in all_rows
        .iter()
        .filter(|row| row.id != primary_id && (!delete_merged || row.id != secondary_id))
    {
        let original = json_array(row.relations.as_deref());
        let rewritten = rewrite_relations_for_merge(
            &row.id,
            &original,
            &merged_into,
            &valid_targets,
            &chapter_index,
        );
        if rewritten != original {
            sqlx::query(
                "UPDATE characters SET relations = ?, updated_at = ? \
                 WHERE id = ? AND project_id = ?",
            )
            .bind(serde_json::to_string(&Value::Array(rewritten))?)
            .bind(now_sec())
            .bind(&row.id)
            .bind(&project_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    if delete_merged {
        sqlx::query("DELETE FROM characters WHERE id = ? AND project_id = ?")
            .bind(&secondary_id)
            .bind(&project_id)
            .execute(&mut *tx)
            .await?;
    }
    for (item, changed) in items.iter().zip(changed) {
        if changed {
            save_merged_item(&mut tx, item, now_sec()).await?;
        }
    }
    tx.commit().await?;

    let result_row = fetch_character(&pool, &project_id, &primary_id)
        .await?
        .ok_or_else(|| AppError::internal("角色合并后读取失败"))?;
    let final_rows = fetch_all_character_rows(&pool, &project_id).await?;
    let back_relations = back_relations_by_character(&final_rows);
    let chapter_index = common::ChapterIndex::load(&pool, &project_id).await?;
    let mut character_value = serde_json::to_value(character_from_row_with_back_relations(
        result_row,
        &back_relations,
    ))?;
    common::project_chapter_arrays(&mut character_value, chapter_index.active());

    Ok(Json(json!({
        "data": {
            "primaryId": primary_id,
            "deletedId": if delete_merged { json!(secondary_id) } else { Value::Null },
            "character": character_value,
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
    relations: &[Value],
    chapters: &[Value],
    states: &[Value],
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
    .bind(serde_json::to_string(&Value::Array(states.to_vec()))?)
    .bind(serde_json::to_string(&Value::Array(relations.to_vec()))?)
    .bind(serde_json::to_string(&Value::Array(chapters.to_vec()))?)
    .bind(common::json_or_default(&body.tags, "[]"))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn fetch_character(
    pool: &sqlx::SqlitePool,
    project_id: &str,
    id: &str,
) -> AppResult<Option<CharacterRow>> {
    let row = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE id = ? AND project_id = ?"
    ))
        .bind(id)
        .bind(project_id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

async fn fetch_character_conn(
    conn: &mut SqliteConnection,
    project_id: &str,
    id: &str,
) -> AppResult<Option<CharacterRow>> {
    let row = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

async fn fetch_all_character_rows(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> AppResult<Vec<CharacterRow>> {
    let rows = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE project_id = ?"
    ))
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

async fn fetch_all_character_rows_conn(
    conn: &mut SqliteConnection,
    project_id: &str,
) -> AppResult<Vec<CharacterRow>> {
    let rows = sqlx::query_as::<_, CharacterRow>(&format!(
        "{SELECT_CHARACTER} WHERE project_id = ?"
    ))
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

async fn project_character_ids(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> AppResult<HashSet<String>> {
    let ids = sqlx::query_scalar("SELECT id FROM characters WHERE project_id = ?")
        .bind(project_id)
        .fetch_all(pool)
        .await?;
    Ok(ids.into_iter().collect())
}

async fn project_chapter_ids(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> AppResult<HashSet<String>> {
    let ids = sqlx::query_scalar("SELECT id FROM chapters WHERE project_id = ?")
        .bind(project_id)
        .fetch_all(pool)
        .await?;
    Ok(ids.into_iter().collect())
}

async fn project_chapter_ids_conn(
    conn: &mut SqliteConnection,
    project_id: &str,
) -> AppResult<HashSet<String>> {
    let ids = sqlx::query_scalar("SELECT id FROM chapters WHERE project_id = ?")
        .bind(project_id)
        .fetch_all(&mut *conn)
        .await?;
    Ok(ids.into_iter().collect())
}

async fn fetch_all_merge_items_conn(
    conn: &mut SqliteConnection,
    project_id: &str,
) -> AppResult<Vec<MergeItemRow>> {
    let rows = sqlx::query_as::<_, MergeItemRow>(&format!(
        "{SELECT_MERGE_ITEM} WHERE project_id = ?"
    ))
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

fn json_array(raw: Option<&str>) -> Vec<Value> {
    raw.and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}

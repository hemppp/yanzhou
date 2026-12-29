//! 角色模型与接口。
//!
//! 对应后端 `apps/server-rs/crates/domain/src/characters.rs`：
//! 列表 / 创建 / 更新（PUT upsert）/ 删除、关系专用接口（幂等 upsert / 按 type
//! 精准删除）、出场章节，以及相似角色自动合并与手动合并。
//!
//! 数据契约见 `docs/design/character-module-p0-contract.md`：
//! - `relations` 仍以 JSON 数组存储（owner 视角），唯一键 `(ownerId, targetId, type)`；
//! - 读取时后端额外返回只读 `backRelations`（反向视图，带 `mirror: true`），
//!   前端不得回写；
//! - `chapters` 存章节 id 字符串数组。

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::fields::{
    body, detail_from_fields, finish, list_field, non_empty, opt_text, put_list,
    put_opt_string, put_opt_text, put_text, put_value_list, select, split_list, text, textarea,
};
use super::model::{EntityHandle, EntityKind, EntityModel, FieldDef};
use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

/// 角色定位枚举（前后端与关系图统一）：`protagonist/femaleLead/supporting/minor`。
pub const ROLE_OPTIONS: &[(&str, &str)] = &[
    ("", "未设定"),
    ("protagonist", "主角"),
    ("femaleLead", "女主"),
    ("supporting", "配角"),
    ("minor", "路人甲"),
];

/// 关系方向枚举（从 owner 视角表述）。
pub const DIRECTION_OPTIONS: &[(&str, &str)] = &[
    ("from", "当前角色 → 对方"),
    ("to", "对方 → 当前角色"),
    ("mutual", "双向"),
];

/// 规范化角色定位：枚举外的旧值视为未设定（空串）。
pub fn role_value(role: Option<&str>) -> &'static str {
    match role.map(str::trim).unwrap_or_default() {
        "protagonist" => "protagonist",
        "femaleLead" => "femaleLead",
        "supporting" => "supporting",
        "minor" => "minor",
        _ => "",
    }
}

/// 定位中文标签；空值 / 未知值显示「未设定」。
pub fn role_label(role: Option<&str>) -> &'static str {
    match role_value(role) {
        "protagonist" => "主角",
        "femaleLead" => "女主",
        "supporting" => "配角",
        "minor" => "路人甲",
        _ => "未设定",
    }
}

/// 定位对应的 CSS 类后缀（颜色走 `styles/web-rs.css` 里的视觉 token）。
pub fn role_class(role: Option<&str>) -> &'static str {
    match role_value(role) {
        "protagonist" => "protagonist",
        "femaleLead" => "female-lead",
        "supporting" => "supporting",
        "minor" => "minor",
        _ => "none",
    }
}

/// 头像首字：姓名第一个字符；空名用 `?`。
pub fn name_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().collect::<String>())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "?".to_string())
}

/// 规范化方向：缺省 / 非法值统一为 `mutual`。
pub fn normalize_direction(direction: Option<&str>) -> &'static str {
    match direction.map(str::trim).unwrap_or_default() {
        "from" => "from",
        "to" => "to",
        _ => "mutual",
    }
}

/// 方向中文标签（表单选项文案）。
pub fn direction_label(direction: &str) -> &'static str {
    match normalize_direction(Some(direction)) {
        "from" => "当前角色 → 对方",
        "to" => "对方 → 当前角色",
        _ => "双向",
    }
}

/// 关系方向显示：`from` 当前角色 → 对方，`to` 对方 → 当前角色，`mutual` 双向。
pub fn direction_arrow(direction: &str, owner: &str, target: &str) -> String {
    match normalize_direction(Some(direction)) {
        "from" => format!("{owner} → {target}"),
        "to" => format!("{target} → {owner}"),
        _ => format!("{owner} ↔ {target}"),
    }
}

/// 章节号 / 章节字段的宽松解析（兼容历史数字与字符串）。
pub fn chapter_number(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.round() as i64)),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// 与后端 `Character` JSON 合同一致（camelCase）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub desire: Option<String>,
    #[serde(default)]
    pub fear: Option<String>,
    #[serde(default)]
    pub belief: Option<String>,
    #[serde(default)]
    pub weakness: Option<String>,
    #[serde(default)]
    pub appearance: Option<String>,
    #[serde(default)]
    pub personality: Option<String>,
    #[serde(default)]
    pub backstory: Option<String>,
    #[serde(default)]
    pub speech_style: Option<String>,
    #[serde(default)]
    pub states: Vec<Value>,
    #[serde(default)]
    pub relations: Vec<Value>,
    /// 只读反向视图：由后端按其他角色的 `relations` 推导，禁止回写。
    #[serde(default)]
    pub back_relations: Vec<Value>,
    #[serde(default)]
    pub chapters: Vec<Value>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// 单条关系（owner 视角；`mirror: true` 表示 `backRelations` 只读视图）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterRelation {
    pub target_id: String,
    pub rel_type: String,
    pub direction: Option<String>,
    pub description: Option<String>,
    /// 新契约：关系锚点章节 id（优先用它解析章节标题）。
    pub chapter_id: Option<String>,
    /// 旧字段：章节序号（仅作兼容展示；`chapterId` 存在时忽略）。
    pub chapter: Option<Value>,
    pub mirror: bool,
    pub source_id: Option<String>,
}

impl CharacterRelation {
    /// 从 JSON 宽松解析：缺字段 / 类型不符时按缺省处理，不因脏数据丢整条。
    pub fn from_value(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let text = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            target_id: text("targetId").unwrap_or_default(),
            rel_type: text("type").unwrap_or_default(),
            direction: text("direction"),
            description: text("description"),
            chapter_id: text("chapterId")
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty()),
            chapter: obj.get("chapter").cloned().filter(|value| !value.is_null()),
            mirror: obj.get("mirror").and_then(Value::as_bool).unwrap_or(false),
            source_id: text("sourceId"),
        })
    }

    pub fn normalized_direction(&self) -> &'static str {
        normalize_direction(self.direction.as_deref())
    }

    pub fn chapter_number(&self) -> Option<i64> {
        chapter_number(self.chapter.as_ref())
    }

    pub fn description_text(&self) -> Option<&str> {
        self.description
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    pub fn type_label(&self) -> &str {
        let trimmed = self.rel_type.trim();
        if trimmed.is_empty() {
            "未命名关系"
        } else {
            trimmed
        }
    }
}

/// 角色状态变化记录（只读时间线）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterState {
    /// 新契约：状态变化发生的章节 id（优先用它解析章节标题）。
    pub chapter_id: Option<String>,
    /// 旧字段：章节序号（仅作兼容展示；`chapterId` 存在时忽略）。
    pub chapter: Option<Value>,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub description: Option<String>,
}

impl CharacterState {
    pub fn from_value(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let text = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            chapter_id: text("chapterId")
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty()),
            chapter: obj.get("chapter").cloned().filter(|value| !value.is_null()),
            field: text("field")
                .or_else(|| text("attribute"))
                .unwrap_or_default(),
            old_value: text("oldValue"),
            new_value: text("newValue"),
            description: text("description"),
        })
    }

    pub fn chapter_number(&self) -> Option<i64> {
        chapter_number(self.chapter.as_ref())
    }
}

/// 出场章节（`GET /api/characters/{id}/appearances`）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    #[serde(default)]
    pub chapter_id: String,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub word_count: i64,
}

impl Character {
    /// 自有关系（owner 视角）。
    pub fn relation_list(&self) -> Vec<CharacterRelation> {
        self.relations
            .iter()
            .filter_map(CharacterRelation::from_value)
            .collect()
    }

    /// 他人记录（只读入边；方向已由后端按当前角色视角翻转）。
    pub fn back_relation_list(&self) -> Vec<CharacterRelation> {
        self.back_relations
            .iter()
            .filter_map(CharacterRelation::from_value)
            .map(|mut relation| {
                relation.mirror = true;
                relation
            })
            .collect()
    }

    /// 状态记录（未排序；展示时按 chapter 升序）。
    pub fn state_list(&self) -> Vec<CharacterState> {
        self.states
            .iter()
            .filter_map(CharacterState::from_value)
            .collect()
    }

    /// 出场章节 id（仅字符串条目，去重保序；数字旧数据由后端迁移处理）。
    pub fn chapter_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for value in &self.chapters {
            let Some(id) = value.as_str() else { continue };
            let id = id.trim();
            if id.is_empty() {
                continue;
            }
            if !ids.iter().any(|existing| existing == id) {
                ids.push(id.to_string());
            }
        }
        ids
    }

    fn base_body(&self) -> Map<String, Value> {
        let mut map = body();
        put_text(&mut map, "name", &self.name);
        put_list(&mut map, "aliases", &self.aliases);
        put_opt_text(&mut map, "thumbnail", &self.thumbnail);
        put_opt_text(&mut map, "color", &self.color);
        put_opt_string(&mut map, "role", self.role.as_deref());
        put_opt_text(&mut map, "desire", &self.desire);
        put_opt_text(&mut map, "fear", &self.fear);
        put_opt_text(&mut map, "belief", &self.belief);
        put_opt_text(&mut map, "weakness", &self.weakness);
        put_opt_text(&mut map, "appearance", &self.appearance);
        put_opt_text(&mut map, "personality", &self.personality);
        put_opt_text(&mut map, "backstory", &self.backstory);
        put_opt_text(&mut map, "speechStyle", &self.speech_style);
        put_value_list(&mut map, "states", &self.states);
        put_value_list(&mut map, "relations", &self.relations);
        put_value_list(&mut map, "chapters", &self.chapters);
        put_list(&mut map, "tags", &self.tags);
        map
    }
}

pub async fn list(project_id: &str) -> Result<Vec<Character>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&EntityKind::Characters.list_path(project_id)).await
}

pub async fn create(project_id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post(EntityKind::Characters.create_path(), body).await
}

pub async fn update(project_id: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_put(&EntityKind::Characters.item_path(id), body).await
}

pub async fn delete(project_id: &str, id: &str) -> Result<Value, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_delete(&EntityKind::Characters.item_path(id)).await
}

fn encode_path_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// 关系请求体：只保留契约白名单字段（`targetId / type / direction / description / chapterId`）。
///
/// 契约：新写入一律存 `chapterId`，不再发送数字 `chapter`；为空时不带章节锚点。
pub fn relation_body(
    target_id: &str,
    rel_type: &str,
    direction: &str,
    description: &str,
    chapter_id: Option<&str>,
) -> Value {
    let mut map = Map::new();
    map.insert("targetId".to_string(), json!(target_id.trim()));
    map.insert("type".to_string(), json!(rel_type.trim()));
    map.insert(
        "direction".to_string(),
        json!(normalize_direction(Some(direction))),
    );
    let description = description.trim();
    if !description.is_empty() {
        map.insert("description".to_string(), json!(description));
    }
    if let Some(chapter_id) = chapter_id.map(str::trim).filter(|id| !id.is_empty()) {
        map.insert("chapterId".to_string(), json!(chapter_id));
    }
    Value::Object(map)
}

/// `POST /api/characters/{id}/relations`：同 `(targetId, type)` 幂等 upsert。
pub async fn add_relation(
    project_id: &str,
    id: &str,
    body: &Value,
) -> Result<Character, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!(
        "/characters/{}/relations",
        encode_path_segment(id.trim())
    );
    api_post(&path, body).await
}

/// `DELETE /api/characters/{id}/relations/{target_id}?type=xxx`：按 type 精准删除。
///
/// 新代码必须带 `type`；空 type 直接拒绝，避免退化成「删该目标全部关系」。
pub async fn remove_relation(
    project_id: &str,
    id: &str,
    target_id: &str,
    rel_type: &str,
) -> Result<Character, ApiError> {
    let rel_type = rel_type.trim();
    if rel_type.is_empty() {
        return Err(ApiError {
            status: 400,
            code: "INVALID_RELATION_TYPE".into(),
            message: "关系类型不能为空".into(),
        });
    }
    set_current_project_id(Some(project_id.to_string()));
    let path = format!(
        "/characters/{}/relations/{}?type={}",
        encode_path_segment(id.trim()),
        encode_path_segment(target_id.trim()),
        encode_path_segment(rel_type)
    );
    api_delete(&path).await
}

/// `GET /api/characters/{id}/appearances`：活跃章节按 `order` 升序。
pub async fn appearances(project_id: &str, id: &str) -> Result<Vec<Appearance>, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!(
        "/characters/{}/appearances",
        encode_path_segment(id.trim())
    );
    api_get(&path).await
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSimilarResult {
    #[serde(default)]
    pub merge_count: usize,
    #[serde(default)]
    pub merge_log: Vec<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeIntoResult {
    #[serde(default)]
    pub primary_id: String,
    #[serde(default)]
    pub deleted_id: Option<String>,
    #[serde(default)]
    pub character: Option<Character>,
}

/// `POST /api/characters/merge-similar`：自动合并名字相似的角色。
pub async fn merge_similar(project_id: &str) -> Result<MergeSimilarResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_post("/characters/merge-similar", &json!({})).await
}

/// `POST /api/characters/{id}/merge/{target_id}`：手动把当前角色并入目标角色。
pub async fn merge_into(
    project_id: &str,
    id: &str,
    target_id: &str,
    delete_merged: bool,
) -> Result<MergeIntoResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let path = format!(
        "/characters/{}/merge/{}",
        encode_path_segment(id.trim()),
        encode_path_segment(target_id.trim())
    );
    api_post(&path, &json!({ "deleteMerged": delete_merged })).await
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeAliasesResult {
    /// 本次真正新增的别名（已存在的不会重复返回）。
    #[serde(default)]
    pub added: Vec<String>,
    /// 合并后的角色（`{ data: { character, added } }`）。
    #[serde(default)]
    pub character: Option<Character>,
}

/// `POST /api/characters/merge-aliases` 请求体：`id` 优先、否则精确 `name`；`aliases` 只做并集。
pub fn merge_aliases_body(id: Option<&str>, name: Option<&str>, aliases: &[String]) -> Value {
    let mut map = Map::new();
    if let Some(id) = id.map(str::trim).filter(|value| !value.is_empty()) {
        map.insert("id".to_string(), json!(id));
    }
    if let Some(name) = name.map(str::trim).filter(|value| !value.is_empty()) {
        map.insert("name".to_string(), json!(name));
    }
    map.insert("aliases".to_string(), json!(aliases));
    Value::Object(map)
}

/// `POST /api/characters/merge-aliases`：把别名并入已有角色（后端只做并集、去重、剔除与 name 相同项）。
///
/// 按 `id` 优先、否则精确 `name` 查找；找不到返回 404「角色不存在」。
pub async fn merge_aliases(
    project_id: &str,
    id: Option<&str>,
    name: Option<&str>,
    aliases: &[String],
) -> Result<MergeAliasesResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let body = merge_aliases_body(id, name, aliases);
    api_post("/characters/merge-aliases", &body).await
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedCharacter {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackChapterResult {
    /// 本次新增当前章出场引用的角色。
    #[serde(default)]
    pub added: Vec<TrackedCharacter>,
    /// 本次移除当前章出场引用的角色。
    #[serde(default)]
    pub removed: Vec<TrackedCharacter>,
}

/// `POST /api/characters/track-chapter` 请求体：项目由 `X-Project-Id` 决定。
pub fn track_chapter_body(chapter_id: &str, chapter_content: &str) -> Value {
    json!({
        "chapterId": chapter_id.trim(),
        "chapterContent": chapter_content,
    })
}

/// `POST /api/characters/track-chapter`：按 name + aliases 在正文中的出现，维护角色 `chapters`
/// 中的当前章 id（命中则加、原来有但本次不再命中则移除；只影响当前章）。
pub async fn track_chapter(
    project_id: &str,
    chapter_id: &str,
    chapter_content: &str,
) -> Result<TrackChapterResult, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    let body = track_chapter_body(chapter_id, chapter_content);
    api_post("/characters/track-chapter", &body).await
}

/// 相似合并预览分组（与后端 `merge_similar` 同一套相似规则与主角色挑选规则）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimilarMergeGroup {
    pub primary_id: String,
    pub member_ids: Vec<String>,
}

fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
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
    let max_len = a.chars().count().max(b.chars().count());
    1.0 - levenshtein_distance(a, b) as f64 / max_len as f64
}

fn common_char_ratio(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let set_a: std::collections::HashSet<char> = a.chars().collect();
    let set_b: std::collections::HashSet<char> = b.chars().collect();
    let common = set_a.iter().filter(|ch| set_b.contains(ch)).count();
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
    let len_a = lower_a.chars().count();
    let len_b = lower_b.chars().count();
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

fn should_merge_characters(a: &Character, b: &Character) -> bool {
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
    if a.aliases
        .iter()
        .any(|alias| is_name_similar(alias, &b.name))
    {
        return true;
    }
    if b.aliases
        .iter()
        .any(|alias| is_name_similar(alias, &a.name))
    {
        return true;
    }
    false
}

/// 手动合并主角色判定（与后端 `pick_primary_character` 一致）：名字更长者为主；
/// 同长取创建更早者；再同取前者。返回 `true` 表示 `a` 为主角色。
pub fn merge_primary_is_first(a: &Character, b: &Character) -> bool {
    let len_a = a.name.encode_utf16().count();
    let len_b = b.name.encode_utf16().count();
    if len_a != len_b {
        return len_a > len_b;
    }
    if a.created_at != 0 && b.created_at != 0 {
        return a.created_at < b.created_at;
    }
    true
}

/// 与后端 `pick_primary_character` 一致：名字更长者为主；同长取创建更早者。
fn pick_primary_index<'a>(characters: &'a [Character], a: usize, b: usize) -> usize {
    let char_a = &characters[a];
    let char_b = &characters[b];
    let len_a = char_a.name.encode_utf16().count();
    let len_b = char_b.name.encode_utf16().count();
    if len_a > len_b {
        return a;
    }
    if len_b > len_a {
        return b;
    }
    if char_a.created_at != 0 && char_b.created_at != 0 {
        return if char_a.created_at < char_b.created_at {
            a
        } else {
            b
        };
    }
    a
}

fn find_root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

/// 本地计算相似合并分组（供「合并前影响预览」展示；最终以服务端结果为准）。
pub fn similar_merge_groups(characters: &[Character]) -> Vec<SimilarMergeGroup> {
    let count = characters.len();
    if count < 2 {
        return Vec::new();
    }
    let mut parent: Vec<usize> = (0..count).collect();
    for i in 0..count {
        for j in (i + 1)..count {
            if should_merge_characters(&characters[i], &characters[j]) {
                let root_i = find_root(&mut parent, i);
                let root_j = find_root(&mut parent, j);
                if root_i != root_j {
                    parent[root_j] = root_i;
                }
            }
        }
    }
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in 0..count {
        let root = find_root(&mut parent, i);
        match groups.iter_mut().find(|(group_root, _)| *group_root == root) {
            Some((_, members)) => members.push(i),
            None => groups.push((root, vec![i])),
        }
    }
    groups
        .into_iter()
        .filter_map(|(_, members)| {
            if members.len() < 2 {
                return None;
            }
            let mut primary = members[0];
            for &candidate in &members[1..] {
                if pick_primary_index(characters, primary, candidate) == candidate {
                    primary = candidate;
                }
            }
            let member_ids = members
                .iter()
                .filter(|&&index| index != primary)
                .map(|&index| characters[index].id.clone())
                .collect();
            Some(SimilarMergeGroup {
                primary_id: characters[primary].id.clone(),
                member_ids,
            })
        })
        .collect()
}

impl EntityModel for Character {
    fn kind(&self) -> EntityKind {
        EntityKind::Characters
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn project_id(&self) -> &str {
        &self.project_id
    }

    fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "未命名角色".to_string()
        } else {
            self.name.clone()
        }
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let role_label = role_label(self.role.as_deref());
        let haystack = [
            self.name.as_str(),
            self.aliases.join(" ").as_str(),
            self.tags.join(" ").as_str(),
            role_label,
            self.backstory.as_deref().unwrap_or_default(),
            self.personality.as_deref().unwrap_or_default(),
        ]
        .join(" ")
        .to_lowercase();
        haystack.contains(&query)
    }

    fn detail_rows(&self) -> Vec<(String, String)> {
        detail_from_fields(&self.fields())
    }

    fn fields(&self) -> Vec<FieldDef> {
        let role_norm = role_value(self.role.as_deref());
        let role = if role_norm.is_empty() {
            None
        } else {
            Some(role_norm)
        };
        vec![
            text("name", "姓名", &self.name),
            select("role", "角色定位", role, ROLE_OPTIONS),
            list_field("aliases", "别名", &self.aliases),
            opt_text("appearance", "外貌", &self.appearance),
            opt_text("personality", "性格", &self.personality),
            opt_text("desire", "欲望", &self.desire),
            opt_text("fear", "恐惧", &self.fear),
            opt_text("belief", "信念", &self.belief),
            opt_text("weakness", "致命弱点", &self.weakness),
            opt_text("speechStyle", "说话风格", &self.speech_style),
            textarea(
                "backstory",
                "背景故事",
                self.backstory.clone().unwrap_or_default(),
            ),
            list_field("tags", "标签", &self.tags),
        ]
    }

    fn with_fields(&self, fields: &[FieldDef]) -> EntityHandle {
        let mut next = self.clone();
        for field in fields {
            match field.key {
                "name" => next.name = field.value.clone(),
                "role" => next.role = non_empty(&field.value),
                "aliases" => next.aliases = split_list(&field.value),
                "appearance" => next.appearance = Some(field.value.clone()),
                "personality" => next.personality = Some(field.value.clone()),
                "desire" => next.desire = Some(field.value.clone()),
                "fear" => next.fear = Some(field.value.clone()),
                "belief" => next.belief = Some(field.value.clone()),
                "weakness" => next.weakness = Some(field.value.clone()),
                "speechStyle" => next.speech_style = Some(field.value.clone()),
                "backstory" => next.backstory = Some(field.value.clone()),
                "tags" => next.tags = split_list(&field.value),
                _ => {}
            }
        }
        Rc::new(next)
    }

    fn create_body(&self, project_id: &str) -> Value {
        let mut map = self.base_body();
        map.insert("projectId".to_string(), json!(project_id));
        finish(map)
    }

    fn update_body(&self) -> Value {
        finish(self.base_body())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_enum_is_normalized() {
        assert_eq!(role_value(Some("femaleLead")), "femaleLead");
        assert_eq!(role_label(Some("femaleLead")), "女主");
        assert_eq!(role_label(Some("legacy")), "未设定");
        assert_eq!(role_class(Some("minor")), "minor");
        assert_eq!(role_class(None), "none");
    }

    #[test]
    fn direction_defaults_to_mutual() {
        assert_eq!(normalize_direction(None), "mutual");
        assert_eq!(normalize_direction(Some("bogus")), "mutual");
        assert_eq!(direction_arrow("from", "甲", "乙"), "甲 → 乙");
        assert_eq!(direction_arrow("to", "甲", "乙"), "乙 → 甲");
        assert_eq!(direction_arrow("mutual", "甲", "乙"), "甲 ↔ 乙");
    }

    #[test]
    fn relation_path_segments_are_encoded() {
        assert_eq!(encode_path_segment("char-1"), "char-1");
        assert_eq!(encode_path_segment("师徒"), "%E5%B8%88%E5%BE%92");
        assert_eq!(encode_path_segment("a b"), "a%20b");
    }

    #[test]
    fn relation_body_keeps_whitelist_only() {
        let body = relation_body(
            "char-b",
            " 师徒 ",
            "from",
            " 雨夜收徒 ",
            Some(" chapter-3 "),
        );
        assert_eq!(body["targetId"], "char-b");
        assert_eq!(body["type"], "师徒");
        assert_eq!(body["direction"], "from");
        assert_eq!(body["description"], "雨夜收徒");
        assert_eq!(body["chapterId"], "chapter-3");
        // 契约：不再发送数字 chapter。
        assert!(body.get("chapter").is_none());
        assert!(body.get("mirror").is_none());
        let body = relation_body("char-b", "宿敌", "bogus", "", Some("  "));
        assert_eq!(body["direction"], "mutual");
        assert!(body.get("description").is_none());
        assert!(body.get("chapterId").is_none());
        assert!(body.get("chapter").is_none());
    }

    #[test]
    fn relation_and_state_parse_chapter_id_before_legacy_number() {
        let relation = CharacterRelation::from_value(&json!({
            "targetId": "b",
            "type": "师徒",
            "chapterId": " c3 ",
            "chapter": 3
        }))
        .expect("relation");
        assert_eq!(relation.chapter_id.as_deref(), Some("c3"));
        assert_eq!(relation.chapter_number(), Some(3));

        // chapterId 缺失或为空白时保留旧数字，供展示层退回「第 N 章」。
        let legacy = CharacterRelation::from_value(&json!({ "targetId": "b", "type": "师徒", "chapter": 4 }))
            .expect("legacy relation");
        assert_eq!(legacy.chapter_id, None);
        assert_eq!(legacy.chapter_number(), Some(4));

        let state = CharacterState::from_value(&json!({
            "chapterId": "c3",
            "chapter": 3,
            "field": "境界",
            "oldValue": "炼气",
            "newValue": "筑基"
        }))
        .expect("state");
        assert_eq!(state.chapter_id.as_deref(), Some("c3"));
        assert_eq!(state.field, "境界");
        assert_eq!(state.new_value.as_deref(), Some("筑基"));
    }

    #[test]
    fn similar_merge_groups_match_backend_rules() {
        let characters = vec![
            Character { id: "a".into(), name: "林砚".into(), created_at: 1, ..Default::default() },
            Character { id: "b".into(), name: "林砚秋".into(), created_at: 2, ..Default::default() },
            Character { id: "c".into(), name: "沈疏".into(), created_at: 3, ..Default::default() },
            Character { id: "d".into(), name: "阿九".into(), aliases: vec!["林砚秋".into()], created_at: 4, ..Default::default() },
        ];
        let groups = similar_merge_groups(&characters);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].primary_id, "b");
        assert_eq!(groups[0].member_ids, vec!["a".to_string(), "d".to_string()]);
    }

    #[test]
    fn manual_merge_primary_prefers_longer_name_then_earlier_created() {
        let short = Character { id: "a".into(), name: "林砚".into(), created_at: 1, ..Default::default() };
        let long = Character { id: "b".into(), name: "林砚秋".into(), created_at: 2, ..Default::default() };
        // 名字更长者为主角色，即便对方创建更早。
        assert!(merge_primary_is_first(&long, &short));
        assert!(!merge_primary_is_first(&short, &long));
        // 名字同长时创建更早者为主角色。
        let earlier = Character { id: "c".into(), name: "沈疏".into(), created_at: 3, ..Default::default() };
        let later = Character { id: "d".into(), name: "顾寒".into(), created_at: 4, ..Default::default() };
        assert!(merge_primary_is_first(&earlier, &later));
        assert!(!merge_primary_is_first(&later, &earlier));
        // 同长同时间时与后端 `pick_primary_character` 一致：取第二个参数（目标角色）。
        let same = Character { id: "e".into(), name: "阿九".into(), created_at: 5, ..Default::default() };
        let same_later = Character { id: "f".into(), name: "小七".into(), created_at: 5, ..Default::default() };
        assert!(!merge_primary_is_first(&same, &same_later));
        assert!(!merge_primary_is_first(&same_later, &same));
    }

    #[test]
    fn merge_aliases_body_prefers_id_and_keeps_aliases() {
        let body = merge_aliases_body(Some(" c-1 "), Some(" 陈默 "), &["默哥".to_string()]);
        assert_eq!(body["id"], json!("c-1"));
        assert_eq!(body["name"], json!("陈默"));
        assert_eq!(body["aliases"], json!(["默哥"]));

        let by_name = merge_aliases_body(Some("  "), Some("陈默"), &[]);
        assert!(by_name.get("id").is_none());
        assert_eq!(by_name["name"], json!("陈默"));
        assert_eq!(by_name["aliases"], json!([]));
    }

    #[test]
    fn track_chapter_body_uses_chapter_id_and_content() {
        let body = track_chapter_body(" ch-1 ", "陈默推开门。");
        assert_eq!(body["chapterId"], json!("ch-1"));
        assert_eq!(body["chapterContent"], json!("陈默推开门。"));
    }
}

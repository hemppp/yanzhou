//! `/ai/scan` 与实体查重所需的 API 封装。
//!
//! 与 React 版的差异：
//! - React 走 `/ai/scan-timeline-stream`（SSE，边扫边写 store）；
//! - 这里走非流式 `POST /ai/scan`，一次性拿到候选，交给用户勾选后再写入。
//!
//! `POST /ai/scan` 的**真实响应形状**（见 `apps/server-rs/crates/ai-api/src/scan.rs`）：
//!
//! ```json
//! {
//!   "success": true,
//!   "data": {
//!     "entities": [
//!       { "type": "character|item|location", "name": "…", "description": "…",
//!         "mentioned": true, "active": true }
//!     ],
//!     "events": [
//!       { "title": "…", "description": "…", "type": "event|foreshadow|state_change",
//!         "characterNames": ["…"], "chapterOrder": 1, "timestamp": "…" }
//!     ],
//!     "stateChanges": [], "foreshadows": [], "consistencyIssues": [],
//!     "themes": [], "tone": "", "keyLines": []
//!   }
//! }
//! ```
//!
//! 注意：
//! - 后端把 `data` 直接放在顶层（不是 `{ "data": { "data": … } }`），且成功时没有
//!   额外的 `data` 信封；因此这里直接解析原始 JSON。
//! - 功能被「红石开关」冻结时返回 `{ "skipped": true, "reason": "功能已关闭" }`，
//!   没有 `data` 字段；必须单独识别，否则会被误判成协议错误。
//! - `entities` / `events` **没有 confidence 字段**（只有 `foreshadows` 有）。
//!   UI 会显示 `—`，不伪造置信度。

use std::collections::{HashMap, HashSet};

use gloo_net::http::Request;
use serde::Deserialize;
use serde::Serialize;
use serde_json::{json, Value};

use crate::features::entities::{characters, events, items, locations};
use crate::features::settings::ai::{fetch_config, AiConfigDto};
use crate::features::writing::models::Chapter;
use crate::models::Project;
use crate::services::{api_get, set_current_project_id, ApiError};

const SCAN_PATH: &str = "/api/ai/scan";
const SCAN_LOCATIONS_PATH: &str = "/api/ai/scan-locations";
const SCAN_CHARACTERS_PATH: &str = "/api/ai/scan-characters";

/// 一次扫描所需的章节输入。
///
/// 正文可以来自调用方（编辑器未保存内容），也可以在缺省时由
/// [`fetch_chapter`] 从 `GET /chapters/:id` 读取。
#[derive(Debug, Clone)]
pub struct PreparedInput {
    pub chapter_id: String,
    pub content: String,
    pub title: String,
    pub order: i64,
}

// ---------------------------------------------------------------------------
// 请求体（对应 scan.rs 的 ScanRequest）
// ---------------------------------------------------------------------------

/// 与后端 `ScanRequest` 一致；`projectId` 故意不放进 body，只通过
/// `X-Project-Id` 头传递，避免后端对 body UUID 的额外格式校验。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRequest<'a> {
    pub chapter_content: &'a str,
    pub chapter_title: &'a str,
    pub chapter_order: i64,
    pub project_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing_entities: Option<String>,
}

// ---------------------------------------------------------------------------
// 响应体（对应 scan.rs 的 scan_result_from_parsed）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    #[serde(default)]
    pub entities: Vec<ScanEntity>,
    #[serde(default)]
    pub events: Vec<ScanEvent>,
    /// 角色别名匹配（`/api/ai/scan-characters` 与扩展后的 `/api/ai/scan` 都可能返回）。
    #[serde(default)]
    pub alias_matches: Vec<AliasMatch>,
    /// 以下字段当前面板不消费；用 `Value` 兜底，避免任何形状差异破坏整包解析。
    #[serde(default)]
    pub state_changes: Value,
    #[serde(default)]
    pub foreshadows: Value,
    #[serde(default)]
    pub consistency_issues: Value,
    #[serde(default)]
    pub themes: Value,
    #[serde(default)]
    pub tone: Value,
    #[serde(default)]
    pub key_lines: Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanEntity {
    /// JSON 键是 `type`，取值 `character|item|location`（事件已被后端拆到 `events`）。
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// 模型偶尔会附带 `context` / `appearance` / `personality` / `role` /
    /// `speechStyle` / `confidence` 等扩展字段；统一收进 extra。
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl ScanEntity {
    pub fn text(&self, key: &str) -> Option<String> {
        self.extra
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    }

    pub fn confidence(&self) -> Option<f64> {
        self.extra.get("confidence").and_then(Value::as_f64)
    }

    /// 读取扩展字段里的字符串数组（如角色 `aliases: ["默哥"]`）；缺失 / 非数组 / 非字符串项忽略。
    pub fn string_list(&self, key: &str) -> Vec<String> {
        self.extra
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// 别名匹配：已有角色（或新候选）在正文中出现的显式别名。
///
/// 例：`{ "aliasType": "alias_match", "primaryName": "陈默", "aliases": ["默哥"],
/// "context": "陈默，人称默哥" }`。前端会把每条匹配转成 Character 候选（见
/// `detector::alias_candidates`），不再单独展示。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AliasMatch {
    #[serde(default)]
    pub primary_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub context: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanEvent {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type", default)]
    pub event_type: String,
    #[serde(default)]
    pub character_names: Vec<String>,
    #[serde(default)]
    pub chapter_order: Option<i64>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

// ---------------------------------------------------------------------------
// 错误体
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    code: String,
    message: String,
}

fn network_error(message: impl Into<String>) -> ApiError {
    ApiError { status: 0, code: "NETWORK_ERROR".into(), message: message.into() }
}

// ---------------------------------------------------------------------------
// 扫描
// ---------------------------------------------------------------------------

/// 调用 `POST /api/ai/scan`，返回候选实体与事件。
pub async fn scan(request: &ScanRequest<'_>, project_id: &str) -> Result<ScanResult, ApiError> {
    post_scan(SCAN_PATH, request, project_id).await
}

/// 调用 `POST /api/ai/scan-locations`：不依赖 AI 配置，由算法识别地点候选。
pub async fn scan_locations(
    request: &ScanRequest<'_>,
    project_id: &str,
) -> Result<ScanResult, ApiError> {
    post_scan(SCAN_LOCATIONS_PATH, request, project_id).await
}

/// `POST /api/ai/scan-characters` 里用于别名归并 / 去重的已有角色（`existingCharacters` 项）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CharacterRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// `POST /api/ai/scan-characters` 请求体（确定性角色 / 别名算法，不依赖 AI 配置）。
///
/// 项目只通过 `X-Project-Id` 头传递，body 不带 `projectId`（与 `ScanRequest` 同款）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterScanRequest<'a> {
    pub chapter_content: &'a str,
    pub chapter_order: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing_characters: Option<&'a [CharacterRef]>,
}

/// 调用 `POST /api/ai/scan-characters`：不依赖 AI 配置，由算法识别角色与显式别名。
pub async fn scan_characters(
    request: &CharacterScanRequest<'_>,
    project_id: &str,
) -> Result<ScanResult, ApiError> {
    let body = serde_json::to_value(request)
        .map_err(|error| network_error(format!("序列化角色扫描请求失败: {error}")))?;
    post_scan_value(SCAN_CHARACTERS_PATH, &body, project_id).await
}

/// AI 配置是否足以发起 `/api/ai/scan`（与聊天面板预检同一规则）：
/// Ollama / Magpie 视为本地可用；其它提供商需要已配置 API Key；Magpie 还需要选定模型。
pub fn ai_available(config: &AiConfigDto) -> bool {
    let local_provider = matches!(config.provider.as_str(), "ollama" | "magpie");
    if !local_provider && !config.api_key_configured {
        return false;
    }
    !(config.provider == "magpie" && config.model.trim().is_empty())
}

/// AI 可用性三态。
///
/// 配置接口读取失败时不能断定「未配置」，与聊天面板预检一致：继续尝试 `/ai/scan`，
/// 失败时再由扫描流程保留算法地点并给出「AI 核对失败」。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiAvailability {
    Available,
    NotConfigured,
    /// 配置接口读取失败：按可用处理，继续尝试 `/ai/scan`。
    Unknown,
}

fn classify_ai_config(result: Result<AiConfigDto, ApiError>) -> AiAvailability {
    match result {
        Ok(config) if ai_available(&config) => AiAvailability::Available,
        Ok(_) => AiAvailability::NotConfigured,
        Err(_) => AiAvailability::Unknown,
    }
}

/// 读取当前 AI 配置并返回可用性三态。
pub async fn check_ai_availability() -> AiAvailability {
    classify_ai_config(fetch_config().await)
}

async fn post_scan(
    path: &str,
    request: &ScanRequest<'_>,
    project_id: &str,
) -> Result<ScanResult, ApiError> {
    let body = serde_json::to_value(request)
        .map_err(|error| network_error(format!("序列化扫描请求失败: {error}")))?;
    post_scan_value(path, &body, project_id).await
}

async fn post_scan_value(
    path: &str,
    body: &Value,
    project_id: &str,
) -> Result<ScanResult, ApiError> {
    let builder = Request::post(path)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("X-Project-Id", project_id);
    let request = builder
        .json(&body)
        .map_err(|error| network_error(format!("构造扫描请求失败: {error}")))?;
    let response = request
        .send()
        .await
        .map_err(|error| network_error(format!("扫描请求失败: {error}")))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| network_error(format!("读取扫描响应失败: {error}")))?;

    if !(200..300).contains(&status) {
        if let Ok(envelope) = serde_json::from_str::<ErrorEnvelope>(&text) {
            return Err(ApiError {
                status,
                code: envelope.error.code,
                message: envelope.error.message,
            });
        }
        return Err(ApiError {
            status,
            code: "HTTP_ERROR".into(),
            message: if text.is_empty() { format!("HTTP {status}") } else { text },
        });
    }

    let value: Value = serde_json::from_str(&text).map_err(|error| ApiError {
        status,
        code: "INVALID_RESPONSE".into(),
        message: format!("扫描响应不是合法 JSON: {error}; body={text}"),
    })?;

    // 红石开关关闭：`{skipped:true, reason}`，没有 `data`。
    if value.get("skipped").and_then(Value::as_bool) == Some(true) {
        let reason = value
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("功能已关闭");
        return Err(ApiError {
            status,
            code: "AI_SCAN_SKIPPED".into(),
            message: format!("章节扫描已关闭：{reason}"),
        });
    }

    let data = value.get("data").cloned().unwrap_or(value);
    serde_json::from_value::<ScanResult>(data).map_err(|error| ApiError {
        status,
        code: "INVALID_RESPONSE".into(),
        message: format!("扫描结果不符合约定结构: {error}"),
    })
}

// ---------------------------------------------------------------------------
// 章节 / 项目 / 已有实体
// ---------------------------------------------------------------------------

pub async fn fetch_chapter(project_id: &str, chapter_id: &str) -> Result<Chapter, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/chapters/{chapter_id}")).await
}

pub async fn fetch_project(project_id: &str) -> Result<Project, ApiError> {
    set_current_project_id(Some(project_id.to_string()));
    api_get(&format!("/projects/{project_id}")).await
}

/// 扫描去重所需的既有实体索引。
#[derive(Debug, Clone, Default)]
pub struct ExistingEntities {
    /// 小写、去首尾空白后的名字（角色含别名）。
    pub characters: HashSet<String>,
    /// 已有角色（id/name/aliases），传给 `/api/ai/scan-characters` 做别名归并与去重。
    pub character_refs: Vec<CharacterRef>,
    /// 角色 id → 小写别名列表（不含主名），用于过滤「已有别名」。
    pub character_aliases: HashMap<String, Vec<String>>,
    pub locations: HashSet<String>,
    pub items: HashSet<String>,
    pub events: HashSet<String>,
    /// 名字 / 别名 → 角色 id，用于把扫描事件里的 `characterNames` 落成参与者 id。
    pub character_ids: HashMap<String, String>,
    /// 直接拼进 prompt 的「已有实体列表」文本。
    pub prompt: String,
}

fn normalize_name(name: &str) -> String {
    name.trim().to_lowercase()
}

/// 与后端 `person_key` / `location_filter::location_key_from_normalized` 一致的紧凑键：
/// 全角转半角、小写、去掉空白与包裹标点，只保留字母数字。
///
/// 角色的 `characters` / `character_ids` / `character_aliases` 索引统一使用该键，
/// 保证「陈·默」「Ｃｈｅｎ」与「陈默」「chen」判为同一角色。
pub fn compact_key(name: &str) -> String {
    name.chars()
        .map(|character| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&character) {
                char::from_u32(character as u32 - 0xfee0).unwrap_or(character)
            } else if character == '\u{3000}' {
                ' '
            } else {
                character
            }
        })
        .flat_map(char::to_lowercase)
        .filter(|character| {
            !character.is_whitespace()
                && !matches!(
                    character,
                    '「' | '」'
                        | '『'
                        | '』'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '"'
                        | '\''
                        | '《'
                        | '》'
                        | '〈'
                        | '〉'
                        | '【'
                        | '】'
                        | '['
                        | ']'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                        | '·'
                        | '・'
                )
        })
        .filter(|character| character.is_alphanumeric())
        .collect()
}

/// 别名规范化：去首尾空白、丢弃空串、只保留 2–20 字、丢弃与主名相同（忽略大小写）、
/// 去重（忽略大小写）、最多 50 个。前后端一致：只做并集，不改写已有别名。
pub fn normalize_aliases(name: &str, aliases: &[String]) -> Vec<String> {
    let primary = normalize_name(name);
    let mut out: Vec<String> = Vec::new();
    for alias in aliases {
        let trimmed = alias.trim();
        let len = trimmed.chars().count();
        if !(2..=20).contains(&len) {
            continue;
        }
        let key = trimmed.to_lowercase();
        if key == primary || out.iter().any(|existing| existing.to_lowercase() == key) {
            continue;
        }
        out.push(trimmed.to_string());
        if out.len() >= 50 {
            break;
        }
    }
    out
}

/// 拉取项目下已有的角色 / 地点 / 物品 / 事件。
///
/// 单个列表失败不会阻塞扫描（例如某项接口临时不可用），只牺牲对应的去重能力。
pub async fn load_existing(project_id: &str) -> ExistingEntities {
    let mut index = ExistingEntities::default();

    if let Ok(list) = characters::list(project_id).await {
        let mut parts = Vec::new();
        for character in list {
            let name = compact_key(&character.name);
            if !name.is_empty() {
                index.characters.insert(name.clone());
                index.character_ids.entry(name.clone()).or_insert_with(|| character.id.clone());
            }
            let mut alias_keys: Vec<String> = Vec::new();
            let mut display_aliases: Vec<String> = Vec::new();
            for raw_alias in &character.aliases {
                let trimmed = raw_alias.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let alias = compact_key(trimmed);
                if alias.is_empty() {
                    continue;
                }
                index.characters.insert(alias.clone());
                index
                    .character_ids
                    .entry(alias.clone())
                    .or_insert_with(|| character.id.clone());
                if !alias_keys.contains(&alias) {
                    alias_keys.push(alias.clone());
                }
                if !display_aliases.iter().any(|item| compact_key(item) == alias) {
                    display_aliases.push(trimmed.to_string());
                }
            }
            if !character.name.trim().is_empty() {
                index.character_refs.push(CharacterRef {
                    id: character.id.clone(),
                    name: character.name.trim().to_string(),
                    aliases: character.aliases.clone(),
                });
                index
                    .character_aliases
                    .entry(character.id.clone())
                    .or_default()
                    .extend(alias_keys);
            }
            if !character.name.trim().is_empty() {
                if display_aliases.is_empty() {
                    parts.push(character.name.trim().to_string());
                } else {
                    parts.push(format!(
                        "{}(别名:{})",
                        character.name.trim(),
                        display_aliases.join("/")
                    ));
                }
            }
        }
        if !parts.is_empty() {
            index.prompt.push_str("角色: ");
            index.prompt.push_str(&parts.join("、"));
            index.prompt.push('\n');
        }
    }

    if let Ok(list) = locations::list(project_id).await {
        let names: Vec<String> = list
            .into_iter()
            .filter_map(|location| {
                let name = normalize_name(&location.name);
                if name.is_empty() {
                    None
                } else {
                    index.locations.insert(name.clone());
                    Some(location.name.trim().to_string())
                }
            })
            .collect();
        if !names.is_empty() {
            index.prompt.push_str("地点: ");
            index.prompt.push_str(&names.join("、"));
            index.prompt.push('\n');
        }
    }

    if let Ok(list) = items::list(project_id).await {
        let names: Vec<String> = list
            .into_iter()
            .filter_map(|item| {
                let name = normalize_name(&item.name);
                if name.is_empty() {
                    None
                } else {
                    index.items.insert(name.clone());
                    Some(item.name.trim().to_string())
                }
            })
            .collect();
        if !names.is_empty() {
            index.prompt.push_str("物品: ");
            index.prompt.push_str(&names.join("、"));
            index.prompt.push('\n');
        }
    }

    if let Ok(list) = events::list(project_id).await {
        let titles: Vec<String> = list
            .into_iter()
            .filter_map(|event| {
                let title = normalize_name(&event.title);
                if title.is_empty() {
                    None
                } else {
                    index.events.insert(title);
                    Some(event.title.trim().to_string())
                }
            })
            .collect();
        if !titles.is_empty() {
            index.prompt.push_str("事件: ");
            index.prompt.push_str(&titles.join("、"));
        }
    }

    index
}

/// 为扫描结果构造事件参与者：把名字精确解析成已有角色 id。
pub fn resolve_participants(
    names: &[String],
    character_ids: &HashMap<String, String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    names
        .iter()
        .filter_map(|name| character_ids.get(&compact_key(name)).cloned())
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

// ---------------------------------------------------------------------------
// 创建请求体（各 domain 的 POST 合同）
// ---------------------------------------------------------------------------

/// 角色：`POST /api/characters`（projectId + name 必填）。
///
/// `aliases` 经 [`normalize_aliases`] 清洗（去空白/去重/剔除与主名相同项/≤20 字/≤50 个）。
/// 不写 `tags`：识别写入的角色不带来源标签（后端缺省为空数组）。
pub fn character_body(
    project_id: &str,
    name: &str,
    description: &str,
    chapter_id: Option<&str>,
    role: Option<&str>,
    appearance: Option<&str>,
    personality: Option<&str>,
    speech_style: Option<&str>,
    aliases: &[String],
) -> Value {
    let chapters = chapter_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| json!([id]))
        .unwrap_or_else(|| json!([]));
    let mut body = json!({
        "projectId": project_id,
        "name": name,
        "backstory": description,
        "aliases": normalize_aliases(name, aliases),
        "states": [],
        "relations": [],
        "chapters": chapters,
    });
    if let Some(map) = body.as_object_mut() {
        if let Some(role) = role.filter(|value| !value.is_empty()) {
            map.insert("role".into(), json!(role));
        }
        if let Some(value) = appearance.filter(|value| !value.is_empty()) {
            map.insert("appearance".into(), json!(value));
        }
        if let Some(value) = personality.filter(|value| !value.is_empty()) {
            map.insert("personality".into(), json!(value));
        }
        if let Some(value) = speech_style.filter(|value| !value.is_empty()) {
            map.insert("speechStyle".into(), json!(value));
        }
    }
    body
}

/// 地点：`POST /api/locations`（projectId + name 必填）。
///
/// 契约：地点 `chapters[]` 存章节 id 字符串（不再是数字章序）；没有当前章节时为空数组。
/// 不写 `tags`：识别写入的地点不带来源标签（后端缺省为空数组）。
pub fn location_body(
    project_id: &str,
    name: &str,
    description: &str,
    chapter_id: Option<&str>,
) -> Value {
    let chapters = chapter_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| json!([id]))
        .unwrap_or_else(|| json!([]));
    json!({
        "projectId": project_id,
        "name": name,
        "description": description,
        "states": [],
        "relations": [],
        "chapters": chapters,
    })
}

/// 物品：`POST /api/items`（projectId + name 必填；type 缺省 `other`）。
///
/// 契约：物品 `chapters[]` 存章节 id 字符串（不再是数字章序）；没有当前章节时为空数组。
/// 不写 `tags`：识别写入的物品不带来源标签（后端缺省为空数组）。
pub fn item_body(
    project_id: &str,
    name: &str,
    description: &str,
    chapter_id: Option<&str>,
    item_type: Option<&str>,
) -> Value {
    let chapters = chapter_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| json!([id]))
        .unwrap_or_else(|| json!([]));
    json!({
        "projectId": project_id,
        "name": name,
        "type": item_type.filter(|value| !value.is_empty()).unwrap_or("other"),
        "description": description,
        "states": [],
        "holders": [],
        "currentHolders": [],
        "relations": [],
        "chapters": chapters,
    })
}

/// 事件：`POST /api/events`（projectId + title + chapter 必填）。
///
/// `participants` 必须是角色 **id**（domain `StoryEvent` 的合同）；扫描返回的是
/// 名字，调用方先用 [`resolve_participants`] 做精确解析，解析不到就留空。
/// 不写 `tags`：识别写入的事件不带来源标签（后端缺省为空数组）。
pub fn event_body(
    project_id: &str,
    title: &str,
    description: &str,
    chapter_order: i64,
    participants: &[String],
) -> Value {
    json!({
        "projectId": project_id,
        "title": title,
        "description": description,
        "chapter": chapter_order.max(0),
        "participants": participants,
        "relatedItems": [],
        "relatedLocations": [],
        "consequences": [],
    })
}

/// 把 HTML 正文转成扫描用的纯文本（React 版 `htmlToText` 的简化实现）。
///
/// 只做标签剥离 + 少量实体反转义，不引入 regex 依赖；对扫描 prompt 足够。
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let lower = tag.to_ascii_lowercase();
                if lower.starts_with("br") || lower.starts_with("/p") || lower.starts_with("/div")
                    || lower.starts_with("/li") || lower.starts_with("/h")
                {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => out.push(ch),
        }
    }
    let text = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    // 折叠空行/多余空格，保持段落边界。
    let mut cleaned = String::with_capacity(text.len());
    let mut previous_blank = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            if !previous_blank && !cleaned.is_empty() {
                cleaned.push('\n');
            }
            previous_blank = true;
        } else {
            cleaned.push_str(line);
            cleaned.push('\n');
            previous_blank = false;
        }
    }
    cleaned.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_body_stores_chapter_id_not_order() {
        let body = character_body(
            "project",
            "Alice",
            "desc",
            Some(" chapter-1 "),
            Some("protagonist"),
            None,
            None,
            None,
            &[],
        );
        assert_eq!(body["chapters"], json!(["chapter-1"]));
        assert_eq!(body["aliases"], json!([]));
        // 识别写入不带任何来源标签，后端缺省落库为空数组。
        assert!(body.get("tags").is_none());

        let body = character_body(
            "project",
            "Alice",
            "desc",
            None,
            None,
            None,
            None,
            None,
            &[],
        );
        assert_eq!(body["chapters"], json!([]));
        assert!(body.get("tags").is_none());
    }

    #[test]
    fn character_body_writes_normalized_aliases() {
        let body = character_body(
            "project",
            "陈默",
            "desc",
            Some("ch-1"),
            None,
            None,
            None,
            None,
            &[
                " 默哥 ".to_string(),
                "陈默".to_string(),
                "".to_string(),
                "默哥".to_string(),
                "阿默".to_string(),
            ],
        );
        assert_eq!(body["aliases"], json!(["默哥", "阿默"]));
        assert_eq!(body["chapters"], json!(["ch-1"]));
        assert!(body.get("tags").is_none());
    }

    #[test]
    fn normalize_aliases_trims_dedupes_drops_self_and_overlong() {
        let long = "一".repeat(21);
        let out = normalize_aliases(
            "陈默",
            &[
                " 默哥 ".into(),
                "默哥".into(),
                "陈默".into(),
                " ".into(),
                "默".into(),
                long.clone(),
                "阿默".into(),
            ],
        );
        assert_eq!(out, vec!["默哥".to_string(), "阿默".to_string()]);
        // 英文别名忽略大小写去重、与主名比较也忽略大小写。
        let out = normalize_aliases("Alice", &["alice".into(), "Ali".into(), "ali".into()]);
        assert_eq!(out, vec!["Ali".to_string()]);
    }

    #[test]
    fn scan_result_parses_alias_matches_and_character_aliases() {
        let json = json!({
            "entities": [
                { "type": "character", "name": "陈默", "description": "陈默推开门", "aliases": ["默哥"], "mentioned": true, "active": true }
            ],
            "aliasMatches": [
                { "aliasType": "alias_match", "primaryName": "陈默", "aliases": ["默哥"], "context": "陈默，人称默哥" }
            ]
        });
        let result: ScanResult = serde_json::from_value(json).unwrap();
        assert_eq!(result.entities.len(), 1);
        assert_eq!(result.entities[0].string_list("aliases"), vec!["默哥".to_string()]);
        assert!(result.entities[0].string_list("missing").is_empty());
        assert_eq!(result.alias_matches.len(), 1);
        assert_eq!(result.alias_matches[0].primary_name, "陈默");
        assert_eq!(result.alias_matches[0].aliases, vec!["默哥".to_string()]);
        assert_eq!(result.alias_matches[0].context, "陈默，人称默哥");
        // 旧响应（无 aliasMatches / aliases）保持兼容。
        let old: ScanResult = serde_json::from_value(json!({ "entities": [], "events": [] })).unwrap();
        assert!(old.alias_matches.is_empty());
    }

    #[test]
    fn character_scan_request_serializes_camel_case_contract() {
        let refs = vec![CharacterRef {
            id: "c-1".into(),
            name: "陈默".into(),
            aliases: vec!["默哥".into()],
        }];
        let request = CharacterScanRequest {
            chapter_content: "陈默推开门。",
            chapter_order: 2,
            existing_characters: Some(&refs),
        };
        let body = serde_json::to_value(&request).unwrap();
        assert_eq!(body["chapterContent"], json!("陈默推开门。"));
        assert_eq!(body["chapterOrder"], json!(2));
        assert_eq!(
            body["existingCharacters"],
            json!([{ "id": "c-1", "name": "陈默", "aliases": ["默哥"] }])
        );
        // 项目只走 X-Project-Id 头，body 不带 projectId。
        assert!(body.get("projectId").is_none());

        let empty = CharacterScanRequest {
            chapter_content: "正文",
            chapter_order: 0,
            existing_characters: None,
        };
        let body = serde_json::to_value(&empty).unwrap();
        assert!(body.get("existingCharacters").is_none());
    }

    #[test]
    fn item_body_stores_chapter_id_not_order() {
        let body = item_body("project", "玉佩", "desc", Some(" chapter-2 "), None);
        assert_eq!(body["chapters"], json!(["chapter-2"]));
        assert_eq!(body["type"], "other");
        assert!(body.get("tags").is_none());

        let body = item_body("project", "玉佩", "desc", None, Some("treasure"));
        assert_eq!(body["chapters"], json!([]));
        assert_eq!(body["type"], "treasure");
        assert!(body.get("tags").is_none());
    }

    #[test]
    fn location_body_stores_chapter_id_not_order() {
        let body = location_body("project", "山神庙", "desc", Some(" chapter-3 "));
        assert_eq!(body["chapters"], json!(["chapter-3"]));
        assert!(body.get("tags").is_none());

        let body = location_body("project", "山神庙", "desc", None);
        assert_eq!(body["chapters"], json!([]));
        assert!(body.get("tags").is_none());

        let body = location_body("project", "山神庙", "desc", Some("  "));
        assert_eq!(body["chapters"], json!([]));
    }

    #[test]
    fn ai_available_matches_chat_precheck() {
        let cfg = |provider: &str, key: bool, model: &str| AiConfigDto {
            provider: provider.into(),
            api_key_configured: key,
            model: model.into(),
            ..AiConfigDto::default()
        };
        assert!(!ai_available(&cfg("openai", false, "gpt-4-turbo")));
        assert!(ai_available(&cfg("openai", true, "gpt-4-turbo")));
        assert!(ai_available(&cfg("ollama", false, "")));
        assert!(ai_available(&cfg("magpie", false, "qwen")));
        assert!(!ai_available(&cfg("magpie", false, "  ")));
    }

    #[test]
    fn availability_classifies_configured_unconfigured_and_read_failure() {
        let configured = AiConfigDto {
            provider: "openai".into(),
            api_key_configured: true,
            model: "gpt-4-turbo".into(),
            ..AiConfigDto::default()
        };
        let unconfigured = AiConfigDto {
            provider: "openai".into(),
            api_key_configured: false,
            model: "gpt-4-turbo".into(),
            ..AiConfigDto::default()
        };
        assert_eq!(classify_ai_config(Ok(configured)), AiAvailability::Available);
        assert_eq!(
            classify_ai_config(Ok(unconfigured)),
            AiAvailability::NotConfigured
        );
        assert_eq!(
            classify_ai_config(Err(ApiError {
                status: 0,
                code: "NETWORK_ERROR".into(),
                message: "配置读取失败".into(),
            })),
            AiAvailability::Unknown
        );
    }
}

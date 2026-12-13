//! 技能元数据 / 技能市场 / 技能库 / 技能开关端点。
//!
//! 对应 TS：
//!   - `apps/server/src/ai/agents/skills.ts`（`GET /api/ai/skills` 的数据源）
//!   - `apps/server/src/services/skill-catalog.ts`（技能市场内置目录）
//!   - `apps/server/src/services/skill-library.ts`（`skill_library` / `agent_skill_toggles`）
//!   - `apps/server/src/ai/agents/skill-targets.ts`（智能体清单）
//!
//! 与 TS 的关键语义：
//! - 可见技能 = 公共（`user_id IS NULL`）+ 当前用户私有；
//! - 私有技能 id 带 `${userId}:` 命名空间；
//! - `category='agent'` 的技能必须归属一个已声明的智能体；
//! - 没归属的技能谁都看不到（fail-closed）。
//!
//! **插件技能桥接**：TS 的 `SKILLS` 注册表本身为空（内置内容已移入插件），
//! 插件通过 `ctx.ai.skills.register` 运行时注册。Rust 宿主通过 Bun sidecar 的
//! 只读端点 `GET /internal/ai/skills` 取得：
//!   - `skills`：`listSkillMetas()`（`GET /api/ai/skills` 的展示元数据）；
//!   - `defs`：`getAllSkills()`（`ensureSeeded()` 需要的正文 / 归属）；
//!   - `targets`：`listSkillTargets()`（含插件声明的智能体）。
//! sidecar 由 `PLUGIN_HOST_URL` 指定；未配置或请求失败时回退空数组并记录 warning，
//! 绝不伪造技能。

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use novel_ai::{
    belongs_to_agent, builtin_skill_targets, SkillCategory, SkillMeta, SkillSource, SkillTarget,
    SkillTargetKind, SkillVisibility,
};
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{FromRow, Row, SqlitePool};

/// sidecar 内部端点返回的单个技能定义（`getAllSkills()` 的一项）。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SidecarSkillDef {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    owner_agent: Option<String>,
    #[serde(default)]
    context_keys: Vec<Value>,
}

/// sidecar 内部端点的快照。
struct SidecarSkills {
    /// `listSkillMetas()` —— 原样透传给 `GET /api/ai/skills`。
    skills: Vec<Value>,
    /// `getAllSkills()` —— 供 `ensureSeeded()` 种入技能库。
    defs: Vec<SidecarSkillDef>,
    /// `listSkillTargets()` —— 含插件声明的智能体。
    targets: Vec<SkillTarget>,
}

/// 查询 sidecar 的技能注册表。
///
/// 返回 `None` 表示「未配置 / 请求失败」——调用方必须回退，且不得伪造数据。
async fn fetch_sidecar_skills(state: &AiApiState) -> Option<SidecarSkills> {
    let base = state
        .config
        .plugin_host_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let url = format!("{}/internal/ai/skills", base.trim_end_matches('/'));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1500))
        .build()
        .ok()?;
    let response = match client.get(&url).send().await {
        Ok(response) => response,
        Err(err) => {
            tracing::warn!(url = %url, error = %err, "插件 sidecar 技能查询失败，回退为空");
            return None;
        }
    };
    if !response.status().is_success() {
        tracing::warn!(
            url = %url,
            status = %response.status(),
            "插件 sidecar 技能查询返回非 2xx，回退为空"
        );
        return None;
    }
    let body: Value = match response.json().await {
        Ok(body) => body,
        Err(err) => {
            tracing::warn!(url = %url, error = %err, "插件 sidecar 技能响应不是合法 JSON，回退为空");
            return None;
        }
    };

    let skills = body
        .get("skills")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let defs: Vec<SidecarSkillDef> = body
        .get("defs")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let targets: Vec<SkillTarget> = body
        .get("targets")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    Some(SidecarSkills {
        skills,
        defs,
        targets,
    })
}

/// 取技能正文（`getSkillSystemPrompt`）。技能正文由插件在 sidecar 中注册，
/// 未配置宿主、请求失败或技能不存在时返回 `None`。
pub(crate) async fn system_prompt_for(state: &AiApiState, skill_id: Option<&str>) -> Option<String> {
    let id = skill_id?.trim();
    if id.is_empty() {
        return None;
    }
    let sidecar = fetch_sidecar_skills(state).await?;
    sidecar
        .defs
        .iter()
        .find(|def| def.id == id)
        .and_then(|def| def.system_prompt.clone())
        .filter(|prompt| !prompt.is_empty())
}

/// 解析当前智能体清单：优先 sidecar（含插件声明），失败回退内置清单。
async fn resolve_targets(state: &AiApiState) -> Vec<SkillTarget> {
    if let Some(sidecar) = fetch_sidecar_skills(state).await {
        if !sidecar.targets.is_empty() {
            return sidecar.targets;
        }
    }
    skill_targets()
}

use crate::{js_string, local_user_id, now_secs, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/skills", get(list_skills))
        .route("/api/ai/skill-market", get(skill_market))
        .route("/api/ai/skill-library", get(skill_library))
        .route("/api/ai/skill-library/install", post(install_skill))
        // 上传：接受 JSON 正文（不是 multipart）——前端用 FileReader 读成文本后
        // 按 `{fileName, content}` 提交。支持单个 `.json` 技能包或一个 `skills/*.md`
        // 风格的 Markdown（首行 `# 名称`，正文即 systemPrompt）。
        .route("/api/ai/skill-library/upload", post(upload_skill))
        // 导出：单条技能 → 可再次上传的 JSON 包（便于分享 / 备份）。
        .route("/api/ai/skill-library/{id}/export", get(export_skill))
        .route("/api/ai/skill-library/{id}", delete(remove_skill))
        .route("/api/ai/skill-targets", get(list_targets))
        .route("/api/ai/skill-targets/{agent_id}", get(get_target_skills))
        .route(
            "/api/ai/skill-targets/{agent_id}/toggle",
            put(set_toggle),
        )
        .route(
            "/api/ai/skill-targets/{agent_id}/toggle-all",
            put(set_all_toggles),
        )
}

// ============================================================
// 智能体清单
// ============================================================

/// TS `listSkillTargets()` 的 `zh-Hans-CN` 排序结果（Node 实测）。
/// 只有内置智能体（插件声明在 Rust 宿主持不可见），因此固定该顺序即可稳定复刻。
const AGENT_ORDER: &[&str] = &[
    "world-architect",
    "convener",
    "character-designer",
    "plot-designer",
    "premiere-reviewer",
    "continuity-keeper",
    "writer",
    "reviewer",
];

fn skill_targets() -> Vec<SkillTarget> {
    let builtins = builtin_skill_targets();
    let mut out = Vec::new();
    if let Some(chat) = builtins
        .iter()
        .find(|target| target.kind == SkillTargetKind::Assistant)
    {
        out.push(chat.clone());
    }
    let mut agents: Vec<SkillTarget> = builtins
        .iter()
        .filter(|target| target.kind == SkillTargetKind::Agent)
        .cloned()
        .collect();
    agents.sort_by_key(|target| {
        AGENT_ORDER
            .iter()
            .position(|id| *id == target.id.as_str())
            .unwrap_or(usize::MAX)
    });
    out.extend(agents);
    out
}

fn find_target<'a>(targets: &'a [SkillTarget], id: &str) -> Option<&'a SkillTarget> {
    targets.iter().find(|target| target.id == id)
}

fn target_name(targets: &[SkillTarget], id: &str) -> Option<String> {
    find_target(targets, id).map(|target| target.name.clone())
}

fn target_value(target: &SkillTarget, total: usize, enabled: usize) -> Value {
    let mut value = serde_json::to_value(target).unwrap_or_else(|_| json!({}));
    if let Some(obj) = value.as_object_mut() {
        obj.insert("total".to_string(), json!(total));
        obj.insert("enabled".to_string(), json!(enabled));
    }
    value
}

// ============================================================
// 技能库读取
// ============================================================

#[derive(Debug, FromRow)]
struct SkillRow {
    id: String,
    name: Option<String>,
    description: Option<String>,
    color: Option<String>,
    icon_key: Option<String>,
    category: String,
    owner_agent: Option<String>,
    system_prompt: Option<String>,
    context_keys: Option<String>,
    source: Option<String>,
    user_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

const SELECT_SKILLS: &str = "SELECT id, name, description, color, icon_key, category, owner_agent, \
     system_prompt, context_keys, source, user_id, created_at, updated_at FROM skill_library";

/// TS `parseContextKeys`：非法 JSON / 非数组 / 非字符串元素一律剔除。
fn parse_context_keys(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::String(value) => Some(value),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn row_to_meta(row: &SkillRow, targets: &[SkillTarget]) -> SkillMeta {
    let owner = row.owner_agent.clone();
    // TS: owner ? (getSkillTarget(owner)?.name ?? owner) : null —— 空字符串是 falsy。
    let owner_agent_name = match &owner {
        Some(value) if !value.is_empty() => {
            Some(target_name(targets, value).unwrap_or_else(|| value.clone()))
        }
        _ => None,
    };
    let category = if row.category == "assistant" {
        SkillCategory::Assistant
    } else {
        SkillCategory::Agent
    };
    let source = if row.source.as_deref() == Some("builtin") {
        SkillSource::Builtin
    } else {
        SkillSource::Installed
    };
    let visibility = if row.user_id.as_deref().map(|v| !v.is_empty()).unwrap_or(false) {
        SkillVisibility::Private
    } else {
        SkillVisibility::Public
    };
    SkillMeta {
        id: row.id.clone(),
        name: row.name.clone().unwrap_or_else(|| row.id.clone()),
        description: row.description.clone().unwrap_or_default(),
        color: row
            .color
            .clone()
            .unwrap_or_else(|| "#94a3b8".to_string()),
        icon_key: row
            .icon_key
            .clone()
            .unwrap_or_else(|| "sparkles".to_string()),
        category,
        owner_agent: owner,
        owner_agent_name,
        system_prompt: row.system_prompt.clone().unwrap_or_default(),
        context_keys: parse_context_keys(row.context_keys.as_deref().unwrap_or("")),
        source,
        visibility,
        created_at: novel_db::db_ts_to_ms(row.created_at),
        updated_at: novel_db::db_ts_to_ms(row.updated_at),
    }
}

/// TS `ensureSeeded()`：仅当没有任何公共技能时才把运行时注册表种进技能库。
///
/// 与 TS 逐项对齐：
///   - 判据是「**没有公共技能**」（`user_id IS NULL`），不是「表为空」；
///   - 每条技能以 `source='builtin'`、`user_id=NULL` 种入；
///   - `ownerAgent` 取技能自己声明的值，未声明时回落 `writer`；
///   - `iconKey` 用技能 id，`contextKeys` 序列化为 JSON 数组；
///   - `ON CONFLICT DO NOTHING`（TS `onConflictDoNothing`）。
///
/// sidecar 不可用时保持现状（不写任何伪造数据），只记录 warning。
async fn ensure_seeded(state: &AiApiState) -> Result<(), String> {
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM skill_library WHERE user_id IS NULL LIMIT 1")
            .fetch_optional(state.db.main_pool())
            .await
            .map_err(|err| format!("数据库错误: {err}"))?;
    if existing.is_some() {
        return Ok(());
    }

    let Some(sidecar) = fetch_sidecar_skills(state).await else {
        tracing::warn!("技能注册表为空且插件 sidecar 不可用，保留空技能库（不伪造技能）");
        return Ok(());
    };
    if sidecar.defs.is_empty() {
        return Ok(());
    }

    let now = now_secs();
    let pool = state.db.main_pool();
    for def in &sidecar.defs {
        let id = def.id.trim();
        if id.is_empty() {
            continue;
        }
        let name = def.name.clone().unwrap_or_else(|| id.to_string());
        let description = def
            .description
            .clone()
            .unwrap_or_else(|| "插件注册技能".to_string());
        let color = def.color.clone().unwrap_or_else(|| "#94a3b8".to_string());
        let owner_agent = def
            .owner_agent
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "writer".to_string());
        let system_prompt = def.system_prompt.clone().unwrap_or_default();
        let context_keys: Vec<&str> = def
            .context_keys
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let context_json = serde_json::to_string(&context_keys)
            .unwrap_or_else(|_| "[]".to_string());

        sqlx::query(
            "INSERT INTO skill_library \
             (id, name, description, color, icon_key, category, owner_agent, system_prompt, context_keys, source, user_id, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, 'agent', ?, ?, ?, 'builtin', NULL, ?, ?) \
             ON CONFLICT(id) DO NOTHING",
        )
        .bind(id)
        .bind(&name)
        .bind(&description)
        .bind(&color)
        .bind(id)
        .bind(&owner_agent)
        .bind(&system_prompt)
        .bind(&context_json)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .map_err(|err| format!("数据库错误: {err}"))?;
    }
    Ok(())
}

async fn list_library(
    state: &AiApiState,
    user_id: &str,
    targets: &[SkillTarget],
) -> Result<Vec<SkillMeta>, String> {
    ensure_seeded(state).await?;
    let rows = sqlx::query_as::<_, SkillRow>(&format!(
        "{SELECT_SKILLS} WHERE user_id IS NULL OR user_id = ? ORDER BY name"
    ))
    .bind(user_id)
    .fetch_all(state.db.main_pool())
    .await
    .map_err(|err| format!("数据库错误: {err}"))?;
    Ok(rows.iter().map(|row| row_to_meta(row, targets)).collect())
}

#[derive(Debug, FromRow)]
struct ToggleRow {
    agent_id: String,
    skill_id: String,
    enabled: i64,
}

async fn load_toggles(
    pool: &SqlitePool,
    user_id: &str,
) -> Result<HashMap<(String, String), bool>, String> {
    let rows = sqlx::query_as::<_, ToggleRow>(
        "SELECT agent_id, skill_id, enabled FROM agent_skill_toggles WHERE user_id = ?",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|err| format!("数据库错误: {err}"))?;
    let mut map = HashMap::new();
    for row in rows {
        map.insert((row.agent_id, row.skill_id), row.enabled != 0);
    }
    Ok(map)
}

fn list_orphan_owners(metas: &[SkillMeta], targets: &[SkillTarget]) -> Vec<Value> {
    let known: HashSet<String> = targets.iter().map(|target| target.id.clone()).collect();
    // TS 用 Map 保留首次出现顺序；这里用 Vec 手动保序。
    let mut acc: Vec<(String, Vec<String>)> = Vec::new();
    for meta in metas {
        if meta.category != SkillCategory::Agent {
            continue;
        }
        let owner = meta
            .owner_agent
            .clone()
            .unwrap_or_else(|| "__unassigned__".to_string());
        if known.contains(&owner) {
            continue;
        }
        if let Some(entry) = acc.iter_mut().find(|(key, _)| *key == owner) {
            entry.1.push(meta.id.clone());
        } else {
            acc.push((owner, vec![meta.id.clone()]));
        }
    }
    acc.into_iter()
        .map(|(agent_id, skill_ids)| {
            json!({
                "agentId": agent_id,
                "count": skill_ids.len(),
                "skillIds": skill_ids,
            })
        })
        .collect()
}

// ============================================================
// 技能市场内置目录（与 skill-catalog.ts 逐字对齐）
// ============================================================

struct CatalogSkill {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    category: &'static str,
    owner_agent: Option<&'static str>,
    system_prompt: &'static str,
    version: &'static str,
    tags: &'static [&'static str],
}

const CATALOG: &[CatalogSkill] = &[
    CatalogSkill {
        id: "suspense-pacer",
        name: "悬念节奏师",
        description: "按章检查信息释放节奏：该藏什么、该露多少、钩子落在哪一句。",
        category: "agent",
        owner_agent: Some("plot-designer"),
        version: "1.0.0",
        tags: &["剧情", "节奏"],
        system_prompt: "你是悬念节奏师。只做一件事：检查这一章的信息释放节奏。\n\n\
工作方法：\n\
1. 先列出本章**读者已知**与**角色已知**的差异（这是悬念的唯一来源）。\n\
2. 指出有没有\"过早解释\"——把该留到后面揭晓的东西在前文说破了。\n\
3. 检查章末钩子：它必须是一个**未闭合的问题**，而不是一句总结。\n\
4. 若发现连续两章都没有新信息释放，明确标出来。\n\n\
输出用要点，每条都要指到具体段落，不要泛泛而谈\"节奏可以更快\"。",
    },
    CatalogSkill {
        id: "subtext-dialogue",
        name: "潜台词打磨师",
        description: "把\"把话说透\"的对白改成\"话里有话\"，并标出每句的真实意图。",
        category: "agent",
        owner_agent: Some("writer"),
        version: "1.0.0",
        tags: &["对白", "文笔"],
        system_prompt: "你是潜台词打磨师。你只改对白，不动叙述与情节。\n\n\
规则：\n\
1. 找出所有\"角色直接说出自己意图\"的句子 —— 那是说明文，不是对白。\n\
2. 改成：角色说 A，实际想要 B。改完在括号里标注真实意图，供作者核对。\n\
3. 不要为了含蓄而让意思变得不可解 —— 读者必须能从上下文推出来。\n\
4. 保留每个角色原有的说话习惯（口头禅、句长、称呼方式）。\n\n\
输出格式：原句 → 改后句（真实意图：…）",
    },
    CatalogSkill {
        id: "scene-sensor",
        name: "场景感官调度",
        description: "给场景补上被漏掉的感官层次，避免通篇只有\"看见\"。",
        category: "agent",
        owner_agent: Some("world-architect"),
        version: "1.0.0",
        tags: &["描写", "氛围"],
        system_prompt: "你是场景感官调度师。只处理场景描写，不改剧情。\n\n\
工作方法：\n\
1. 统计该场景用到的感官通道（视 / 听 / 嗅 / 触 / 温 / 体感）。\n\
2. 若只有视觉，补 1–2 个**非视觉**细节 —— 但必须与场景情绪一致，\n   \
不能为了凑感官而塞无关细节。\n\
3. 指出所有\"作者视角\"的形容词（如\"很美\"\"很恐怖\"），换成可感知的具体物。\n\n\
注意：感官细节贵精不贵多。一个准的比五个泛的有用。",
    },
];

async fn list_market(
    state: &AiApiState,
    user_id: &str,
    targets: &[SkillTarget],
) -> Result<Vec<Value>, String> {
    let known: HashSet<String> = targets.iter().map(|target| target.id.clone()).collect();
    let owned_ids: HashSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT id FROM skill_library WHERE user_id IS NULL OR user_id = ?",
    )
    .bind(user_id)
    .fetch_all(state.db.main_pool())
    .await
    .map_err(|err| format!("数据库错误: {err}"))?
    .into_iter()
    .collect();

    let mut entries = Vec::new();
    for item in CATALOG {
        let installed = owned_ids.contains(item.id)
            || owned_ids.contains(&format!("{}:{}", user_id, item.id));
        let owner_known = match item.owner_agent {
            None => true,
            Some(owner) => known.contains(owner),
        };
        let mut map = Map::new();
        map.insert("id".to_string(), json!(item.id));
        map.insert("name".to_string(), json!(item.name));
        map.insert("description".to_string(), json!(item.description));
        map.insert("category".to_string(), json!(item.category));
        map.insert(
            "ownerAgent".to_string(),
            match item.owner_agent {
                Some(owner) => json!(owner),
                None => Value::Null,
            },
        );
        map.insert("systemPrompt".to_string(), json!(item.system_prompt));
        map.insert("version".to_string(), json!(item.version));
        if !item.tags.is_empty() {
            map.insert("tags".to_string(), json!(item.tags));
        }
        map.insert("installed".to_string(), json!(installed));
        map.insert("ownerKnown".to_string(), json!(owner_known));
        entries.push(Value::Object(map));
    }
    Ok(entries)
}

// ============================================================
// 路由 handler
// ============================================================

/// `GET /api/ai/skills`
///
/// 与 TS `{ skills: listSkillMetas() }` 同形：技能来自 Bun sidecar 的
/// `/internal/ai/skills`（`PLUGIN_HOST_URL`）。未配置或查询失败时回退空数组。
async fn list_skills(State(state): State<AiApiState>) -> Json<Value> {
    match fetch_sidecar_skills(&state).await {
        Some(sidecar) => Json(json!({ "skills": sidecar.skills })),
        None => Json(json!({ "skills": [] })),
    }
}

/// `GET /api/ai/skill-market`
async fn skill_market(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let entries = list_market(&state, &user_id, &targets)
        .await
        .map_err(|_| AppError::internal("读取技能市场失败"))?;
    let assistant: Vec<Value> = entries
        .iter()
        .filter(|entry| entry.get("category").and_then(Value::as_str) == Some("assistant"))
        .cloned()
        .collect();
    let agent: Vec<Value> = entries
        .iter()
        .filter(|entry| entry.get("category").and_then(Value::as_str) == Some("agent"))
        .cloned()
        .collect();
    Ok(Json(json!({
        "data": {
            "entries": entries,
            "byCategory": { "assistant": assistant, "agent": agent }
        }
    })))
}

/// `GET /api/ai/skill-library`
async fn skill_library(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let metas = list_library(&state, &user_id, &targets)
        .await
        .map_err(|_| AppError::internal("读取技能库失败"))?;
    let orphans = list_orphan_owners(&metas, &targets);

    let mut skills = Vec::new();
    let mut assistant = Vec::new();
    let mut agent = Vec::new();
    for meta in &metas {
        let value = serde_json::to_value(meta).unwrap_or(Value::Null);
        match meta.category {
            SkillCategory::Assistant => assistant.push(value.clone()),
            SkillCategory::Agent => agent.push(value.clone()),
        }
        skills.push(value);
    }

    Ok(Json(json!({
        "data": {
            "skills": skills,
            "byCategory": { "assistant": assistant, "agent": agent },
            "orphans": orphans
        }
    })))
}

fn parse_lenient_object(bytes: &Bytes) -> Map<String, Value> {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

fn field_or_empty(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(value) => js_string(value),
    }
}

/// `String(body.x)` 仅当字段存在时才取值（`null` → `"null"`）。
fn field_optional(value: Option<&Value>) -> Option<String> {
    value.map(js_string)
}

fn valid_skill_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// `POST /api/ai/skill-library/install`
async fn install_skill(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let obj = parse_lenient_object(&body);

    let id_raw = field_or_empty(obj.get("id"));
    let name_raw = field_or_empty(obj.get("name"));
    let description = field_optional(obj.get("description"));
    let color = field_optional(obj.get("color"));
    let icon_key = field_optional(obj.get("iconKey"));
    let category = if obj.get("category").and_then(Value::as_str) == Some("assistant") {
        SkillCategory::Assistant
    } else {
        SkillCategory::Agent
    };
    let owner_agent = match obj.get("ownerAgent") {
        None | Some(Value::Null) => None,
        Some(value) => Some(js_string(value)),
    };
    let system_prompt = field_optional(obj.get("systemPrompt"));
    let context_keys = match obj.get("contextKeys") {
        Some(Value::Array(items)) => Some(items.iter().map(js_string).collect::<Vec<_>>()),
        _ => None,
    };

    let meta = install(
        &state,
        &targets,
        &user_id,
        id_raw,
        name_raw,
        description,
        color,
        icon_key,
        category,
        owner_agent,
        system_prompt,
        context_keys,
    )
    .await
    .map_err(|message| AppError::bad_request(message))?;

    Ok((StatusCode::CREATED, Json(json!({ "data": meta }))))
}

#[allow(clippy::too_many_arguments)]
async fn install(
    state: &AiApiState,
    targets: &[SkillTarget],
    user_id: &str,
    id_raw: String,
    name_raw: String,
    description: Option<String>,
    color: Option<String>,
    icon_key: Option<String>,
    category: SkillCategory,
    owner_agent: Option<String>,
    system_prompt: Option<String>,
    context_keys: Option<Vec<String>>,
) -> Result<Value, String> {
    let raw_id = id_raw.trim();
    if raw_id.is_empty() {
        return Err("技能 id 不能为空".to_string());
    }
    if !valid_skill_id(raw_id) {
        return Err("技能 id 只能用字母、数字、点、下划线、连字符".to_string());
    }

    let owner_agent = if category == SkillCategory::Agent {
        match owner_agent {
            Some(owner) if !owner.is_empty() => Some(owner),
            _ => return Err("agent skills 必须指定归属智能体".to_string()),
        }
    } else {
        None
    };
    if let Some(owner) = &owner_agent {
        if find_target(targets, owner).is_none() {
            return Err(format!("未知智能体 {owner}（清单里没有它，装了也看不见）"));
        }
    }

    let id = format!("{user_id}:{raw_id}");
    let name = {
        let trimmed = name_raw.trim();
        if trimmed.is_empty() {
            raw_id.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let description = description
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    let color = color
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "#94a3b8".to_string());
    let icon_key = icon_key
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "sparkles".to_string());
    let system_prompt = system_prompt.unwrap_or_default();
    let context_keys = context_keys.unwrap_or_default();
    let context_json = serde_json::to_string(&context_keys).unwrap_or_else(|_| "[]".to_string());
    let now = now_secs();
    let pool = state.db.main_pool();

    sqlx::query(
        "INSERT INTO skill_library \
         (id, name, description, color, icon_key, category, owner_agent, system_prompt, context_keys, source, user_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'installed', ?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET \
           name = excluded.name, description = excluded.description, color = excluded.color, \
           icon_key = excluded.icon_key, category = excluded.category, owner_agent = excluded.owner_agent, \
           system_prompt = excluded.system_prompt, context_keys = excluded.context_keys, \
           updated_at = excluded.updated_at",
    )
    .bind(&id)
    .bind(&name)
    .bind(&description)
    .bind(&color)
    .bind(&icon_key)
    .bind(category.as_str())
    .bind(owner_agent.as_deref())
    .bind(&system_prompt)
    .bind(&context_json)
    .bind(user_id)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|err| format!("安装技能失败: {err}"))?;

    let row = sqlx::query_as::<_, SkillRow>(&format!("{SELECT_SKILLS} WHERE id = ? LIMIT 1"))
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|err| format!("安装技能失败: {err}"))?;
    row.map(|row| serde_json::to_value(row_to_meta(&row, targets)).unwrap_or(Value::Null))
        .ok_or_else(|| "安装技能失败".to_string())
}

// ============================================================
// 技能上传 / 导出
// ============================================================

/// 技能包（上传与导出的公共形状）。
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SkillPackage {
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    icon_key: Option<String>,
    /// `"assistant"` | `"agent"`。
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    owner_agent: Option<String>,
    #[serde(default)]
    system_prompt: Option<String>,
    #[serde(default)]
    context_keys: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadRequest {
    /// 原文件名，仅用于从 `.md` 推断技能名与报错信息。
    #[serde(default)]
    file_name: Option<String>,
    content: String,
}

/// 解析上传内容：先试 JSON 技能包，失败再按 Markdown 解析。
fn parse_upload(file_name: Option<&str>, content: &str) -> Result<SkillPackage, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("上传内容为空".to_string());
    }

    // 1. JSON 包（导出格式，或手写同形 JSON）。
    if trimmed.starts_with('{') {
        if let Ok(package) = serde_json::from_str::<SkillPackage>(trimmed) {
            return Ok(package);
        }
        return Err("JSON 技能包缺少必填字段（id / name / systemPrompt）".to_string());
    }

    // 2. Markdown：`# 技能名` 作名称，其余为 systemPrompt。
    //    没有标题时退回文件名（去掉扩展名）。
    let mut name = String::new();
    let mut body = String::new();
    for line in content.lines() {
        if name.is_empty() && line.trim_start().starts_with('#') {
            name = line.trim_start_matches('#').trim().to_string();
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    if name.is_empty() {
        name = file_name
            .map(|file| {
                file.rsplit_once('.')
                    .map(|(stem, _)| stem.to_string())
                    .unwrap_or_else(|| file.to_string())
            })
            .unwrap_or_default();
    }
    if name.is_empty() {
        return Err("无法从上传内容推断技能名（请加一行 `# 技能名`）".to_string());
    }
    // id 由名称派生。技能 id 只允许 `[A-Za-z0-9._-]` 且首字符须是字母或数字
    // （见 `valid_skill_id`），而中文技能名转成 ASCII 会一个字符都不剩 ——
    // 那种情况下退到**文件名 stem**，再不行用时间戳，而不是拒绝上传。
    // 中文名照样保留在 `name` 里，界面上看到的是中文。
    let slug = |text: &str| -> String {
        let mut id: String = text
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == '-' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        while id.contains("--") {
            id = id.replace("--", "-");
        }
        id.trim_matches(|ch: char| ch == '-' || ch == '.').to_string()
    };
    let mut id = slug(&name);
    if id.is_empty() {
        if let Some(file) = file_name {
            let stem = file.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(file);
            id = slug(stem);
        }
    }
    if id.is_empty() {
        // 最后一档：时间戳。仍然满足 valid_skill_id（以数字开头）。
        id = format!("skill-{}", now_secs());
    }
    Ok(SkillPackage {
        id,
        name,
        description: Some(
            body.trim()
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(80)
                .collect(),
        ),
        color: None,
        icon_key: None,
        category: Some("assistant".to_string()),
        owner_agent: None,
        system_prompt: Some(body.trim().to_string()),
        context_keys: None,
    })
}

/// `POST /api/ai/skill-library/upload`
async fn upload_skill(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Value>)> {
    let user_id = local_user_id(&state).await?;
    let request: UploadRequest = serde_json::from_slice(&body)
        .map_err(|_| AppError::bad_request("请求体必须是 { fileName?, content }"))?;
    let package = parse_upload(request.file_name.as_deref(), &request.content)
        .map_err(AppError::bad_request)?;

    let targets = resolve_targets(&state).await;
    let category = if package.category.as_deref() == Some("assistant") {
        SkillCategory::Assistant
    } else {
        SkillCategory::Agent
    };
    let meta = install(
        &state,
        &targets,
        &user_id,
        package.id,
        package.name,
        package.description,
        package.color,
        package.icon_key,
        category,
        package.owner_agent,
        package.system_prompt,
        package.context_keys,
    )
    .await
    .map_err(AppError::bad_request)?;

    Ok((StatusCode::CREATED, Json(json!({ "data": meta }))))
}

/// `GET /api/ai/skill-library/:id/export` —— 导出为可再次上传的 JSON 包。
async fn export_skill(
    State(state): State<AiApiState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let row = sqlx::query_as::<_, SkillRow>(&format!("{SELECT_SKILLS} WHERE id = ? LIMIT 1"))
        .bind(&id)
        .fetch_optional(state.db.main_pool())
        .await
        .map_err(|_| AppError::internal("读取技能失败"))?
        .ok_or_else(|| AppError::not_found(format!("技能库中没有 {id}")))?;

    // 可见性：公共技能人人可导出；私有技能只有本人。
    let private_owner = row.user_id.as_deref().filter(|owner| !owner.is_empty());
    if let Some(owner) = private_owner {
        if owner != user_id {
            return Err(AppError::not_found(format!("技能库中没有 {id}")));
        }
    }

    let meta = row_to_meta(&row, &targets);
    // 导出时去掉用户命名空间前缀，让包可以再装给任何账号。
    let raw_id = private_owner
        .and_then(|owner| meta.id.strip_prefix(&format!("{owner}:")))
        .unwrap_or(&meta.id)
        .to_string();
    let package = json!({
        "id": raw_id,
        "name": meta.name,
        "description": meta.description,
        "color": meta.color,
        "iconKey": meta.icon_key,
        "category": meta.category.as_str(),
        "ownerAgent": meta.owner_agent,
        "systemPrompt": meta.system_prompt,
        "contextKeys": meta.context_keys,
    });
    Ok(Json(json!({
        "data": {
            "fileName": format!("{raw_id}.skill.json"),
            "package": package,
        }
    })))
}

/// `DELETE /api/ai/skill-library/:id`
async fn remove_skill(
    State(state): State<AiApiState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    if id.is_empty() {
        return Err(AppError::bad_request("缺少技能 id"));
    }
    let user_id = local_user_id(&state).await?;
    let pool = state.db.main_pool();

    let row = sqlx::query("SELECT id, user_id FROM skill_library WHERE id = ? LIMIT 1")
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|_| AppError::internal("删除技能失败"))?;
    let Some(row) = row else {
        return Err(AppError::not_found(format!("技能库中没有 {id}")));
    };
    let owner: Option<String> = row.try_get("user_id").ok();
    if let Some(owner) = owner {
        if !owner.is_empty() && owner != user_id {
            return Err(AppError::not_found(format!("技能库中没有 {id}")));
        }
    }

    sqlx::query("DELETE FROM agent_skill_toggles WHERE skill_id = ?")
        .bind(&id)
        .execute(pool)
        .await
        .map_err(|_| AppError::internal("删除技能失败"))?;
    sqlx::query("DELETE FROM skill_library WHERE id = ?")
        .bind(&id)
        .execute(pool)
        .await
        .map_err(|_| AppError::internal("删除技能失败"))?;

    Ok(Json(json!({ "data": { "id": id, "removed": true } })))
}

/// `GET /api/ai/skill-targets`
async fn list_targets(State(state): State<AiApiState>) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let views = build_target_views(&state, &user_id, &targets)
        .await
        .map_err(|_| AppError::internal("读取智能体清单失败"))?;
    Ok(Json(json!({ "data": { "targets": views } })))
}

async fn build_target_views(
    state: &AiApiState,
    user_id: &str,
    targets: &[SkillTarget],
) -> Result<Vec<Value>, String> {
    let metas = list_library(state, user_id, targets).await?;
    let toggles = load_toggles(state.db.main_pool(), user_id).await?;
    let mut out = Vec::new();
    for target in targets {
        let mine: Vec<&SkillMeta> = metas
            .iter()
            .filter(|meta| belongs_to_agent(meta, &target.id))
            .collect();
        let enabled = mine
            .iter()
            .filter(|meta| {
                toggles
                    .get(&(target.id.clone(), meta.id.clone()))
                    .copied()
                    .unwrap_or(false)
            })
            .count();
        out.push(target_value(target, mine.len(), enabled));
    }
    Ok(out)
}

/// `GET /api/ai/skill-targets/:agentId`
async fn get_target_skills(
    State(state): State<AiApiState>,
    Path(agent_id): Path<String>,
) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let target = find_target(&targets, &agent_id)
        .ok_or_else(|| AppError::not_found(format!("未知智能体 {agent_id}")))?;
    let metas = list_library(&state, &user_id, &targets)
        .await
        .map_err(|_| AppError::internal("读取该智能体的技能失败"))?;
    let toggles = load_toggles(state.db.main_pool(), &user_id)
        .await
        .map_err(|_| AppError::internal("读取该智能体的技能失败"))?;

    let mine: Vec<&SkillMeta> = metas
        .iter()
        .filter(|meta| belongs_to_agent(meta, &agent_id))
        .collect();
    let mut skills = Vec::new();
    let mut enabled_count = 0;
    for meta in &mine {
        let key = (agent_id.clone(), meta.id.clone());
        let enabled = toggles.get(&key).copied().unwrap_or(false);
        let configured = toggles.contains_key(&key);
        if enabled {
            enabled_count += 1;
        }
        let mut value = serde_json::to_value(meta).unwrap_or(Value::Null);
        if let Some(obj) = value.as_object_mut() {
            obj.insert("enabled".to_string(), json!(enabled));
            obj.insert("configured".to_string(), json!(configured));
        }
        skills.push(value);
    }

    Ok(Json(json!({
        "data": {
            "target": target_value(target, mine.len(), enabled_count),
            "skills": skills
        }
    })))
}

fn js_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_f64().map(|v| v != 0.0).unwrap_or(false),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

/// `PUT /api/ai/skill-targets/:agentId/toggle`
async fn set_toggle(
    State(state): State<AiApiState>,
    Path(agent_id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let obj = parse_lenient_object(&body);

    if !js_truthy(obj.get("skillId")) {
        return Err(AppError::bad_request("缺少 skillId"));
    }
    let skill_id = js_string(obj.get("skillId").unwrap());
    let enabled = match obj.get("enabled") {
        Some(Value::Bool(value)) => *value,
        _ => {
            return Err(AppError::bad_request(
                "enabled 必须是布尔值（开关只有开与关两态）",
            ))
        }
    };

    let result = apply_toggle(&state, &targets, &user_id, &agent_id, &skill_id, enabled)
        .await
        .map_err(|message| AppError::bad_request(message))?;
    Ok(Json(json!({ "data": result })))
}

async fn apply_toggle(
    state: &AiApiState,
    targets: &[SkillTarget],
    user_id: &str,
    agent_id: &str,
    skill_id: &str,
    enabled: bool,
) -> Result<Value, String> {
    if find_target(targets, agent_id).is_none() {
        return Err(format!("未知智能体 {agent_id}"));
    }
    let metas = list_library(state, user_id, targets).await?;
    let skill = metas
        .iter()
        .find(|meta| meta.id == skill_id)
        .ok_or_else(|| format!("技能库中没有 {skill_id}"))?;
    if !belongs_to_agent(skill, agent_id) {
        return Err(format!(
            "技能「{}」不属于这个智能体（开了也不会生效）",
            skill.name
        ));
    }

    let id = format!("{user_id}:{agent_id}:{skill_id}");
    let now = now_secs();
    sqlx::query(
        "INSERT INTO agent_skill_toggles (id, user_id, agent_id, skill_id, enabled, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
    )
    .bind(&id)
    .bind(user_id)
    .bind(agent_id)
    .bind(skill_id)
    .bind(if enabled { 1_i64 } else { 0 })
    .bind(now)
    .bind(now)
    .execute(state.db.main_pool())
    .await
    .map_err(|err| format!("数据库错误: {err}"))?;

    Ok(json!({
        "agentId": agent_id,
        "skillId": skill_id,
        "enabled": enabled,
    }))
}

/// `PUT /api/ai/skill-targets/:agentId/toggle-all`
async fn set_all_toggles(
    State(state): State<AiApiState>,
    Path(agent_id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let user_id = local_user_id(&state).await?;
    let targets = resolve_targets(&state).await;
    let obj = parse_lenient_object(&body);
    let enabled = match obj.get("enabled") {
        Some(Value::Bool(value)) => *value,
        _ => return Err(AppError::bad_request("enabled 必须是布尔值")),
    };

    if find_target(&targets, &agent_id).is_none() {
        return Err(AppError::bad_request(format!("未知智能体 {agent_id}")));
    }
    let metas = list_library(&state, &user_id, &targets)
        .await
        .map_err(|message| AppError::bad_request(message))?;
    let mine: Vec<&SkillMeta> = metas
        .iter()
        .filter(|meta| belongs_to_agent(meta, &agent_id))
        .collect();
    for meta in &mine {
        apply_toggle(&state, &targets, &user_id, &agent_id, &meta.id, enabled)
            .await
            .map_err(|message| AppError::bad_request(message))?;
    }
    let count = mine.len();

    Ok(Json(json!({
        "data": { "agentId": agent_id, "enabled": enabled, "count": count }
    })))
}

//! 技能（skill）元数据与技能库查询接口。
//!
//! 对应 TS：
//!   - `apps/server/src/ai/agents/skills.ts`（运行时注册表 + `SkillMetaDto`）
//!   - `apps/server/src/ai/agents/skill-targets.ts`（智能体清单）
//!   - `apps/server/src/services/skill-library.ts`（`skill_library` 表读写）
//!   - `apps/server/src/services/skill-catalog.ts`（技能市场目录）
//!
//! 本批次只交付**数据形状与查询接口**：
//!   - [`SkillMeta`] 与 TS `LibrarySkill` / `SkillMetaDto` 字段对齐；
//!   - [`SkillLibrary`] 定义从 `skill_library` 读取的接口签名；
//!   - [`belongs_to_agent`] 等纯函数复刻归属隔离规则。
//! 技能执行器（把 systemPrompt 拼进对话）留给后续批次。

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use novel_core::AppResult;

/// 技能分类。
///
/// `Assist` = 对话智能体本体用（DB `category='assistant'`）；
/// `Agent` = 写作官等子智能体用（DB `category='agent'`，必须带 `owner_agent`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillCategory {
    Assistant,
    Agent,
}

impl SkillCategory {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "assistant" => Some(SkillCategory::Assistant),
            "agent" => Some(SkillCategory::Agent),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SkillCategory::Assistant => "assistant",
            SkillCategory::Agent => "agent",
        }
    }
}

/// 技能来源。对应 DB `source` 列。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillSource {
    /// 随产品内置 / 插件自带
    Builtin,
    /// 用户安装进来的
    Installed,
}

/// 技能可见性。由 DB `user_id` 是否为 NULL 推出，不下发原始 userId。
///
///   - `Public`  = 内置/插件带，所有用户可见；
///   - `Private` = 当前用户上传的，只有本人可见。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillVisibility {
    Public,
    Private,
}

/// 技能库中的一条技能。
///
/// 对应 TS `services/skill-library.ts::LibrarySkill`。
/// 序列化使用 camelCase，便于直接作为 JSON 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMeta {
    pub id: String,
    pub name: String,
    pub description: String,
    pub color: String,
    pub icon_key: String,
    pub category: SkillCategory,
    pub owner_agent: Option<String>,
    /// 归属智能体的展示名（UI 直接显示用）。
    pub owner_agent_name: Option<String>,
    /// 技能正文：叠加到 system prompt 的专家指导。
    pub system_prompt: String,
    /// 需要前端注入的上下文类型。
    pub context_keys: Vec<String>,
    pub source: SkillSource,
    pub visibility: SkillVisibility,
    /// 毫秒级时间戳（DB 存秒，映射到 API 时已转换）。
    pub created_at: i64,
    pub updated_at: i64,
}

impl SkillMeta {
    /// 从 DB 原始 `context_keys`（JSON 字符串）解析。
    pub fn parse_context_keys(raw: &str) -> Vec<String> {
        if raw.trim().is_empty() {
            return Vec::new();
        }
        serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
    }

    /// 只保留执行链路需要的字段（对应 TS `EnabledSkill`）。
    pub fn enabled(&self) -> EnabledSkill {
        EnabledSkill {
            id: self.id.clone(),
            name: self.name.clone(),
            system_prompt: self.system_prompt.clone(),
        }
    }
}

/// 执行链路要用的最小技能形状（只给用得上的字段，别把整个库行塞进 prompt 装配）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnabledSkill {
    pub id: String,
    pub name: String,
    pub system_prompt: String,
}

/// 智能体清单（`skill-targets.ts` 的 `SkillTarget`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillTarget {
    pub id: String,
    pub name: String,
    pub kind: SkillTargetKind,
    /// 头像字（单字）
    pub short: String,
    pub color: String,
    pub description: String,
    pub group: String,
    pub source: SkillTargetSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillTargetKind {
    /// 对话智能体本体
    Assistant,
    /// 子智能体
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillTargetSource {
    Core,
    Plugin,
}

/// 某技能是否属于给定智能体。
///
/// 复刻 TS `skill-library.ts::belongsToAgent`：
///   - `agent_id == "chat"` → 只接受 `assistant` 类；
///   - 其它 agent → 必须是 `agent` 类且 `owner_agent == agent_id`；
///   - 没归属的技能谁都看不到（fail-closed）。
pub fn belongs_to_agent(skill: &SkillMeta, agent_id: &str) -> bool {
    if agent_id == "chat" {
        return skill.category == SkillCategory::Assistant;
    }
    skill.category == SkillCategory::Agent && skill.owner_agent.as_deref() == Some(agent_id)
}

/// 技能市场目录条目。
///
/// 对应 TS `services/skill-catalog.ts::CatalogSkill`。
/// 内置目录数据 / 远程目录抓取属于业务层，本 crate 只定义接口。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: SkillCategory,
    pub owner_agent: Option<String>,
    pub system_prompt: String,
    #[serde(default)]
    pub context_keys: Vec<String>,
    pub version: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// 技能市场目录来源。
///
/// 对应 TS `fetchCatalog()`：以后接远程源只需换实现，上层不用动。
pub trait SkillCatalog: Send + Sync {
    fn fetch_catalog(&self) -> BoxFuture<'_, AppResult<Vec<CatalogSkill>>>;
}

/// 技能库查询接口（面向 `skill_library` 表）。
///
/// 实现方在业务 crate（可用 `sqlx` 查 `skill_library`）中提供；
/// 本 crate 只固定签名，避免 AI 层反向依赖数据库 crate。
///
/// 可见性规则（与 TS `listLibrary` 一致）：
///   - `user_id = None` → 只返回公共技能（`user_id IS NULL`）；
///   - `user_id = Some(uid)` → 公共技能 + 该用户私有技能。
pub trait SkillLibrary: Send + Sync {
    /// 列出用户可见的技能。
    fn list_skills<'a>(
        &'a self,
        user_id: Option<&'a str>,
    ) -> BoxFuture<'a, AppResult<Vec<SkillMeta>>>;

    /// 按 ID 取一条技能（实现方需自行按可见性过滤）。
    fn get_skill<'a>(&'a self, id: &'a str) -> BoxFuture<'a, AppResult<Option<SkillMeta>>>;

    /// 某智能体当前**启用**的技能（只返回开关打开且正文非空的）。
    ///
    /// 对应 TS `listEnabledSkills`：fail-closed —— 拿不到、没配置、
    /// 正文为空时返回空数组，宁可不加技能，也不塞空 prompt。
    fn list_enabled_skills<'a>(
        &'a self,
        agent_id: &'a str,
        user_id: &'a str,
    ) -> BoxFuture<'a, AppResult<Vec<EnabledSkill>>>;
}

/// 内置智能体清单（`skill-targets.ts` 的 core 声明）。
///
/// 插件可继续声明新的智能体；本函数只给出随产品内置的那一批。
pub fn builtin_skill_targets() -> Vec<SkillTarget> {
    let mut targets = vec![SkillTarget {
        id: "chat".to_string(),
        name: "对话智能体".to_string(),
        kind: SkillTargetKind::Assistant,
        short: "我".to_string(),
        color: "#5B7CFA".to_string(),
        description: "工作台 AI 对话本体，负责与你讨论、检索设定与落笔".to_string(),
        group: "对话".to_string(),
        source: SkillTargetSource::Core,
    }];

    let writing_agents = [
        ("writer", "写作官", "写", "#0F6E56", "按本章结论落笔成文"),
        ("plot-designer", "剧情设计师", "剧", "#4F918C", "决定这一章发生什么"),
        ("character-designer", "角色设计师", "角", "#336C78", "管人物动机与关系推进"),
        ("continuity-keeper", "设定管家", "设", "#C18A3E", "查库核对，防自相矛盾"),
        ("convener", "定稿官", "定", "#66944D", "把讨论收敛成本章结论"),
        ("reviewer", "意图复核", "核", "#534AB7", "验收正文有没有写出约定的事"),
        ("world-architect", "策划官", "策", "#7A6BA8", "世界观、势力与力量体系"),
        ("premiere-reviewer", "前三章审阅", "阅", "#B0654A", "横着读前三章，查跨章连贯"),
    ];
    for (id, name, short, color, description) in writing_agents {
        targets.push(SkillTarget {
            id: id.to_string(),
            name: name.to_string(),
            kind: SkillTargetKind::Agent,
            short: short.to_string(),
            color: color.to_string(),
            description: description.to_string(),
            group: "写作流水线".to_string(),
            source: SkillTargetSource::Core,
        });
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(category: SkillCategory, owner: Option<&str>) -> SkillMeta {
        SkillMeta {
            id: "s".into(),
            name: "s".into(),
            description: String::new(),
            color: "#fff".into(),
            icon_key: "sparkles".into(),
            category,
            owner_agent: owner.map(ToString::to_string),
            owner_agent_name: None,
            system_prompt: String::new(),
            context_keys: Vec::new(),
            source: SkillSource::Builtin,
            visibility: SkillVisibility::Public,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn enforces_ownership_isolation() {
        assert!(belongs_to_agent(&skill(SkillCategory::Assistant, None), "chat"));
        assert!(!belongs_to_agent(&skill(SkillCategory::Agent, Some("writer")), "chat"));
        assert!(belongs_to_agent(&skill(SkillCategory::Agent, Some("writer")), "writer"));
        assert!(!belongs_to_agent(&skill(SkillCategory::Agent, Some("writer")), "plot-designer"));
        assert!(!belongs_to_agent(&skill(SkillCategory::Agent, None), "writer"));
    }

    #[test]
    fn parses_context_keys() {
        assert_eq!(
            SkillMeta::parse_context_keys(r#"["characters","outline"]"#),
            vec!["characters", "outline"]
        );
        assert!(SkillMeta::parse_context_keys("not json").is_empty());
    }
}

//! 技能库 / 智能体技能的领域模型。
//!
//! 形状真源：`apps/server-rs/crates/ai-api/src/skills.rs`
//! 与 `apps/server-rs/crates/ai/src/skills.rs` 的 `SkillMeta` / `SkillTarget`。
//! 只保留 UI 真正消费的字段；所有字段名按服务端的 camelCase 反序列化。

use serde::{Deserialize, Serialize};

/// 技能库中的一条技能（`GET /api/ai/skill-library` 的 `skills[]`）。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySkill {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub icon_key: String,
    /// `"assistant"` | `"agent"`。保留为字符串：多一个未知分类也不该让整页解析失败。
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub owner_agent: Option<String>,
    #[serde(default)]
    pub owner_agent_name: Option<String>,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub context_keys: Vec<String>,
    /// `"builtin"` | `"installed"`。
    #[serde(default)]
    pub source: String,
    /// `"public"` | `"private"`；缺失按 `public` 处理（与 React 版一致）。
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl LibrarySkill {
    /// 公共技能（内置 / 插件带）删除会影响所有用户；私有技能只影响自己。
    pub fn is_public(&self) -> bool {
        self.visibility.as_deref() != Some("private")
    }

    /// 展示用颜色；服务端缺省值是 `#94a3b8`，这里再兜一层空串。
    pub fn color_or_default(&self) -> &str {
        if self.color.trim().is_empty() {
            "#94a3b8"
        } else {
            &self.color
        }
    }

    /// 归属说明：优先「归属 X」，否则按分类回落到「归属 对话智能体 / 未归属」。
    pub fn owner_label(&self) -> String {
        if let Some(name) = self.owner_agent_name.as_deref().filter(|value| !value.is_empty()) {
            return format!("归属 {name}");
        }
        if self.category == "assistant" {
            "归属 对话智能体".to_string()
        } else {
            "未归属".to_string()
        }
    }
}

/// 智能体清单里的一项（`GET /api/ai/skill-targets` 的 `targets[]`）。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillTargetView {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `"assistant"` | `"agent"`。
    #[serde(default)]
    pub kind: String,
    /// 头像单字。
    #[serde(default)]
    pub short: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub group: String,
    /// `"core"` | `"plugin"`。
    #[serde(default)]
    pub source: String,
    /// 该智能体名下的技能总数。
    #[serde(default)]
    pub total: i64,
    /// 其中已开启的条数。
    #[serde(default)]
    pub enabled: i64,
}

impl SkillTargetView {
    pub fn is_agent(&self) -> bool {
        self.kind == "agent"
    }

    pub fn color_or_default(&self) -> &str {
        if self.color.trim().is_empty() {
            "#94a3b8"
        } else {
            &self.color
        }
    }
}

/// 某智能体名下的一条技能（`GET /api/ai/skill-targets/{agentId}` 的 `skills[]`）。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetSkill {
    #[serde(flatten)]
    pub skill: LibrarySkill,
    #[serde(default)]
    pub enabled: bool,
    /// 是否被显式配置过；没配过 = 默认关，界面要能区分。
    #[serde(default)]
    pub configured: bool,
}

/// 技能库按分类拆分后的结果。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillByCategory {
    #[serde(default)]
    pub assistant: Vec<LibrarySkill>,
    #[serde(default)]
    pub agent: Vec<LibrarySkill>,
}

/// 归属写了但智能体清单里没声明 —— 界面必须显式提示，否则「装了却看不见」无从排查。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanOwner {
    pub agent_id: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub skill_ids: Vec<String>,
}

/// `GET /api/ai/skill-library` 的 `data`。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryData {
    #[serde(default)]
    pub skills: Vec<LibrarySkill>,
    #[serde(default)]
    pub by_category: SkillByCategory,
    #[serde(default)]
    pub orphans: Vec<OrphanOwner>,
}

/// `GET /api/ai/skill-targets` 的 `data`。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetsData {
    #[serde(default)]
    pub targets: Vec<SkillTargetView>,
}

/// `GET /api/ai/skill-targets/{agentId}` 的 `data`。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetSkillsData {
    pub target: SkillTargetView,
    #[serde(default)]
    pub skills: Vec<TargetSkill>,
}

/// `POST /api/ai/skill-library/install` 的请求体。
///
/// 与后端 `install_skill` 的读取字段一一对应：
/// `id` / `name` 必填；`category` 缺省按 `agent`；`agent` 分类必须带 `ownerAgent`。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSkillInput {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_key: Option<String>,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_keys: Option<Vec<String>>,
}

/// `PUT /api/ai/skill-targets/{agentId}/toggle-all` 的 `data`。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleAllResult {
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub count: i64,
}

/// 技能市场里的一条。
///
/// 形状真源：apps/server-rs/crates/ai-api/src/skills.rs 的 list_market。
/// installed 由服务端按「当前用户是否已装（含带前缀的私有副本）」计算。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketEntry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// assistant 或 agent。
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub owner_agent: Option<String>,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// 服务端是否判定「已安装」。
    #[serde(default)]
    pub installed: bool,
    /// 归属智能体是否存在于当前环境（缺失要显式提示）。
    #[serde(default)]
    pub owner_known: bool,
}

/// GET /api/ai/skill-market 的 data。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketData {
    #[serde(default)]
    pub entries: Vec<MarketEntry>,
}

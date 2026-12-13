//! 技能库 / 智能体技能的后端客户端。
//!
//! 路由真源：`apps/server-rs/crates/ai-api/src/skills.rs`。逐个核对过响应形状：
//!
//! | 方法 | 路径 | 响应 |
//! |---|---|---|
//! | GET    | `/api/ai/skill-library`                    | `{ data: { skills, byCategory, orphans } }` |
//! | POST   | `/api/ai/skill-library/install`            | `201 { data: SkillMeta }` |
//! | DELETE | `/api/ai/skill-library/{id}`               | `{ data: { id, removed } }` |
//! | GET    | `/api/ai/skill-targets`                    | `{ data: { targets } }` |
//! | GET    | `/api/ai/skill-targets/{agentId}`          | `{ data: { target, skills } }` |
//! | PUT    | `/api/ai/skill-targets/{agentId}/toggle`   | `{ data: { agentId, skillId, enabled } }` |
//! | PUT    | `/api/ai/skill-targets/{agentId}/toggle-all` | `{ data: { agentId, enabled, count } }` |
//!
//! ★ 本面板用到的端点**全部是 `{data}` 包装**（handler 里都是 `Json(json!({ "data": ... }))`），
//!   因此直接走 `crate::services::{api_get, api_post, api_put, api_delete}` 即可。
//!   唯一返回裸 JSON 的是 `GET /api/ai/skills`（`{ "skills": [...] }`，技能选择器的
//!   展示元数据，来自插件 sidecar），本面板不消费它，故未封装。

use crate::services::{api_delete, api_get, api_post, api_put, ApiError};

use super::models::{
    InstallSkillInput, LibraryData, LibrarySkill, MarketData, TargetSkillsData, TargetsData,
    ToggleAllResult,
};

/// URL 段转义（技能 id 可能带 `:`、`.` 等）。
fn seg(value: &str) -> String {
    js_sys::encode_uri_component(value)
        .as_string()
        .unwrap_or_else(|| value.to_string())
}

pub async fn fetch_library() -> Result<LibraryData, ApiError> {
    api_get("/ai/skill-library").await
}

/// 技能市场：公共目录 + 「我装没装」标记。
pub async fn fetch_market() -> Result<MarketData, ApiError> {
    api_get("/ai/skill-market").await
}

pub async fn fetch_targets() -> Result<TargetsData, ApiError> {
    api_get("/ai/skill-targets").await
}

pub async fn fetch_target_skills(agent_id: &str) -> Result<TargetSkillsData, ApiError> {
    api_get(&format!("/ai/skill-targets/{}", seg(agent_id))).await
}

/// 安装 / 重装一条技能。后端返回 201 + 安装后的 `SkillMeta`。
pub async fn install_skill(input: &InstallSkillInput) -> Result<LibrarySkill, ApiError> {
    api_post("/ai/skill-library/install", input).await
}

/// 上传技能：`{ fileName?, content }` → 201 + 安装后的技能。
///
/// 支持两种内容：JSON 技能包（导出格式），或 `# 技能名` 开头的 Markdown。
pub async fn upload_skill(file_name: Option<&str>, content: &str) -> Result<LibrarySkill, ApiError> {
    let body = serde_json::json!({ "fileName": file_name, "content": content });
    api_post("/ai/skill-library/upload", &body).await
}

/// 导出技能：返回 `{ fileName, package }`。
pub async fn export_skill(id: &str) -> Result<serde_json::Value, ApiError> {
    api_get(&format!("/ai/skill-library/{}/export", seg(id))).await
}

/// 删除技能（同时清掉所有智能体对它的开关记录）。
pub async fn remove_skill(id: &str) -> Result<serde_json::Value, ApiError> {
    api_delete(&format!("/ai/skill-library/{}", seg(id))).await
}

/// 单条技能开关。`enabled` 必须是布尔值（后端会校验）。
pub async fn toggle_skill(
    agent_id: &str,
    skill_id: &str,
    enabled: bool,
) -> Result<serde_json::Value, ApiError> {
    let body = serde_json::json!({ "skillId": skill_id, "enabled": enabled });
    api_put(&format!("/ai/skill-targets/{}/toggle", seg(agent_id)), &body).await
}

/// 批量开关该智能体名下的全部技能。
pub async fn toggle_all_skills(agent_id: &str, enabled: bool) -> Result<ToggleAllResult, ApiError> {
    let body = serde_json::json!({ "enabled": enabled });
    api_put(
        &format!("/ai/skill-targets/{}/toggle-all", seg(agent_id)),
        &body,
    )
    .await
}

//! stats 功能域的 API 封装。
//!
//! 后端路由（`apps/server-rs/crates/domain/src/stats.rs`）：
//! - `GET /api/stats/projects/{pid}`         原始流水（本面板不用）
//! - `GET /api/stats/projects/{pid}/summary` 汇总（总字数 / 今日 / 近 7 天 / 最长连续）
//!
//! 成就判定额外读取章节、角色、大纲、伏笔列表，均走项目级 `X-Project-Id`。

use crate::services::{api_get, set_current_project_id, ApiError};

use super::models::{Chapter, Character, Foreshadow, OutlineNode, StatsSummary};

fn scope(project_id: &str) {
    set_current_project_id(Some(project_id.to_string()));
}

/// 最小转义；项目 / 章节 id 均为 UUID，正常不会命中。
fn seg(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('#', "%23")
        .replace(' ', "%20")
}

pub async fn fetch_summary(project_id: &str) -> Result<StatsSummary, ApiError> {
    scope(project_id);
    api_get(&format!(
        "/stats/projects/{}/summary",
        seg(project_id)
    ))
    .await
}

pub async fn fetch_chapters(project_id: &str) -> Result<Vec<Chapter>, ApiError> {
    scope(project_id);
    api_get(&format!("/chapters/projects/{}", seg(project_id))).await
}

pub async fn fetch_characters(project_id: &str) -> Result<Vec<Character>, ApiError> {
    scope(project_id);
    api_get(&format!("/characters/projects/{}", seg(project_id))).await
}

pub async fn fetch_outline(project_id: &str) -> Result<Vec<OutlineNode>, ApiError> {
    scope(project_id);
    api_get(&format!("/outline/projects/{}", seg(project_id))).await
}

pub async fn fetch_foreshadows(project_id: &str) -> Result<Vec<Foreshadow>, ApiError> {
    scope(project_id);
    api_get(&format!("/foreshadows/projects/{}", seg(project_id))).await
}

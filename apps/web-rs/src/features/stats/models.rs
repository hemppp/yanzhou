//! stats 功能域的数据模型。
//!
//! 与 `apps/server-rs/crates/domain/src/stats.rs` 的响应合同一致：
//! - 顶层字段 camelCase；
//! - 时间戳为毫秒；
//! - 可空列一律 `Option<T>`。
//!
//! 成就徽章还需要章节 / 角色 / 大纲 / 伏笔的最小投影，因此这里只声明
//! 面板实际读取的字段，避免把其它功能域的完整模型复制过来。

use serde::Deserialize;

// ---------------------------------------------------------------------------
// 写作统计
// ---------------------------------------------------------------------------

/// `GET /api/stats/projects/:id/summary` 的单日字数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DayWords {
    /// `YYYY-MM-DD`（UTC）。
    pub date: String,
    pub words: i64,
}

/// `GET /api/stats/projects/:id/summary` 的汇总响应。
///
/// 后端没有「当前连续写作天数」字段，只有 `maxStreak`（历史最长连续）。
/// 面板里的当前连续天数由章节 `updatedAt` 在前端派生。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatsSummary {
    pub total_words: i64,
    pub total_days: i64,
    pub today_words: i64,
    pub last7_days: Vec<DayWords>,
    pub last7_days_total: i64,
    pub max_streak: i64,
    pub avg_per_day: i64,
}

// ---------------------------------------------------------------------------
// 章节（只取统计需要字段）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Chapter {
    pub id: String,
    pub title: String,
    pub word_count: i64,
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// 角色 / 大纲 / 伏笔（成就判定用）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Character {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutlineNode {
    pub id: String,
    #[serde(default)]
    pub linked_chapter_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Foreshadow {
    pub id: String,
    pub status: String,
}

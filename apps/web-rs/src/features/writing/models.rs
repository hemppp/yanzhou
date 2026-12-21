//! writing 功能域的数据模型。
//!
//! 与 `apps/server-rs/crates/domain` 的响应合同保持一致：
//! - 顶层字段 camelCase；
//! - 可空列一律 `Option<T>`（数据库 `null` → `None`）；
//! - 时间戳为毫秒。

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 章节
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub word_count: i64,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub pov: Option<String>,
    /// 软删除时间戳；`null` 表示未删除。
    #[serde(default)]
    pub deleted_at: Option<i64>,
    /// 所属卷（`volumes.id`）；`null` = 未分卷。
    #[serde(default)]
    pub volume_id: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl Chapter {
    pub fn status_label(&self) -> &str {
        match self.status.as_deref() {
            Some("draft") | None => "草稿",
            Some("revised") => "已修",
            Some("final") => "定稿",
            Some("archived") => "归档",
            Some(other) => other,
        }
    }
}

// ---------------------------------------------------------------------------
// 卷（章节管理的「卷」层：卷 → 章）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// 大纲
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineNode {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(rename = "type", default)]
    pub node_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// 故事内时间（自由文本，如「第三天 黄昏」）。
    #[serde(default)]
    pub story_time: Option<String>,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub linked_chapter_ids: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl OutlineNode {
    pub fn type_label(&self) -> &str {
        match self.node_type.as_str() {
            "act" => "幕",
            "chapter" => "章",
            "scene" => "场景",
            "beat" => "节拍",
            "note" => "笔记",
            other => other,
        }
    }
}

// ---------------------------------------------------------------------------
// 时间线
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// 关联章节序号（数据库可空）。
    #[serde(default)]
    pub chapter: Option<i64>,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub character_ids: Vec<String>,
    #[serde(rename = "type", default)]
    pub event_type: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl TimelineEvent {
    pub fn type_label(&self) -> &str {
        match self.event_type.as_str() {
            "event" => "事件",
            "foreshadow" => "伏笔",
            "state_change" => "状态变化",
            other => other,
        }
    }
}

// ---------------------------------------------------------------------------
// 笔记
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub linked_chapter_id: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl Note {
    pub fn display_title(&self) -> String {
        match self.title.as_deref().map(str::trim) {
            Some(title) if !title.is_empty() => title.to_string(),
            _ => "未命名笔记".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// 参考书
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceChapter {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceBook {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub chapters: Vec<ReferenceChapter>,
    #[serde(default)]
    pub current_chapter: i64,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// 快照
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    #[serde(default)]
    pub chapter_id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub word_count: i64,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// 通用响应
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub hard: Option<bool>,
    #[serde(default)]
    pub removed: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeResult {
    #[serde(default)]
    pub removed_count: i64,
    #[serde(default)]
    pub removed_ids: Vec<String>,
    #[serde(default)]
    pub events: Vec<TimelineEvent>,
}

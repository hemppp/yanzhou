//! writing 功能域的 API 封装。
//!
//! 所有项目级请求在发出前调用 `set_current_project_id`，由 `services::api`
//! 自动附加 `X-Project-Id` 请求头。

use serde::Serialize;

use crate::services::{api_delete, api_get, api_post, api_put, set_current_project_id, ApiError};

use super::models::{
    Chapter, DedupeResult, DeleteResult, Note, OutlineNode, ReferenceBook, ReferenceChapter,
    Snapshot, TimelineEvent, Volume,
};

fn scope(project_id: &str) {
    set_current_project_id(Some(project_id.to_string()));
}

fn seg(value: &str) -> String {
    // 仅做最小转义；实体 id 均为 UUID，正常不会命中。
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('#', "%23")
        .replace(' ', "%20")
}

// ---------------------------------------------------------------------------
// 章节
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChapterBody {
    pub project_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub order: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pov: Option<String>,
    /// 所属卷；`None` = 未分卷（追加到全书末尾）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateChapterBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pov: Option<String>,
}

pub async fn list_chapters(project_id: &str) -> Result<Vec<Chapter>, ApiError> {
    scope(project_id);
    api_get(&format!("/chapters/projects/{}", seg(project_id))).await
}

pub async fn list_trash(project_id: &str) -> Result<Vec<Chapter>, ApiError> {
    scope(project_id);
    api_get(&format!("/chapters/projects/{}/trash", seg(project_id))).await
}

pub async fn create_chapter(
    project_id: &str,
    body: &CreateChapterBody,
) -> Result<Chapter, ApiError> {
    scope(project_id);
    api_post("/chapters", body).await
}

pub async fn update_chapter(
    project_id: &str,
    id: &str,
    body: &UpdateChapterBody,
) -> Result<Chapter, ApiError> {
    scope(project_id);
    api_put(&format!("/chapters/{}", seg(id)), body).await
}

/// 软删除（移入回收站）。
pub async fn delete_chapter(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/chapters/{}", seg(id))).await
}

/// 彻底删除；后端要求先软删除。
pub async fn hard_delete_chapter(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/chapters/{}?hard=true", seg(id))).await
}

pub async fn restore_chapter(project_id: &str, id: &str) -> Result<Chapter, ApiError> {
    scope(project_id);
    api_post(
        &format!("/chapters/{}/restore", seg(id)),
        &serde_json::json!({}),
    )
    .await
}

pub async fn empty_trash(project_id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/chapters/projects/{}/trash", seg(project_id))).await
}

/// 重排章节。后端路由以 `{id}` 作为存在性校验的起点章节，实际顺序以 `orderedIds` 为准。
pub async fn reorder_chapters(
    project_id: &str,
    anchor_id: &str,
    ordered_ids: Vec<String>,
) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    #[derive(Serialize)]
    struct Body {
        #[serde(rename = "orderedIds")]
        ordered_ids: Vec<String>,
    }
    api_put(
        &format!("/chapters/{}/reorder", seg(anchor_id)),
        &Body { ordered_ids },
    )
    .await
}

/// 把章节移到目标卷（`None` = 未分卷）的末尾；后端会重排整本书的 `order`。
pub async fn move_chapter(
    project_id: &str,
    id: &str,
    volume_id: Option<&str>,
) -> Result<Chapter, ApiError> {
    scope(project_id);
    #[derive(Serialize)]
    struct Body<'a> {
        #[serde(rename = "volumeId")]
        volume_id: Option<&'a str>,
    }
    api_put(
        &format!("/chapters/{}/move", seg(id)),
        &Body { volume_id },
    )
    .await
}

// ---------------------------------------------------------------------------
// 卷（章节管理的「卷」层）
// ---------------------------------------------------------------------------

pub async fn list_volumes(project_id: &str) -> Result<Vec<Volume>, ApiError> {
    scope(project_id);
    api_get(&format!("/volumes/projects/{}", seg(project_id))).await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateVolumeBody {
    pub project_id: String,
    pub title: String,
}

pub async fn create_volume(
    project_id: &str,
    body: &CreateVolumeBody,
) -> Result<Volume, ApiError> {
    scope(project_id);
    api_post("/volumes", body).await
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateVolumeBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

pub async fn update_volume(
    project_id: &str,
    id: &str,
    body: &UpdateVolumeBody,
) -> Result<Volume, ApiError> {
    scope(project_id);
    api_put(&format!("/volumes/{}", seg(id)), body).await
}

/// 删除卷：卷内章节回到「未分卷」（后端自动重排）。
pub async fn delete_volume(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/volumes/{}", seg(id))).await
}

/// 重排卷：后端按 `orderedIds` 重写卷序，并把章节 `order` 按新卷序重排。
pub async fn reorder_volumes(
    project_id: &str,
    anchor_id: &str,
    ordered_ids: Vec<String>,
) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    #[derive(Serialize)]
    struct Body {
        #[serde(rename = "orderedIds")]
        ordered_ids: Vec<String>,
    }
    api_put(
        &format!("/volumes/{}/reorder", seg(anchor_id)),
        &Body { ordered_ids },
    )
    .await
}

// ---------------------------------------------------------------------------
// 大纲
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOutlineBody {
    pub project_id: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_time: Option<String>,
    pub order: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub linked_chapter_ids: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOutlineBody {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub node_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_chapter_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

pub async fn list_outline(project_id: &str) -> Result<Vec<OutlineNode>, ApiError> {
    scope(project_id);
    api_get(&format!("/outline/projects/{}", seg(project_id))).await
}

pub async fn create_outline(
    project_id: &str,
    body: &CreateOutlineBody,
) -> Result<OutlineNode, ApiError> {
    scope(project_id);
    api_post("/outline", body).await
}

pub async fn update_outline(
    project_id: &str,
    id: &str,
    body: &UpdateOutlineBody,
) -> Result<OutlineNode, ApiError> {
    scope(project_id);
    api_put(&format!("/outline/{}", seg(id)), body).await
}

pub async fn delete_outline(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/outline/{}", seg(id))).await
}

// ---------------------------------------------------------------------------
// 时间线
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTimelineBody {
    pub project_id: String,
    pub title: String,
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    pub order: i64,
    pub character_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTimelineBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub event_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 外层 `None` = 不修改；`Some(None)` = 显式清空为 null。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter: Option<Option<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

pub async fn list_timeline(project_id: &str) -> Result<Vec<TimelineEvent>, ApiError> {
    scope(project_id);
    api_get(&format!("/timeline/projects/{}", seg(project_id))).await
}

pub async fn create_timeline(
    project_id: &str,
    body: &CreateTimelineBody,
) -> Result<TimelineEvent, ApiError> {
    scope(project_id);
    api_post("/timeline", body).await
}

pub async fn update_timeline(
    project_id: &str,
    id: &str,
    body: &UpdateTimelineBody,
) -> Result<TimelineEvent, ApiError> {
    scope(project_id);
    api_put(&format!("/timeline/{}", seg(id)), body).await
}

pub async fn delete_timeline(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/timeline/{}", seg(id))).await
}

pub async fn dedupe_timeline(
    project_id: &str,
    threshold: Option<f64>,
) -> Result<DedupeResult, ApiError> {
    scope(project_id);
    #[derive(Serialize)]
    struct Body {
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold: Option<f64>,
    }
    api_post("/timeline/dedupe", &Body { threshold }).await
}

// ---------------------------------------------------------------------------
// 笔记
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteBody {
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub content: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_chapter_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_chapter_id: Option<String>,
}

pub async fn list_notes(project_id: &str) -> Result<Vec<Note>, ApiError> {
    scope(project_id);
    api_get(&format!("/notes/projects/{}", seg(project_id))).await
}

pub async fn create_note(project_id: &str, body: &CreateNoteBody) -> Result<Note, ApiError> {
    scope(project_id);
    api_post("/notes", body).await
}

pub async fn update_note(
    project_id: &str,
    id: &str,
    body: &UpdateNoteBody,
) -> Result<Note, ApiError> {
    scope(project_id);
    api_put(&format!("/notes/{}", seg(id)), body).await
}

pub async fn delete_note(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/notes/{}", seg(id))).await
}

// ---------------------------------------------------------------------------
// 参考书
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateReferenceBody {
    pub project_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub content: String,
    pub chapters: Vec<ReferenceChapter>,
    pub current_chapter: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReferenceBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapters: Option<Vec<ReferenceChapter>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_chapter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

pub async fn list_references(project_id: &str) -> Result<Vec<ReferenceBook>, ApiError> {
    scope(project_id);
    api_get(&format!("/references/projects/{}", seg(project_id))).await
}

pub async fn create_reference(
    project_id: &str,
    body: &CreateReferenceBody,
) -> Result<ReferenceBook, ApiError> {
    scope(project_id);
    api_post("/references", body).await
}

pub async fn update_reference(
    project_id: &str,
    id: &str,
    body: &UpdateReferenceBody,
) -> Result<ReferenceBook, ApiError> {
    scope(project_id);
    api_put(&format!("/references/{}", seg(id)), body).await
}

pub async fn delete_reference(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/references/{}", seg(id))).await
}

// ---------------------------------------------------------------------------
// 快照
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSnapshotBody {
    pub chapter_id: String,
    pub content: String,
    pub word_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub auto: bool,
}

pub async fn list_snapshots(
    project_id: &str,
    chapter_id: &str,
) -> Result<Vec<Snapshot>, ApiError> {
    scope(project_id);
    api_get(&format!("/snapshots/chapters/{}", seg(chapter_id))).await
}

pub async fn create_snapshot(
    project_id: &str,
    body: &CreateSnapshotBody,
) -> Result<Snapshot, ApiError> {
    scope(project_id);
    api_post("/snapshots", body).await
}

pub async fn delete_snapshot(project_id: &str, id: &str) -> Result<DeleteResult, ApiError> {
    scope(project_id);
    api_delete(&format!("/snapshots/{}", seg(id))).await
}

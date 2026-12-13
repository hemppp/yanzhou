//! 砚舟整包导出（对应 React `projectExportService.ts`）。
//!
//! 数据来自各项目级列表接口；这里把它们组装成一份带版本号的 JSON，
//! 供 `.yanzhou.json` 下载。字段布局参考 React 的 `砚舟Package` 类型，
//! 另外补上了任务要求的「事件」与「参考书」两个数组。

use serde::Serialize;
use serde_json::Value;

use crate::features::entities::{characters, earmarks, events, foreshadows, items, locations};
use crate::features::writing::api::{
    list_chapters, list_notes, list_outline, list_references, list_timeline,
};
use crate::features::writing::models::{
    Chapter, Note, OutlineNode, ReferenceBook, ReferenceChapter, TimelineEvent,
};
use crate::models::Project;
use crate::services::{api_get, ApiError};

use super::formats;

/// 整包导出所需的全部项目数据。
///
/// 由导出面板的 `LocalResource` 一次性拉取，既用于展示「章节数 / 实体数」，
/// 也用于两种导出（书稿 / 整包），避免点击时重复请求。
#[derive(Clone)]
pub struct ExportSources {
    pub project: Project,
    pub chapters: Vec<Chapter>,
    pub characters: Vec<characters::Character>,
    pub items: Vec<items::Item>,
    pub locations: Vec<locations::Location>,
    pub events: Vec<events::StoryEvent>,
    pub foreshadows: Vec<foreshadows::Foreshadow>,
    pub earmarks: Vec<earmarks::Earmark>,
    pub outline: Vec<OutlineNode>,
    pub timeline: Vec<TimelineEvent>,
    pub notes: Vec<Note>,
    pub references: Vec<ReferenceBook>,
}

impl ExportSources {
    /// 资料实体总数（角色 / 物品 / 地点 / 事件 / 伏笔 / 书角标记）。
    pub fn entity_count(&self) -> usize {
        self.characters.len()
            + self.items.len()
            + self.locations.len()
            + self.events.len()
            + self.foreshadows.len()
            + self.earmarks.len()
    }

    /// 导出面板上的计数摘要。
    pub fn summary(&self) -> String {
        format!(
            "共 {} 章 · 资料实体 {} 项（角色 {}、物品 {}、地点 {}、事件 {}、伏笔 {}、书角标记 {}）\
             · 大纲 {} / 时间线 {} / 笔记 {} / 参考书 {}",
            self.chapters.len(),
            self.entity_count(),
            self.characters.len(),
            self.items.len(),
            self.locations.len(),
            self.events.len(),
            self.foreshadows.len(),
            self.earmarks.len(),
            self.outline.len(),
            self.timeline.len(),
            self.notes.len(),
            self.references.len(),
        )
    }
}

/// 拉取项目详情与全部列表。任一接口失败即返回错误，由面板展示。
pub async fn load(project_id: &str) -> Result<ExportSources, ApiError> {
    // 项目详情接口不带 X-Project-Id；其余列表接口各自会 scope 到当前项目。
    let project: Project = api_get(&format!("/projects/{project_id}")).await?;
    let chapters = list_chapters(project_id).await?;
    let characters = characters::list(project_id).await?;
    let items = items::list(project_id).await?;
    let locations = locations::list(project_id).await?;
    let events = events::list(project_id).await?;
    let foreshadows = foreshadows::list(project_id).await?;
    let earmarks = earmarks::list(project_id).await?;
    let outline = list_outline(project_id).await?;
    let timeline = list_timeline(project_id).await?;
    let notes = list_notes(project_id).await?;
    let references = list_references(project_id).await?;

    Ok(ExportSources {
        project,
        chapters,
        characters,
        items,
        locations,
        events,
        foreshadows,
        earmarks,
        outline,
        timeline,
        notes,
        references,
    })
}

// ---------------------------------------------------------------------------
// 序列化合同
//
// 全部使用 `skip_serializing_if = "Option::is_none"`，与 React 的
// `JSON.stringify` 丢弃 undefined 的行为保持一致。
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct YanZhouPackage {
    version: &'static str,
    exported_at: i64,
    project: PackageProject,
    chapters: Vec<PackageChapter>,
    characters: Vec<PackageCharacter>,
    items: Vec<PackageItem>,
    locations: Vec<PackageLocation>,
    events: Vec<PackageEvent>,
    foreshadows: Vec<PackageForeshadow>,
    earmarks: Vec<PackageEarmark>,
    outline_nodes: Vec<PackageOutlineNode>,
    timeline_events: Vec<PackageTimelineEvent>,
    notes: Vec<PackageNote>,
    reference_books: Vec<PackageReferenceBook>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageProject {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pen_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_word_count: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageChapter {
    id: String,
    title: String,
    content: String,
    order: i64,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageCharacter {
    id: String,
    name: String,
    aliases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desire: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fear: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    belief: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    weakness: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    personality: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backstory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speech_style: Option<String>,
    states: Vec<Value>,
    relations: Vec<Value>,
    chapters: Vec<Value>,
    tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageItem {
    id: String,
    name: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    item_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    states: Vec<Value>,
    holders: Vec<Value>,
    current_holders: Vec<Value>,
    relations: Vec<Value>,
    chapters: Vec<Value>,
    tags: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageLocation {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    states: Vec<Value>,
    relations: Vec<Value>,
    chapters: Vec<Value>,
    tags: Vec<String>,
}

/// React 的 `砚舟Package` 类型没有事件数组；任务要求补上，因此单列。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageEvent {
    id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    chapter: i64,
    participants: Vec<String>,
    related_items: Vec<String>,
    related_locations: Vec<String>,
    consequences: Vec<String>,
    tags: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageForeshadow {
    id: String,
    description: String,
    #[serde(rename = "type")]
    foreshadow_type: String,
    status: String,
    seed_chapter: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed_text: Option<String>,
    hints: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff_chapter: Option<i64>,
    related_characters: Vec<String>,
    related_items: Vec<String>,
    related_events: Vec<String>,
    earmarks: Vec<String>,
    tags: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageEarmark {
    id: String,
    chapter_id: String,
    #[serde(rename = "type")]
    earmark_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    foreshadow_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    probability: Option<f64>,
    related_characters: Vec<String>,
    related_items: Vec<String>,
    tags: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageOutlineNode {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(rename = "type")]
    node_type: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    order: i64,
    linked_chapter_ids: Vec<String>,
    tags: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageTimelineEvent {
    id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chapter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp: Option<String>,
    order: i64,
    character_ids: Vec<String>,
    #[serde(rename = "type")]
    event_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageNote {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    content: String,
    tags: Vec<String>,
    pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_chapter_id: Option<String>,
}

/// 参考书不在 React `砚舟Package` 类型里，但任务要求纳入整包。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageReferenceBook {
    id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    content: String,
    chapters: Vec<ReferenceChapter>,
    current_chapter: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

// ---------------------------------------------------------------------------
// 组装
// ---------------------------------------------------------------------------

/// 组装并格式化 JSON（2 空格缩进，与 React 版一致）。
pub fn build_package_json(sources: &ExportSources) -> Result<String, String> {
    let project = &sources.project;
    let package = YanZhouPackage {
        version: "1.0",
        exported_at: js_sys::Date::now() as i64,
        project: PackageProject {
            name: project.name.clone(),
            description: project.description.clone(),
            pen_name: project.pen_name.clone(),
            genre: project.genre.clone(),
            target_word_count: project.target_word_count,
        },
        chapters: sources
            .chapters
            .iter()
            .map(|chapter| PackageChapter {
                id: chapter.id.clone(),
                title: chapter.title.clone(),
                content: chapter.content.clone(),
                order: chapter.order,
                status: chapter
                    .status
                    .clone()
                    .unwrap_or_else(|| "draft".to_string()),
                summary: chapter.summary.clone(),
            })
            .collect(),
        characters: sources
            .characters
            .iter()
            .map(|character| PackageCharacter {
                id: character.id.clone(),
                name: character.name.clone(),
                aliases: character.aliases.clone(),
                desire: character.desire.clone(),
                fear: character.fear.clone(),
                belief: character.belief.clone(),
                weakness: character.weakness.clone(),
                appearance: character.appearance.clone(),
                personality: character.personality.clone(),
                backstory: character.backstory.clone(),
                speech_style: character.speech_style.clone(),
                states: character.states.clone(),
                relations: character.relations.clone(),
                chapters: character.chapters.clone(),
                tags: character.tags.clone(),
                color: character.color.clone(),
            })
            .collect(),
        items: sources
            .items
            .iter()
            .map(|item| PackageItem {
                id: item.id.clone(),
                name: item.name.clone(),
                item_type: item.item_type.clone(),
                description: item.description.clone(),
                states: item.states.clone(),
                holders: item.holders.clone(),
                current_holders: item.current_holders.clone(),
                relations: item.relations.clone(),
                chapters: item.chapters.clone(),
                tags: item.tags.clone(),
            })
            .collect(),
        locations: sources
            .locations
            .iter()
            .map(|location| PackageLocation {
                id: location.id.clone(),
                name: location.name.clone(),
                description: location.description.clone(),
                states: location.states.clone(),
                relations: location.relations.clone(),
                chapters: location.chapters.clone(),
                tags: location.tags.clone(),
            })
            .collect(),
        events: sources
            .events
            .iter()
            .map(|event| PackageEvent {
                id: event.id.clone(),
                title: event.title.clone(),
                description: event.description.clone(),
                chapter: event.chapter,
                participants: event.participants.clone(),
                related_items: event.related_items.clone(),
                related_locations: event.related_locations.clone(),
                consequences: event.consequences.clone(),
                tags: event.tags.clone(),
            })
            .collect(),
        foreshadows: sources
            .foreshadows
            .iter()
            .map(|foreshadow| PackageForeshadow {
                id: foreshadow.id.clone(),
                description: foreshadow.description.clone(),
                foreshadow_type: foreshadow.foreshadow_type.clone(),
                status: foreshadow.status.clone(),
                seed_chapter: foreshadow.seed_chapter,
                seed_text: foreshadow.seed_text.clone(),
                hints: foreshadow.hints.clone(),
                payoff_chapter: foreshadow.payoff_chapter,
                related_characters: foreshadow.related_characters.clone(),
                related_items: foreshadow.related_items.clone(),
                related_events: foreshadow.related_events.clone(),
                earmarks: foreshadow.earmarks.clone(),
                tags: foreshadow.tags.clone(),
            })
            .collect(),
        earmarks: sources
            .earmarks
            .iter()
            .map(|earmark| PackageEarmark {
                id: earmark.id.clone(),
                chapter_id: earmark.chapter_id.clone(),
                earmark_type: earmark.earmark_type.clone(),
                foreshadow_id: earmark.foreshadow_id.clone(),
                description: earmark.description.clone(),
                outcome: earmark.outcome.clone(),
                probability: earmark.probability,
                related_characters: earmark.related_characters.clone(),
                related_items: earmark.related_items.clone(),
                tags: earmark.tags.clone(),
            })
            .collect(),
        outline_nodes: sources
            .outline
            .iter()
            .map(|node| PackageOutlineNode {
                id: node.id.clone(),
                parent_id: node.parent_id.clone(),
                node_type: node.node_type.clone(),
                title: node.title.clone(),
                description: node.description.clone(),
                order: node.order,
                linked_chapter_ids: node.linked_chapter_ids.clone(),
                tags: node.tags.clone(),
            })
            .collect(),
        timeline_events: sources
            .timeline
            .iter()
            .map(|event| PackageTimelineEvent {
                id: event.id.clone(),
                title: event.title.clone(),
                description: event.description.clone(),
                chapter: event.chapter,
                timestamp: event.timestamp.clone(),
                order: event.order,
                character_ids: event.character_ids.clone(),
                event_type: event.event_type.clone(),
                color: event.color.clone(),
            })
            .collect(),
        notes: sources
            .notes
            .iter()
            .map(|note| PackageNote {
                id: note.id.clone(),
                title: note.title.clone(),
                content: note.content.clone(),
                tags: note.tags.clone(),
                pinned: note.pinned,
                linked_chapter_id: note.linked_chapter_id.clone(),
            })
            .collect(),
        reference_books: sources
            .references
            .iter()
            .map(|book| PackageReferenceBook {
                id: book.id.clone(),
                title: book.title.clone(),
                author: book.author.clone(),
                content: book.content.clone(),
                chapters: book.chapters.clone(),
                current_chapter: book.current_chapter,
                source: book.source.clone(),
            })
            .collect(),
    };

    serde_json::to_string_pretty(&package)
        .map_err(|error| format!("序列化砚舟包失败：{error}"))
}

/// 组装 JSON 并触发 `.yanzhou.json` 下载，返回文件名与摘要。
pub fn export_package(sources: &ExportSources) -> Result<(String, String), String> {
    let json = build_package_json(sources)?;
    let title = if sources.project.name.trim().is_empty() {
        "未命名项目"
    } else {
        sources.project.name.as_str()
    };
    let filename = format!("{}.yanzhou.json", formats::sanitize_filename(title));
    formats::download(&filename, &json, "application/json");
    Ok((
        filename.clone(),
        format!(
            "已导出整包 {filename}（{} 章，{} 个资料实体，{} 条大纲，{} 条时间线，{} 条笔记，{} 本参考书）",
            sources.chapters.len(),
            sources.entity_count(),
            sources.outline.len(),
            sources.timeline.len(),
            sources.notes.len(),
            sources.references.len(),
        ),
    ))
}

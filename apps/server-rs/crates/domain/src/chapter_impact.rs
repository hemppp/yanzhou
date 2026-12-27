//! 章节清理影响报告（planner / apply / 日志）。
//!
//! 契约：`docs/design/chapter-deletion-impact-contract.md`。
//! 预览与实删必须复用同一个 planner；Impact 不含时间戳，可直接深比较。

use std::collections::{HashMap, HashSet};

use novel_core::{AppError, AppResult};
use novel_db::now_sec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, SqliteConnection};
use uuid::Uuid;

use crate::common;

pub(crate) const MAX_IMPACT_ENTRIES_PER_SECTION: usize = 100;
const DELETE_LOG_RETENTION: i64 = 500;

const DELETE_IMPACT_NOTES: [&str; 4] = [
    "角色、物品、地点实体保留，只清理本章关联；还原章节不会恢复这些关联。",
    "批注、划线、快照、文本标记随章节保留，硬删或清空回收站时删除；笔记解除章节关联；大纲关联、写作统计与 AI 会话保留。",
    "伏笔的播种章节命中会删除整条伏笔；回收章节命中只置空回收章节。",
    "系统积分按流水实时派生，删除本章流水后结余相应变化。",
];

const CONTENT_CLEARED_IMPACT_NOTES: [&str; 3] = [
    "清空正文只清理事件、伏笔、角色出场引用、地点引用与物品章节/流转引用；不删除积分流水、角色状态、关系锚点与物品状态。",
    "角色、物品、地点实体保留，只清理本章关联。",
    "伏笔的播种章节命中会删除整条伏笔；回收章节命中只置空回收章节。",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CleanupMode {
    Delete,
    ContentCleared,
}

impl CleanupMode {
    fn reason(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::ContentCleared => "content_cleared",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ChapterSnapshot {
    pub id: String,
    pub title: String,
    pub order: i64,
    pub word_count: i64,
    pub volume_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChapterImpact {
    pub chapter: ImpactChapter,
    pub word_count_delta: i64,
    pub sections: Vec<ImpactSection>,
    pub summary: ImpactSummary,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImpactChapter {
    pub id: String,
    pub title: String,
    pub order: i64,
    pub word_count: i64,
    pub volume_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImpactSection {
    pub key: String,
    pub label: String,
    pub policy: String,
    pub count: i64,
    pub entries: Vec<ImpactEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImpactEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain_amount: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spend_amount: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gift_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_before: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_after: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImpactSummary {
    pub sections: i64,
    pub records: i64,
    pub entities_affected: i64,
    pub credits_deleted: i64,
    pub items_kept: i64,
}

#[derive(Debug, Clone)]
struct SectionDraft {
    key: &'static str,
    label: &'static str,
    policy: &'static str,
    count: i64,
    entries: Vec<ImpactEntry>,
}

#[derive(Debug, Clone)]
struct CharacterUpdate {
    id: String,
    chapters: Option<String>,
    states: Option<String>,
    relations: Option<String>,
}

#[derive(Debug, Clone)]
struct ItemUpdate {
    id: String,
    chapters: Option<String>,
    holders: Option<String>,
    current_holders: Option<String>,
    states: Option<String>,
}

#[derive(Debug, Clone)]
struct LocationUpdate {
    id: String,
    chapters: Option<String>,
    relations: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ChapterCleanupPlan {
    pub impact: ChapterImpact,
    timeline_event_ids: Vec<String>,
    story_event_ids: Vec<String>,
    credit_ids: Vec<String>,
    foreshadow_seed_ids: Vec<String>,
    foreshadow_payoff_ids: Vec<String>,
    characters: Vec<CharacterUpdate>,
    items: Vec<ItemUpdate>,
    locations: Vec<LocationUpdate>,
}

#[derive(Debug, Clone)]
pub(crate) struct ChapterDeleteLog {
    pub id: String,
    pub chapter_id: String,
    pub chapter_title: String,
    pub chapter_order: i64,
    pub word_count: i64,
    pub reason: String,
    pub impact: ChapterImpact,
    pub created_at: i64,
}

#[derive(Debug, FromRow)]
struct CharacterRow {
    id: String,
    name: String,
    chapters: Option<String>,
    states: Option<String>,
    relations: Option<String>,
}

#[derive(Debug, FromRow)]
struct ItemRow {
    id: String,
    name: String,
    chapters: Option<String>,
    holders: Option<String>,
    states: Option<String>,
}

#[derive(Debug, FromRow)]
struct LocationRow {
    id: String,
    name: String,
    chapters: Option<String>,
    relations: Option<String>,
}

#[derive(Debug, FromRow)]
struct EventRow {
    id: String,
    title: String,
}

#[derive(Debug, FromRow)]
struct ForeshadowRow {
    id: String,
    description: String,
    seed_chapter: i64,
}

#[derive(Debug, FromRow)]
struct CreditRow {
    id: String,
    character_id: Option<String>,
    chapter: i64,
    chapter_id: Option<String>,
    #[sqlx(rename = "type")]
    type_: String,
    amount: f64,
}

#[derive(Debug, FromRow)]
struct ChapterOrderRow {
    id: String,
    #[sqlx(rename = "order")]
    order: i64,
}

#[derive(Debug, Default)]
struct CreditGroup {
    character_id: String,
    count: i64,
    gain_count: i64,
    gain_amount: f64,
    spend_count: i64,
    spend_amount: f64,
    gift_count: i64,
}

fn json_array(raw: &Option<String>) -> Vec<Value> {
    raw.as_deref()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}

fn json_number(value: f64) -> Value {
    if value.is_finite()
        && value.fract() == 0.0
        && value >= i64::MIN as f64
        && value <= i64::MAX as f64
    {
        return Value::from(value as i64);
    }
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn format_amount(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        return format!("{}", value as i64);
    }
    let mut text = format!("{value:.2}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn credit_delta(type_: &str, amount: f64) -> f64 {
    match type_ {
        "gain" => amount,
        "spend" => -amount,
        _ => 0.0,
    }
}

fn integral_i64(value: &Value) -> Option<i64> {
    if let Some(number) = value.as_i64() {
        return Some(number);
    }
    let number = value.as_f64()?;
    if !number.is_finite()
        || number.fract() != 0.0
        || number < i64::MIN as f64
        || number > i64::MAX as f64
    {
        return None;
    }
    Some(number as i64)
}

fn anchor_matches(value: &Value, chapter_id: &str, chapter_order: i64) -> bool {
    if let Some(raw_chapter_id) = value.get("chapterId").and_then(Value::as_str) {
        let trimmed = raw_chapter_id.trim();
        if !trimmed.is_empty() {
            return trimmed == chapter_id;
        }
        return false;
    }
    if value.get("chapterId").is_some() {
        // chapterId 字段存在但不是非空字符串 → 无效锚点，不回退数字 chapter。
        return false;
    }
    value.get("chapter").and_then(integral_i64) == Some(chapter_order)
}

fn chapter_ref_matches(value: &Value, chapter_id: &str, chapter_order: i64) -> bool {
    value.as_str().map(str::trim) == Some(chapter_id)
        || integral_i64(value) == Some(chapter_order)
}

fn state_field(value: &Value) -> String {
    value
        .get("field")
        .or_else(|| value.get("attribute"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("状态")
        .to_string()
}

fn trimmed_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "未命名事件".to_string()
    } else {
        trimmed.to_string()
    }
}

fn foreshadow_name(description: &str) -> String {
    let trimmed = description.trim();
    if trimmed.is_empty() {
        return "（无描述）".to_string();
    }
    let mut chars = trimmed.chars();
    let name: String = chars.by_ref().take(24).collect();
    if chars.next().is_some() {
        format!("{name}…")
    } else {
        name
    }
}

fn join_limited(items: &[String], max: usize) -> String {
    if items.is_empty() {
        return String::new();
    }
    let first = items.iter().take(max).cloned().collect::<Vec<_>>().join("、");
    if items.len() > max {
        format!("{first} 等 {} 条", items.len())
    } else {
        first
    }
}

pub(crate) async fn plan_chapter_cleanup(
    conn: &mut SqliteConnection,
    project_id: &str,
    chapter: &ChapterSnapshot,
    mode: CleanupMode,
) -> AppResult<ChapterCleanupPlan> {
    let chapter_orders: HashMap<String, i64> = sqlx::query_as::<_, ChapterOrderRow>(
        "SELECT id, \"order\" FROM chapters WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|row| (row.id, row.order))
    .collect();

    let character_rows = sqlx::query_as::<_, CharacterRow>(
        "SELECT id, name, chapters, states, relations FROM characters WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    let character_names: HashMap<String, String> = character_rows
        .iter()
        .map(|row| (row.id.clone(), row.name.clone()))
        .collect();

    let mut drafts: Vec<SectionDraft> = Vec::new();
    let mut character_updates = Vec::new();
    let mut item_updates = Vec::new();
    let mut location_updates = Vec::new();

    // 1) 积分（仅删章；清空正文不动积分）。
    let credit_rows = sqlx::query_as::<_, CreditRow>(
        "SELECT id, character_id, chapter, chapter_id, type, amount \
         FROM credit_transactions WHERE project_id = ? ORDER BY rowid ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut balances: HashMap<String, f64> = HashMap::new();
    for row in &credit_rows {
        let key = row
            .character_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("");
        *balances.entry(key.to_string()).or_insert(0.0) +=
            credit_delta(&row.type_, row.amount);
    }
    let mut credit_groups: HashMap<String, CreditGroup> = HashMap::new();
    let mut credit_ids = Vec::new();
    if mode == CleanupMode::Delete {
        for row in &credit_rows {
            let hit = row.chapter_id.as_deref() == Some(chapter.id.as_str())
                || (row.chapter_id.is_none() && row.chapter == chapter.order);
            if !hit {
                continue;
            }
            credit_ids.push(row.id.clone());
            let key = row
                .character_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("")
                .to_string();
            let group = credit_groups.entry(key.clone()).or_default();
            group.character_id = key;
            group.count += 1;
            match row.type_.as_str() {
                "gain" => {
                    group.gain_count += 1;
                    group.gain_amount += row.amount;
                }
                "spend" => {
                    group.spend_count += 1;
                    group.spend_amount += row.amount;
                }
                "gift" => group.gift_count += 1,
                _ => {}
            }
        }
    }
    if !credit_ids.is_empty() {
        let mut entries = Vec::new();
        for group in credit_groups.into_values() {
            let named = !group.character_id.is_empty();
            let name = if !named {
                "未指定角色".to_string()
            } else {
                character_names
                    .get(&group.character_id)
                    .cloned()
                    .unwrap_or_else(|| "未知角色".to_string())
            };
            let before = balances.get(&group.character_id).copied().unwrap_or(0.0);
            let delta = group.spend_amount - group.gain_amount;
            let after = before + delta;
            let mut parts = Vec::new();
            if group.gain_count > 0 {
                parts.push(format!(
                    "获得 {} 笔 +{}",
                    group.gain_count,
                    format_amount(group.gain_amount)
                ));
            }
            if group.spend_count > 0 {
                parts.push(format!(
                    "消耗 {} 笔 -{}",
                    group.spend_count,
                    format_amount(group.spend_amount)
                ));
            }
            if group.gift_count > 0 {
                parts.push(format!("赠予 {} 笔", group.gift_count));
            }
            let mut detail = format!("删除 {} 笔（{}）", group.count, parts.join(" / "));
            detail.push_str(&format!(
                "，结余 {} → {}",
                format_amount(before),
                format_amount(after)
            ));
            entries.push(ImpactEntry {
                id: Some(group.character_id.clone()),
                name,
                detail,
                deleted_count: Some(group.count),
                gain_amount: Some(json_number(group.gain_amount)),
                spend_amount: Some(json_number(group.spend_amount)),
                gift_count: Some(group.gift_count),
                balance_before: Some(json_number(before)),
                balance_after: Some(json_number(after)),
                delta: Some(json_number(delta)),
            });
        }
        entries.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.id.as_deref().unwrap_or("").cmp(b.id.as_deref().unwrap_or("")))
        });
        drafts.push(SectionDraft {
            key: "credits",
            label: "系统积分",
            policy: "delete",
            count: credit_ids.len() as i64,
            entries,
        });
    }

    // 2) 事件（时间线在前、故事事件在后）。
    let timeline_events = sqlx::query_as::<_, EventRow>(
        "SELECT id, title FROM timeline_events \
         WHERE project_id = ? AND chapter = ? ORDER BY id ASC",
    )
    .bind(project_id)
    .bind(chapter.order)
    .fetch_all(&mut *conn)
    .await?;
    let story_events = sqlx::query_as::<_, EventRow>(
        "SELECT id, title FROM story_events \
         WHERE project_id = ? AND chapter = ? ORDER BY id ASC",
    )
    .bind(project_id)
    .bind(chapter.order)
    .fetch_all(&mut *conn)
    .await?;
    let mut event_entries = Vec::new();
    for row in &timeline_events {
        event_entries.push(ImpactEntry {
            id: Some(row.id.clone()),
            name: trimmed_title(&row.title),
            detail: "时间线事件".to_string(),
            ..ImpactEntry::default()
        });
    }
    for row in &story_events {
        event_entries.push(ImpactEntry {
            id: Some(row.id.clone()),
            name: trimmed_title(&row.title),
            detail: "故事事件".to_string(),
            ..ImpactEntry::default()
        });
    }
    if !event_entries.is_empty() {
        drafts.push(SectionDraft {
            key: "events",
            label: "事件",
            policy: "delete",
            count: event_entries.len() as i64,
            entries: event_entries,
        });
    }

    // 3) 伏笔。
    let foreshadows = sqlx::query_as::<_, ForeshadowRow>(
        "SELECT id, description, seed_chapter FROM foreshadows \
         WHERE project_id = ? AND (seed_chapter = ? OR payoff_chapter = ?) \
         ORDER BY id ASC",
    )
    .bind(project_id)
    .bind(chapter.order)
    .bind(chapter.order)
    .fetch_all(&mut *conn)
    .await?;
    let mut foreshadow_entries = Vec::new();
    let mut foreshadow_seed_ids = Vec::new();
    let mut foreshadow_payoff_ids = Vec::new();
    for row in foreshadows {
        let detail = if row.seed_chapter == chapter.order {
            foreshadow_seed_ids.push(row.id.clone());
            "播种章节命中：整条伏笔删除"
        } else {
            foreshadow_payoff_ids.push(row.id.clone());
            "回收章节命中：回收章节置空，伏笔保留"
        };
        foreshadow_entries.push(ImpactEntry {
            id: Some(row.id.clone()),
            name: foreshadow_name(&row.description),
            detail: detail.to_string(),
            ..ImpactEntry::default()
        });
    }
    if !foreshadow_entries.is_empty() {
        drafts.push(SectionDraft {
            key: "foreshadows",
            label: "伏笔",
            policy: "mixed",
            count: foreshadow_entries.len() as i64,
            entries: foreshadow_entries,
        });
    }

    // 4) 角色：出场引用 / 本章状态 / 关系锚点。
    let mut character_entries = Vec::new();
    for row in &character_rows {
        let chapters = json_array(&row.chapters);
        let next_chapters: Vec<Value> = chapters
            .iter()
            .filter(|value| !chapter_ref_matches(value, &chapter.id, chapter.order))
            .cloned()
            .collect();
        let chapter_removed = chapters.len() - next_chapters.len();

        let mut state_fields = Vec::new();
        let next_states = if mode == CleanupMode::Delete {
            let states = json_array(&row.states);
            let filtered: Vec<Value> = states
                .iter()
                .filter(|value| {
                    if anchor_matches(value, &chapter.id, chapter.order) {
                        state_fields.push(state_field(value));
                        false
                    } else {
                        true
                    }
                })
                .cloned()
                .collect();
            filtered
        } else {
            json_array(&row.states)
        };
        let state_removed = state_fields.len();

        let mut relation_labels = Vec::new();
        let next_relations = if mode == CleanupMode::Delete {
            let relations = json_array(&row.relations);
            relations
                .into_iter()
                .map(|value| {
                    if anchor_matches(&value, &chapter.id, chapter.order) {
                        let target = value
                            .get("targetId")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let target_name = character_names
                            .get(target)
                            .cloned()
                            .unwrap_or_else(|| target.to_string());
                        let relation_type = value
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("关系");
                        relation_labels.push(format!("{relation_type} → {target_name}"));
                        let mut object = value.as_object().cloned().unwrap_or_default();
                        object.remove("chapter");
                        object.remove("chapterId");
                        Value::Object(object)
                    } else {
                        value
                    }
                })
                .collect()
        } else {
            json_array(&row.relations)
        };
        let relation_removed = relation_labels.len();

        if chapter_removed == 0 && state_removed == 0 && relation_removed == 0 {
            continue;
        }
        let mut detail_parts = Vec::new();
        if chapter_removed > 0 {
            detail_parts.push(format!("出场引用 -{chapter_removed}"));
        }
        if state_removed > 0 {
            detail_parts.push(format!(
                "状态 -{state_removed}（{}）",
                join_limited(&state_fields, 2)
            ));
        }
        if relation_removed > 0 {
            detail_parts.push(format!(
                "关系锚点 -{relation_removed}（{}）",
                join_limited(&relation_labels, 2)
            ));
        }
        let mut detail = detail_parts.join("；");
        detail.push_str("（保留角色）");
        character_entries.push(ImpactEntry {
            id: Some(row.id.clone()),
            name: row.name.clone(),
            detail,
            ..ImpactEntry::default()
        });
        character_updates.push(CharacterUpdate {
            id: row.id.clone(),
            chapters: (chapter_removed > 0)
                .then(|| serde_json::to_string(&next_chapters).unwrap_or_default()),
            states: (state_removed > 0)
                .then(|| serde_json::to_string(&next_states).unwrap_or_default()),
            relations: (relation_removed > 0)
                .then(|| serde_json::to_string(&next_relations).unwrap_or_default()),
        });
    }
    character_entries.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.id.as_deref().unwrap_or("").cmp(b.id.as_deref().unwrap_or("")))
    });
    if !character_entries.is_empty() {
        drafts.push(SectionDraft {
            key: "characters",
            label: "角色",
            policy: "keep",
            count: character_entries.len() as i64,
            entries: character_entries,
        });
    }

    // 5) 物品：章节引用 / 流转记录 / 状态；物品实体保留。
    let item_rows = sqlx::query_as::<_, ItemRow>(
        "SELECT id, name, chapters, holders, states FROM items WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut item_entries = Vec::new();
    for row in &item_rows {
        let chapters = json_array(&row.chapters);
        let next_chapters: Vec<Value> = chapters
            .iter()
            .filter(|value| !chapter_ref_matches(value, &chapter.id, chapter.order))
            .cloned()
            .collect();
        let chapter_removed = chapters.len() - next_chapters.len();

        let holders = json_array(&row.holders);
        let mut holder_names = Vec::new();
        let next_holders: Vec<Value> = holders
            .iter()
            .filter(|value| {
                if anchor_matches(value, &chapter.id, chapter.order) {
                    if let Some(character_id) =
                        value.get("characterId").and_then(Value::as_str)
                    {
                        holder_names.push(
                            character_names
                                .get(character_id)
                                .cloned()
                                .unwrap_or_else(|| character_id.to_string()),
                        );
                    }
                    false
                } else {
                    true
                }
            })
            .cloned()
            .collect();
        let holder_removed = holders.len() - next_holders.len();

        let mut state_removed = 0usize;
        let next_states = if mode == CleanupMode::Delete {
            let states = json_array(&row.states);
            let filtered: Vec<Value> = states
                .iter()
                .filter(|value| {
                    let hit = anchor_matches(value, &chapter.id, chapter.order);
                    if hit {
                        state_removed += 1;
                    }
                    !hit
                })
                .cloned()
                .collect();
            filtered
        } else {
            json_array(&row.states)
        };

        if chapter_removed == 0 && holder_removed == 0 && state_removed == 0 {
            continue;
        }
        let mut detail_parts = Vec::new();
        if chapter_removed > 0 {
            detail_parts.push(format!("章节引用 -{chapter_removed}"));
        }
        if holder_removed > 0 {
            let names = join_limited(&holder_names, 2);
            if names.is_empty() {
                detail_parts.push(format!("流转记录 -{holder_removed}"));
            } else {
                detail_parts.push(format!("流转记录 -{holder_removed}（{names}）"));
            }
        }
        if state_removed > 0 {
            detail_parts.push(format!("状态 -{state_removed}"));
        }
        let mut detail = detail_parts.join("；");
        detail.push_str("（保留物品）");
        item_entries.push(ImpactEntry {
            id: Some(row.id.clone()),
            name: row.name.clone(),
            detail,
            ..ImpactEntry::default()
        });

        let next_current_holders = holder_removed > 0;
        let current_holders = if next_current_holders {
            Some(
                serde_json::to_string(&common::recompute_current_holders(
                    &next_holders,
                    &chapter_orders,
                ))
                .unwrap_or_default(),
            )
        } else {
            None
        };
        item_updates.push(ItemUpdate {
            id: row.id.clone(),
            chapters: (chapter_removed > 0)
                .then(|| serde_json::to_string(&next_chapters).unwrap_or_default()),
            holders: (holder_removed > 0)
                .then(|| serde_json::to_string(&next_holders).unwrap_or_default()),
            current_holders,
            states: (state_removed > 0)
                .then(|| serde_json::to_string(&next_states).unwrap_or_default()),
        });
    }
    item_entries.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.id.as_deref().unwrap_or("").cmp(b.id.as_deref().unwrap_or("")))
    });
    if !item_entries.is_empty() {
        drafts.push(SectionDraft {
            key: "items",
            label: "物品",
            policy: "keep",
            count: item_entries.len() as i64,
            entries: item_entries,
        });
    }

    // 6) 地点：清理 chapters 引用；删章时同步清关系锚点，保留关系与实体。
    let location_rows = sqlx::query_as::<_, LocationRow>(
        "SELECT id, name, chapters, relations FROM locations \
         WHERE project_id = ? ORDER BY name ASC, id ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;
    let location_names: HashMap<String, String> = location_rows
        .iter()
        .map(|row| (row.id.clone(), row.name.clone()))
        .collect();
    let mut location_entries = Vec::new();
    for row in &location_rows {
        let chapters = json_array(&row.chapters);
        let next_chapters: Vec<Value> = chapters
            .iter()
            .filter(|value| !chapter_ref_matches(value, &chapter.id, chapter.order))
            .cloned()
            .collect();
        let chapter_removed = chapters.len() - next_chapters.len();

        let mut relation_labels = Vec::new();
        let next_relations = if mode == CleanupMode::Delete {
            json_array(&row.relations)
                .into_iter()
                .map(|value| {
                    if anchor_matches(&value, &chapter.id, chapter.order) {
                        let target_id = value
                            .get("targetId")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let target_kind = value
                            .get("targetKind")
                            .and_then(Value::as_str)
                            .unwrap_or("location");
                        let target_name = if target_kind == "character" {
                            character_names
                                .get(target_id)
                                .cloned()
                                .or_else(|| location_names.get(target_id).cloned())
                        } else {
                            location_names
                                .get(target_id)
                                .cloned()
                                .or_else(|| character_names.get(target_id).cloned())
                        }
                        .unwrap_or_else(|| target_id.to_string());
                        let relation_type = value
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("关系");
                        relation_labels.push(format!("{relation_type} → {target_name}"));
                        let mut object = value.as_object().cloned().unwrap_or_default();
                        object.remove("chapter");
                        object.remove("chapterId");
                        Value::Object(object)
                    } else {
                        value
                    }
                })
                .collect()
        } else {
            json_array(&row.relations)
        };
        let relation_removed = relation_labels.len();
        if chapter_removed == 0 && relation_removed == 0 {
            continue;
        }
        let mut detail_parts = Vec::new();
        if chapter_removed > 0 {
            detail_parts.push(format!("章节引用 -{chapter_removed}"));
        }
        if relation_removed > 0 {
            detail_parts.push(format!(
                "关系锚点 -{relation_removed}（{}）",
                join_limited(&relation_labels, 2)
            ));
        }
        let mut detail = detail_parts.join("；");
        detail.push_str("（保留地点）");
        location_entries.push(ImpactEntry {
            id: Some(row.id.clone()),
            name: row.name.clone(),
            detail,
            ..ImpactEntry::default()
        });
        location_updates.push(LocationUpdate {
            id: row.id.clone(),
            chapters: (chapter_removed > 0)
                .then(|| serde_json::to_string(&next_chapters).unwrap_or_default()),
            relations: (relation_removed > 0)
                .then(|| serde_json::to_string(&next_relations).unwrap_or_default()),
        });
    }

    if !location_entries.is_empty() {
        drafts.push(SectionDraft {
            key: "locations",
            label: "地点",
            policy: "keep",
            count: location_entries.len() as i64,
            entries: location_entries,
        });
    }

    let sections_count = drafts.len() as i64;
    let records = drafts.iter().map(|draft| draft.count).sum();
    let credits_deleted = drafts
        .iter()
        .find(|draft| draft.key == "credits")
        .map(|draft| draft.count)
        .unwrap_or(0);
    let items_kept = drafts
        .iter()
        .find(|draft| draft.key == "items")
        .map(|draft| draft.count)
        .unwrap_or(0);
    let mut affected: HashSet<String> = HashSet::new();
    for draft in &drafts {
        for entry in &draft.entries {
            if let Some(id) = entry.id.as_deref().filter(|id| !id.is_empty()) {
                affected.insert(id.to_string());
            }
        }
    }
    let summary = ImpactSummary {
        sections: sections_count,
        records,
        entities_affected: affected.len() as i64,
        credits_deleted,
        items_kept,
    };

    let sections = drafts
        .into_iter()
        .map(|draft| {
            let truncated = draft.entries.len() > MAX_IMPACT_ENTRIES_PER_SECTION;
            let entries = draft
                .entries
                .into_iter()
                .take(MAX_IMPACT_ENTRIES_PER_SECTION)
                .collect();
            ImpactSection {
                key: draft.key.to_string(),
                label: draft.label.to_string(),
                policy: draft.policy.to_string(),
                count: draft.count,
                entries,
                truncated: truncated.then_some(true),
            }
        })
        .collect();

    Ok(ChapterCleanupPlan {
        impact: ChapterImpact {
            chapter: ImpactChapter {
                id: chapter.id.clone(),
                title: chapter.title.clone(),
                order: chapter.order,
                word_count: chapter.word_count,
                volume_id: chapter.volume_id.clone(),
            },
            word_count_delta: -chapter.word_count,
            sections,
            summary,
            notes: {
                let notes: &[&str] = match mode {
                    CleanupMode::Delete => &DELETE_IMPACT_NOTES,
                    CleanupMode::ContentCleared => &CONTENT_CLEARED_IMPACT_NOTES,
                };
                notes.iter().map(|note| note.to_string()).collect()
            },
        },
        timeline_event_ids: timeline_events.into_iter().map(|row| row.id).collect(),
        story_event_ids: story_events.into_iter().map(|row| row.id).collect(),
        credit_ids,
        foreshadow_seed_ids,
        foreshadow_payoff_ids,
        characters: character_updates,
        items: item_updates,
        locations: location_updates,
    })
}

pub(crate) async fn apply_chapter_cleanup(
    conn: &mut SqliteConnection,
    plan: &ChapterCleanupPlan,
) -> AppResult<()> {
    let now = now_sec();
    for id in &plan.timeline_event_ids {
        sqlx::query("DELETE FROM timeline_events WHERE id = ?")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    for id in &plan.story_event_ids {
        sqlx::query("DELETE FROM story_events WHERE id = ?")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    for id in &plan.credit_ids {
        sqlx::query("DELETE FROM credit_transactions WHERE id = ?")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    for id in &plan.foreshadow_seed_ids {
        sqlx::query("DELETE FROM foreshadows WHERE id = ?")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    for id in &plan.foreshadow_payoff_ids {
        sqlx::query(
            "UPDATE foreshadows SET payoff_chapter = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    }
    for update in &plan.characters {
        sqlx::query(
            "UPDATE characters SET chapters = COALESCE(?, chapters), \
             states = COALESCE(?, states), relations = COALESCE(?, relations), \
             updated_at = ? WHERE id = ?",
        )
        .bind(&update.chapters)
        .bind(&update.states)
        .bind(&update.relations)
        .bind(now)
        .bind(&update.id)
        .execute(&mut *conn)
        .await?;
    }
    for update in &plan.items {
        sqlx::query(
            "UPDATE items SET chapters = COALESCE(?, chapters), \
             holders = COALESCE(?, holders), \
             current_holders = COALESCE(?, current_holders), \
             states = COALESCE(?, states), updated_at = ? WHERE id = ?",
        )
        .bind(&update.chapters)
        .bind(&update.holders)
        .bind(&update.current_holders)
        .bind(&update.states)
        .bind(now)
        .bind(&update.id)
        .execute(&mut *conn)
        .await?;
    }
    for update in &plan.locations {
        sqlx::query(
            "UPDATE locations SET chapters = COALESCE(?, chapters), \
             relations = COALESCE(?, relations), updated_at = ? WHERE id = ?",
        )
        .bind(&update.chapters)
        .bind(&update.relations)
        .bind(now)
        .bind(&update.id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

pub(crate) async fn insert_delete_log(
    conn: &mut SqliteConnection,
    project_id: &str,
    chapter: &ChapterSnapshot,
    mode: CleanupMode,
    impact: &ChapterImpact,
) -> AppResult<String> {
    let id = Uuid::new_v4().to_string();
    let now = now_sec();
    let impact_json = serde_json::to_string(impact)?;
    sqlx::query(
        "INSERT INTO chapter_delete_logs \
         (id, project_id, chapter_id, chapter_title, chapter_order, word_count, reason, impact, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(project_id)
    .bind(&chapter.id)
    .bind(&chapter.title)
    .bind(chapter.order)
    .bind(chapter.word_count)
    .bind(mode.reason())
    .bind(impact_json)
    .bind(now)
    .execute(&mut *conn)
    .await?;

    sqlx::query(
        "DELETE FROM chapter_delete_logs WHERE project_id = ? AND id NOT IN (\
           SELECT id FROM chapter_delete_logs WHERE project_id = ? \
           ORDER BY created_at DESC, rowid DESC LIMIT ?\
         )",
    )
    .bind(project_id)
    .bind(project_id)
    .bind(DELETE_LOG_RETENTION)
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

#[derive(Debug, FromRow)]
struct DeleteLogRow {
    id: String,
    chapter_id: String,
    chapter_title: String,
    chapter_order: i64,
    word_count: i64,
    reason: String,
    impact: String,
    created_at: i64,
}

pub(crate) async fn latest_delete_log(
    conn: &mut SqliteConnection,
    project_id: &str,
    chapter_id: &str,
) -> AppResult<Option<ChapterDeleteLog>> {
    let row = sqlx::query_as::<_, DeleteLogRow>(
        "SELECT id, chapter_id, chapter_title, chapter_order, word_count, reason, impact, created_at \
         FROM chapter_delete_logs WHERE project_id = ? AND chapter_id = ? \
         ORDER BY created_at DESC, rowid DESC LIMIT 1",
    )
    .bind(project_id)
    .bind(chapter_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let impact = serde_json::from_str::<ChapterImpact>(&row.impact)
        .map_err(|err| AppError::internal(format!("删除报告 JSON 损坏: {err}")))?;
    Ok(Some(ChapterDeleteLog {
        id: row.id,
        chapter_id: row.chapter_id,
        chapter_title: row.chapter_title,
        chapter_order: row.chapter_order,
        word_count: row.word_count,
        reason: row.reason,
        impact,
        created_at: row.created_at,
    }))
}

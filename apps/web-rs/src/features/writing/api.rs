//! writing 功能域的 API 封装。
//!
//! 所有项目级请求在发出前调用 `set_current_project_id`，由 `services::api`
//! 自动附加 `X-Project-Id` 请求头。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::services::{
    api_delete, api_get, api_get_fresh, api_post, api_put, set_current_project_id, ApiError,
};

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

/// `PUT /api/chapters/{id}` 的完整结果：章节 + 清空正文联动清理的影响（若有）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateChapterResult {
    pub chapter: Chapter,
    /// 正文从有字变为近乎空、触发联动清理时返回；只含本次真正清理的类别。
    pub impact: Option<DeleteImpact>,
}

/// 更新章节并取回顶层 `impact`（清空正文联动清理时用于轻提示，避免用户觉得数据凭空少了）。
pub async fn update_chapter_with_impact(
    project_id: &str,
    id: &str,
    body: &UpdateChapterBody,
) -> Result<UpdateChapterResult, ApiError> {
    scope(project_id);
    let raw = crate::services::api_put_full(&format!("/chapters/{}", seg(id)), body).await?;
    let data = raw.get("data").cloned().ok_or_else(|| ApiError {
        status: 500,
        code: "INVALID_RESPONSE".into(),
        message: "更新章节响应缺少 data".into(),
    })?;
    let chapter: Chapter = serde_json::from_value(data).map_err(|err| ApiError {
        status: 500,
        code: "INVALID_RESPONSE".into(),
        message: format!("更新章节响应格式不正确: {err}"),
    })?;
    let impact = raw.get("impact").and_then(parse_delete_impact);
    Ok(UpdateChapterResult { chapter, impact })
}

/// 软删除（移入回收站）的响应。
///
/// 契约：`data` 在原有 `success/hard` 之外增加 `impact`（与删除影响预览同一结构）、
/// `logId`、`alreadyDeleted`（幂等重复删除时为 true，返回旧报告）、`reportSource`
///（`computed` 实时计算 / `saved` 读取日志）。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterDeleteResult {
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub hard: Option<bool>,
    #[serde(default)]
    pub impact: Option<DeleteImpact>,
    #[serde(default)]
    pub log_id: Option<String>,
    #[serde(default)]
    pub already_deleted: Option<bool>,
    #[serde(default)]
    pub report_source: Option<String>,
}

/// 软删除（移入回收站）；级联清理关联数据并返回删除影响报告。
pub async fn delete_chapter(project_id: &str, id: &str) -> Result<ChapterDeleteResult, ApiError> {
    scope(project_id);
    let value: Value = api_delete(&format!("/chapters/{}", seg(id))).await?;
    Ok(parse_chapter_delete_result(value))
}

/// 彻底删除；后端要求先软删除，且不会重复级联（返回软删时保存的报告）。
pub async fn hard_delete_chapter(
    project_id: &str,
    id: &str,
) -> Result<ChapterDeleteResult, ApiError> {
    scope(project_id);
    let value: Value = api_delete(&format!("/chapters/{}?hard=true", seg(id))).await?;
    Ok(parse_chapter_delete_result(value))
}

/// 还原章节的响应：章节字段平铺，另带 `cascadeRestored` 与 `deleteLogId`。
///
/// 兼容两种形状：字段平铺（契约口径）或 `{ chapter, cascadeRestored, deleteLogId }` 包装。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RestoreChapterResult {
    pub chapter: Chapter,
    /// 是否恢复了删除时清理的关联数据（契约固定为 `false`）。
    pub cascade_restored: Option<bool>,
    /// 软删时保存的删除报告 id（若有）。
    pub delete_log_id: Option<String>,
}

pub async fn restore_chapter(
    project_id: &str,
    id: &str,
) -> Result<RestoreChapterResult, ApiError> {
    scope(project_id);
    let value: Value = api_post(
        &format!("/chapters/{}/restore", seg(id)),
        &serde_json::json!({}),
    )
    .await?;
    let chapter_source = value
        .get("chapter")
        .filter(|inner| inner.is_object())
        .cloned()
        .unwrap_or_else(|| value.clone());
    let chapter: Chapter = serde_json::from_value(chapter_source).map_err(|err| ApiError {
        status: 500,
        code: "INVALID_RESPONSE".into(),
        message: format!("还原响应格式不正确: {err}"),
    })?;
    Ok(RestoreChapterResult {
        chapter,
        cascade_restored: value.get("cascadeRestored").and_then(Value::as_bool),
        delete_log_id: value
            .get("deleteLogId")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

// ---------------------------------------------------------------------------
// 章节删除影响（预览 / 删除报告）
// ---------------------------------------------------------------------------

/// 积分金额展示：整数不带小数点，非整数最多 2 位小数（与积分页一致）。
pub fn format_credit_amount(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 {
        format!("{}", value.round() as i64)
    } else {
        let text = format!("{value:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// 带符号金额：正数前缀 `+`，负数保留 `-`，0 为 `0`。
pub fn format_signed_amount(value: f64) -> String {
    if value > 0.0 {
        format!("+{}", format_credit_amount(value))
    } else {
        format_credit_amount(value)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteImpactChapter {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub word_count: i64,
    #[serde(default)]
    pub volume_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteImpactEntry {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub detail: String,
    // ---- credits section 的扩展字段（其它 section 为 None） ----
    #[serde(default)]
    pub deleted_count: Option<i64>,
    #[serde(default)]
    pub gain_amount: Option<f64>,
    #[serde(default)]
    pub spend_amount: Option<f64>,
    #[serde(default)]
    pub gift_count: Option<i64>,
    #[serde(default)]
    pub balance_before: Option<f64>,
    #[serde(default)]
    pub balance_after: Option<f64>,
    #[serde(default)]
    pub delta: Option<f64>,
}

impl DeleteImpactEntry {
    /// 条目展示文案：`{name} · {detail}`（缺哪项就只显示另一项）。
    pub fn display_line(&self) -> String {
        let name = self.name.trim();
        let detail = self.detail.trim();
        match (name.is_empty(), detail.is_empty()) {
            (true, _) => detail.to_string(),
            (_, true) => name.to_string(),
            _ => format!("{name} · {detail}"),
        }
    }

    /// credits 条目的结余变化：`结余 120 → 90（-30）`。
    pub fn balance_line(&self) -> Option<String> {
        let before = self.balance_before?;
        let after = self.balance_after?;
        let mut line = format!(
            "结余 {} → {}",
            format_credit_amount(before),
            format_credit_amount(after)
        );
        if let Some(delta) = self.delta {
            line.push_str(&format!("（{}）", format_signed_amount(delta)));
        }
        Some(line)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteImpactSection {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub label: String,
    /// 处理策略：`delete`（删除）/ `keep`（保留实体）/ `mixed`（部分删除）。
    #[serde(default)]
    pub policy: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub entries: Vec<DeleteImpactEntry>,
    /// 条目超过 100 条被截断时为 true（`count` 仍是真实总数）。
    #[serde(default)]
    pub truncated: Option<bool>,
}

impl DeleteImpactSection {
    /// 中文分组名：优先后端 `label`，缺失时按 `key` 兜底。
    pub fn display_label(&self) -> String {
        let label = self.label.trim();
        if !label.is_empty() {
            return label.to_string();
        }
        match self.key.trim() {
            "events" | "timeline" | "story_events" => "事件",
            "characters" => "角色",
            "items" => "物品",
            "locations" => "地点",
            "credits" => "系统积分",
            "foreshadows" => "伏笔",
            "annotations" => "批注",
            "snapshots" => "快照",
            other => other,
        }
        .to_string()
    }

    /// 策略中文标签（`None` 表示不显示徽标）。
    pub fn policy_label(&self) -> Option<&'static str> {
        match self.policy.trim().to_ascii_lowercase().as_str() {
            "keep" => Some("保留"),
            "delete" => Some("删除"),
            "mixed" => Some("部分删除"),
            "clear" => Some("清空"),
            "update" => Some("更新"),
            _ => None,
        }
    }

    /// 策略徽标的样式类（石青 = 保留，朱砂弱底 = 删除，中性 = 部分删除）。
    pub fn policy_class(&self) -> &'static str {
        match self.policy.trim().to_ascii_lowercase().as_str() {
            "keep" => "yz-del-impact-policy is-keep",
            "delete" => "yz-del-impact-policy is-delete",
            "mixed" => "yz-del-impact-policy is-mixed",
            _ => "yz-del-impact-policy",
        }
    }

    /// 有效条目数：优先后端 `count`，缺失时退回 `entries.len()`。
    pub fn effective_count(&self) -> usize {
        if self.count > 0 {
            self.count as usize
        } else {
            self.entries.len()
        }
    }

    /// 是否值得展示（0 项且无条目时前端省略该分组）。
    pub fn has_content(&self) -> bool {
        self.effective_count() > 0 || !self.entries.is_empty()
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated == Some(true)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteImpactSummary {
    #[serde(default)]
    pub sections: i64,
    #[serde(default)]
    pub records: i64,
    #[serde(default)]
    pub entities_affected: i64,
    #[serde(default)]
    pub credits_deleted: i64,
    #[serde(default)]
    pub items_kept: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteImpact {
    #[serde(default)]
    pub chapter: Option<DeleteImpactChapter>,
    #[serde(default)]
    pub word_count_delta: i64,
    #[serde(default)]
    pub sections: Vec<DeleteImpactSection>,
    #[serde(default)]
    pub summary: DeleteImpactSummary,
    /// 固定中文说明（顺序固定，由后端常量提供）；弹窗 / 报告底部渲染。
    #[serde(default)]
    pub notes: Vec<String>,
}

/// `GET /api/chapters/{id}/delete-impact` 的响应包装。
///
/// `impact` 本身不含时间戳与来源标记，保证预览与实删可深比较相等。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeleteImpactResponse {
    pub impact: DeleteImpact,
    pub already_deleted: bool,
    pub log_id: Option<String>,
    /// `computed`（实时计算）| `saved`（读取已保存的删除日志）。
    pub report_source: String,
}

/// `GET /api/chapters/{id}/delete-log` 的响应（最近一次清理报告）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeleteLogResponse {
    pub log_id: String,
    pub chapter_id: String,
    pub chapter_title: String,
    pub chapter_order: i64,
    pub word_count: i64,
    /// `delete`（软删 / 硬删）| `content_cleared`（清空正文联动）。
    pub reason: String,
    /// 毫秒时间戳。
    pub created_at: i64,
    pub already_deleted: bool,
    pub report_source: String,
    pub impact: DeleteImpact,
}

/// 宽松解析删除影响：兼容直接 Impact 对象、`{ impact, ... }` 包装，
/// 以及删除报告 `{ id, impact, createdAt }`。
pub fn parse_delete_impact(value: &Value) -> Option<DeleteImpact> {
    let obj = value.as_object()?;
    let inner = obj
        .get("impact")
        .filter(|candidate| candidate.is_object())
        .unwrap_or(value);
    if !inner.is_object() {
        return None;
    }
    let looks_like_impact = ["sections", "chapter", "summary", "wordCountDelta"]
        .iter()
        .any(|key| inner.get(*key).is_some());
    if !looks_like_impact {
        return None;
    }
    serde_json::from_value(inner.clone()).ok()
}

pub fn parse_delete_impact_response(value: &Value) -> Option<DeleteImpactResponse> {
    let obj = value.as_object()?;
    let impact = parse_delete_impact(value)?;
    let wrapped = obj.get("impact").is_some();
    Some(DeleteImpactResponse {
        impact,
        already_deleted: if wrapped {
            obj.get("alreadyDeleted").and_then(Value::as_bool).unwrap_or(false)
        } else {
            false
        },
        log_id: if wrapped {
            obj.get("logId").and_then(Value::as_str).map(str::to_string)
        } else {
            None
        },
        report_source: if wrapped {
            obj.get("reportSource")
                .and_then(Value::as_str)
                .unwrap_or("computed")
                .to_string()
        } else {
            "computed".to_string()
        },
    })
}

pub fn parse_delete_log_response(value: &Value) -> Option<DeleteLogResponse> {
    let obj = value.as_object()?;
    let impact = parse_delete_impact(value)?;
    Some(DeleteLogResponse {
        log_id: obj
            .get("logId")
            .or_else(|| obj.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        chapter_id: obj
            .get("chapterId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        chapter_title: obj
            .get("chapterTitle")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        chapter_order: obj.get("chapterOrder").and_then(Value::as_i64).unwrap_or(0),
        word_count: obj.get("wordCount").and_then(Value::as_i64).unwrap_or(0),
        reason: obj
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("delete")
            .to_string(),
        created_at: obj.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
        already_deleted: obj
            .get("alreadyDeleted")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        report_source: obj
            .get("reportSource")
            .and_then(Value::as_str)
            .unwrap_or("saved")
            .to_string(),
        impact,
    })
}

fn parse_chapter_delete_result(value: Value) -> ChapterDeleteResult {
    let already = value.get("alreadyDeleted").and_then(Value::as_bool);
    let log_id = value
        .get("logId")
        .or_else(|| value.get("deleteLogId"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let report_source = value
        .get("reportSource")
        .and_then(Value::as_str)
        .map(str::to_string);
    let impact = value.get("impact").and_then(parse_delete_impact);
    let mut result: ChapterDeleteResult = serde_json::from_value(value).unwrap_or_default();
    if result.impact.is_none() {
        result.impact = impact;
    }
    if result.log_id.is_none() {
        result.log_id = log_id;
    }
    if result.already_deleted.is_none() {
        result.already_deleted = already;
    }
    if result.report_source.is_none() {
        result.report_source = report_source;
    }
    result
}

/// `GET /api/chapters/{id}/delete-impact`：删除前只读预览。
///
/// 实时数据，**绕过 GET 缓存**；回收站章节返回已保存报告（`reportSource: "saved"`）
/// 或按当前数据计算（`reportSource: "computed"`），两种都标 `alreadyDeleted: true`。
pub async fn get_delete_impact(
    project_id: &str,
    id: &str,
) -> Result<DeleteImpactResponse, ApiError> {
    scope(project_id);
    let value: Value = api_get_fresh(&format!("/chapters/{}/delete-impact", seg(id))).await?;
    parse_delete_impact_response(&value).ok_or_else(|| ApiError {
        status: 500,
        code: "INVALID_RESPONSE".into(),
        message: "删除影响响应格式不正确".into(),
    })
}

/// `GET /api/chapters/{id}/delete-log`：该章节最近一次删除报告。
///
/// 不要求章节行仍存在（硬删 / 清空回收站后仍可读）；无日志（404）→ `Ok(None)`。
/// 绕过 GET 缓存，避免刚删除后读到旧报告。
pub async fn get_delete_log(
    project_id: &str,
    id: &str,
) -> Result<Option<DeleteLogResponse>, ApiError> {
    scope(project_id);
    match api_get_fresh::<Value>(&format!("/chapters/{}/delete-log", seg(id))).await {
        Ok(value) => parse_delete_log_response(&value).map(Some).ok_or_else(|| ApiError {
            status: 500,
            code: "INVALID_RESPONSE".into(),
            message: "删除报告响应格式不正确".into(),
        }),
        Err(err) if err.status == 404 => Ok(None),
        Err(err) => Err(err),
    }
}

/// 章节列表变化后派发 `nm:chapters-changed`，让角色 / 物品 / 积分面板重新解析章节标题。
pub fn notify_chapters_changed() {
    crate::features::editor::dispatch_custom_event("nm:chapters-changed", &wasm_bindgen::JsValue::NULL);
}

// ---------------------------------------------------------------------------
// 章节标题解析（chapterId 优先，兼容旧数字 chapter）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct ChapterRef {
    pub order: i64,
    pub title: String,
}

/// 活跃章节索引：`chapterId → (order, title)`。
///
/// 只收活跃章节：已删除 / 找不到的章节查不到，调用方据此**不显示徽标**，
/// 避免还原重排后把旧序号显示成别的章节。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChapterTitleIndex {
    by_id: HashMap<String, ChapterRef>,
}

impl ChapterTitleIndex {
    pub fn from_chapters(chapters: &[Chapter]) -> Self {
        let mut by_id = HashMap::new();
        for chapter in chapters {
            let id = chapter.id.trim();
            if id.is_empty() {
                continue;
            }
            by_id.entry(id.to_string()).or_insert_with(|| ChapterRef {
                order: chapter.order,
                title: chapter.title.trim().to_string(),
            });
        }
        Self { by_id }
    }

    /// 解析后的章序：`chapterId` 命中活跃章节才返回；仅当 `chapterId` 缺失时
    /// 才回退旧数字 `chapter`（> 0）。`chapterId` 指向已删章节时返回 `None`。
    pub fn resolved_order(&self, chapter_id: Option<&str>, legacy_number: Option<i64>) -> Option<i64> {
        match clean_chapter_id(chapter_id) {
            Some(id) => self.by_id.get(id).map(|chapter| chapter.order),
            None => legacy_number.filter(|order| *order > 0),
        }
    }

    /// 章节徽标：命中 `chapterId` → 章节标题（标题为空用「第 N 章」）；无 `chapterId`
    /// 时兼容旧数字 → 「第 N 章」；已删 / 找不到 → `None`（不显示徽标）。
    pub fn badge(&self, chapter_id: Option<&str>, legacy_number: Option<i64>) -> Option<String> {
        match clean_chapter_id(chapter_id) {
            Some(id) => self
                .by_id
                .get(id)
                .map(|chapter| chapter_badge(chapter.order, &chapter.title)),
            None => legacy_number
                .filter(|order| *order > 0)
                .map(|order| format!("第 {order} 章")),
        }
    }
}

fn clean_chapter_id(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|id| !id.is_empty())
}

/// 章节徽标文案：有标题显示标题，空标题退回「第 N 章」。
pub fn chapter_badge(order: i64, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        format!("第 {order} 章")
    } else {
        title.to_string()
    }
}

/// 下拉选项文案：`{title}（第 {order} 章）`；空标题用「第 {order} 章」。
pub fn chapter_option_label(order: i64, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        format!("第 {order} 章")
    } else {
        format!("{title}（第 {order} 章）")
    }
}

/// 宽松解析旧数字章节号（数字 / 字符串）。
pub fn value_chapter_number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.round() as i64)),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// 从 JSON 对象里同时取 `chapterId` 与旧 `chapter`。
pub fn chapter_ref_from_object(
    obj: &serde_json::Map<String, Value>,
) -> (Option<String>, Option<i64>) {
    let chapter_id = obj
        .get("chapterId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let legacy = obj.get("chapter").and_then(value_chapter_number);
    (chapter_id, legacy)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chapter(id: &str, order: i64, title: &str) -> Chapter {
        Chapter {
            id: id.to_string(),
            order,
            title: title.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn title_index_prefers_chapter_id_and_hides_missing() {
        let index = ChapterTitleIndex::from_chapters(&[
            chapter("c1", 1, "初入山门"),
            chapter("c3", 3, "雨夜收徒"),
        ]);
        // chapterId 命中：显示章节标题（契约示例「第五章 夜雨」即标题本身）。
        assert_eq!(index.badge(Some("c3"), Some(99)).as_deref(), Some("雨夜收徒"));
        // chapterId 指向已删 / 不存在的章节：即使带旧数字也不显示徽标（不显示错章）。
        assert_eq!(index.badge(Some("gone"), Some(5)), None);
        // 没有 chapterId：兼容旧数字 chapter。
        assert_eq!(index.badge(None, Some(2)).as_deref(), Some("第 2 章"));
        assert_eq!(index.badge(Some("  "), Some(2)).as_deref(), Some("第 2 章"));
        assert_eq!(index.badge(None, Some(0)), None);
        assert_eq!(index.badge(None, None), None);
        // 排序用章序：chapterId 命中取当前 order；已删返回 None。
        assert_eq!(index.resolved_order(Some("c1"), Some(9)), Some(1));
        assert_eq!(index.resolved_order(Some("gone"), Some(9)), None);
        assert_eq!(index.resolved_order(None, Some(4)), Some(4));
    }

    #[test]
    fn title_index_badge_without_title_shows_order_only() {
        let index = ChapterTitleIndex::from_chapters(&[chapter("c2", 2, "   ")]);
        assert_eq!(index.badge(Some("c2"), None).as_deref(), Some("第 2 章"));
        assert_eq!(chapter_badge(7, "  "), "第 7 章");
        assert_eq!(chapter_badge(7, "归来"), "归来");
        assert_eq!(chapter_option_label(7, "  "), "第 7 章");
        assert_eq!(chapter_option_label(7, "归来"), "归来（第 7 章）");
    }

    #[test]
    fn delete_impact_parses_contract_shape_and_wrappers() {
        let direct = json!({
            "chapter": { "id": "c1", "title": "雨夜收徒", "order": 3, "wordCount": 3200, "volumeId": "v1" },
            "wordCountDelta": -3200,
            "sections": [
                {
                    "key": "credits",
                    "label": "系统积分",
                    "policy": "delete",
                    "count": 3,
                    "entries": [
                        {
                            "id": "char-shen",
                            "name": "沈砚",
                            "detail": "删除 3 笔（获得 1 笔 +50 / 消耗 1 笔 -20 / 赠予 1 笔），结余 120 → 90",
                            "deletedCount": 3,
                            "gainAmount": 50,
                            "spendAmount": 20,
                            "giftCount": 1,
                            "balanceBefore": 120,
                            "balanceAfter": 90,
                            "delta": -30
                        }
                    ]
                },
                { "key": "foreshadows", "label": "伏笔", "policy": "mixed", "count": 2, "entries": [], "truncated": true },
                { "key": "items", "label": "物品", "policy": "keep", "count": 0, "entries": [] }
            ],
            "summary": { "sections": 2, "records": 5, "entitiesAffected": 6, "creditsDeleted": 3, "itemsKept": 2 },
            "notes": ["角色、物品、地点实体保留，只清理本章关联；还原章节不会恢复这些关联。"]
        });
        let impact = parse_delete_impact(&direct).expect("impact");
        assert_eq!(impact.chapter.as_ref().unwrap().order, 3);
        assert_eq!(impact.chapter.as_ref().unwrap().volume_id.as_deref(), Some("v1"));
        assert_eq!(impact.word_count_delta, -3200);
        assert_eq!(impact.sections[0].display_label(), "系统积分");
        assert_eq!(impact.sections[0].policy_label(), Some("删除"));
        assert_eq!(impact.sections[0].effective_count(), 3);
        assert!(impact.sections[0].has_content());
        assert_eq!(impact.sections[1].policy_label(), Some("部分删除"));
        assert!(impact.sections[1].is_truncated());
        assert!(!impact.sections[2].has_content());
        assert_eq!(impact.summary.records, 5);
        assert_eq!(impact.summary.items_kept, 2);
        assert_eq!(impact.notes.len(), 1);
        let entry = &impact.sections[0].entries[0];
        assert_eq!(
            entry.display_line(),
            "沈砚 · 删除 3 笔（获得 1 笔 +50 / 消耗 1 笔 -20 / 赠予 1 笔），结余 120 → 90"
        );
        assert_eq!(entry.balance_line().as_deref(), Some("结余 120 → 90（-30）"));

        // { impact, alreadyDeleted, logId, reportSource } 包装。
        let wrapped = json!({
            "impact": direct,
            "alreadyDeleted": true,
            "logId": "log-1",
            "reportSource": "saved"
        });
        let response = parse_delete_impact_response(&wrapped).expect("wrapped response");
        assert!(response.already_deleted);
        assert_eq!(response.log_id.as_deref(), Some("log-1"));
        assert_eq!(response.report_source, "saved");

        // 直接 Impact 对象（兼容）：按 computed 处理。
        let response = parse_delete_impact_response(&direct).expect("direct response");
        assert!(!response.already_deleted);
        assert_eq!(response.report_source, "computed");

        // 删除报告形状。
        let log = json!({
            "logId": "log-2",
            "chapterId": "c1",
            "chapterTitle": "第五章 夜雨",
            "chapterOrder": 5,
            "wordCount": 3200,
            "reason": "delete",
            "createdAt": 1766630400000i64,
            "alreadyDeleted": true,
            "reportSource": "saved",
            "impact": direct
        });
        let log = parse_delete_log_response(&log).expect("log response");
        assert_eq!(log.log_id, "log-2");
        assert_eq!(log.chapter_title, "第五章 夜雨");
        assert_eq!(log.created_at, 1766630400000);
        assert_eq!(log.reason, "delete");
        assert_eq!(log.impact.sections.len(), 3);
        assert!(parse_delete_impact(&json!({ "success": true })).is_none());
    }

    #[test]
    fn chapter_delete_result_reads_impact_log_and_idempotent_flag() {
        let result = parse_chapter_delete_result(json!({
            "success": true,
            "hard": false,
            "impact": {
                "chapter": { "id": "c1", "title": "雨夜收徒", "order": 3, "wordCount": 3200 },
                "sections": [],
                "summary": { "sections": 0, "records": 0, "entitiesAffected": 0, "creditsDeleted": 0, "itemsKept": 0 }
            },
            "logId": "log-9",
            "alreadyDeleted": true,
            "reportSource": "saved"
        }));
        assert!(result.success);
        assert!(result.impact.is_some());
        assert_eq!(result.log_id.as_deref(), Some("log-9"));
        assert_eq!(result.already_deleted, Some(true));
        assert_eq!(result.report_source.as_deref(), Some("saved"));

        // 旧后端（只有 success/hard）也能解析。
        let legacy = parse_chapter_delete_result(json!({ "success": true, "hard": false }));
        assert!(legacy.success);
        assert!(legacy.impact.is_none());
        assert!(legacy.log_id.is_none());
    }

    #[test]
    fn credit_amounts_format_without_trailing_zeros() {
        assert_eq!(format_credit_amount(120.0), "120");
        assert_eq!(format_credit_amount(-30.0), "-30");
        assert_eq!(format_credit_amount(12.5), "12.5");
        assert_eq!(format_credit_amount(12.345), "12.35");
        assert_eq!(format_signed_amount(30.0), "+30");
        assert_eq!(format_signed_amount(-30.0), "-30");
        assert_eq!(format_signed_amount(0.0), "0");
    }

    #[test]
    fn chapter_ref_fields_read_id_and_legacy_number() {
        let obj = json!({ "chapterId": "c3", "chapter": 7 });
        let (id, legacy) = chapter_ref_from_object(obj.as_object().unwrap());
        assert_eq!(id.as_deref(), Some("c3"));
        assert_eq!(legacy, Some(7));

        let obj = json!({ "chapterId": "  ", "chapter": "4" });
        let (id, legacy) = chapter_ref_from_object(obj.as_object().unwrap());
        assert_eq!(id, None);
        assert_eq!(legacy, Some(4));
    }
}

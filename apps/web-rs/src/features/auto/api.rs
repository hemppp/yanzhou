//! Auto 工作台的数据层。
//!
//! 所有请求都经 Rust 宿主的插件反代：`/api/plugins/autowrite/...`。
//! 插件宿主（Bun sidecar）未启动时反代返回 503 `SERVICE_UNAVAILABLE`，
//! 面板据此显示「AI 写作服务未启动」。
//!
//! 实际路由（以 `apps/plugins/auto/novel.autowrite/server/routes.ts` 为准）：
//! - `GET  /plugins/autowrite/pipeline`            流水线状态（含各阶段契约 / 台账）
//! - `POST /plugins/autowrite/pipeline/start`      启动 / 续跑（写基线指纹）
//! - `POST /plugins/autowrite/pipeline/advance`    跑一个阶段（SSE）
//! - `POST /plugins/autowrite/pipeline/decision`   闸门决策（approve / revise / reject）
//! - `POST /plugins/autowrite/memory/conflicts/resolve`  裁决一条事实冲突
//! - `GET  /plugins/autowrite/pipeline/turns`      讨论回看（`?stage=` 或 `?chapter=`）
//! - `GET  /plugins/autowrite/memory`              记忆审计 / 冲突 / 各角色私记
//! - `GET  /plugins/autowrite/chapters/health`     章节体检（判据在服务端）
//!
//! 没有独立的 `chapter-plan` 路由：本章计划就是流水线 `beats` 阶段的契约文本
//! （`stages.beats.artifact`），从 `/pipeline` 的响应里取。
//!
//! 写操作的成功/失败都返回标准信封；错误 `code`（NO_BRIEF / NOT_STARTED /
//! CONFLICT / NOTE_REQUIRED / NOT_IMPLEMENTED …）由界面原样展示，不做二次归类。

// 部分字段是后端合同的完整镜像（如审计 keys / 体检 status），当前面板不展示；
// 保留它们是为了响应解析稳定（字段缺失与新增都不会破坏反序列化）。
#![allow(dead_code)]

use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::JsValue;

use crate::features::writing::models::Chapter;
use crate::services::{api_get, api_post, set_current_project_id, ApiError};

use super::sse::PluginSseHandle;

/// 项目级请求一律带上 `X-Project-Id`（插件路由靠它做项目隔离）。
fn scope(project_id: &str) {
    set_current_project_id(Some(project_id.to_string()));
}

/// 最小转义；项目 id 为 UUID，正常不会命中。
fn seg(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('#', "%23")
        .replace(' ', "%20")
}

// ---------------------------------------------------------------------------
// 流水线
// ---------------------------------------------------------------------------

/// `GET /plugins/autowrite/pipeline` 的外层。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStatus {
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub has_brief: bool,
    #[serde(default)]
    pub view: Option<PipelineView>,
}

/// 流水线视图（后端 `PipelineStore.view()` 的响应子集）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineView {
    #[serde(default)]
    pub project_id: String,
    /// 当前停在 / 正在跑的阶段 key。
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub stage_label: String,
    /// 开书设定改过 → 已批准但基于旧基线的阶段（界面要提示重跑）。
    #[serde(default)]
    pub stale_stages: Vec<String>,
    #[serde(default)]
    pub stages: Vec<PipelineStage>,
    #[serde(default)]
    pub decisions: Vec<DecisionEntry>,
    #[serde(default)]
    pub tracks: Vec<TrackEntry>,
    /// 已交付的最后一章（长跑从它的下一章接）。
    #[serde(default)]
    pub last_delivered: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// 单个阶段。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStage {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub label: String,
    /// idle / running / awaiting_user / approved / failed
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub revision: i64,
    /// 这一段跑完是否停下等作者确认。
    #[serde(default)]
    pub gated: bool,
    /// 这一段是否已实现（未实现的只展示）。
    #[serde(default)]
    pub implemented: bool,
    /// 契约文本（人可读）。本章计划 / 总纲都从这里读。
    #[serde(default)]
    pub artifact: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub supervisor_halted: bool,
}

/// 闸门决策台账。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionEntry {
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub by: String,
    /// approve / revise / reject
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// 轨迹确认台账（长跑每 N 章一条）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackEntry {
    #[serde(default)]
    pub from: i64,
    #[serde(default)]
    pub to: i64,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub note: String,
}

pub async fn fetch_pipeline(project_id: &str) -> Result<PipelineStatus, ApiError> {
    scope(project_id);
    api_get("/plugins/autowrite/pipeline").await
}

// ---------------------------------------------------------------------------
// 流水线写操作
// ---------------------------------------------------------------------------

/// `POST /plugins/autowrite/pipeline/start` 的响应。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartResult {
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub has_brief: bool,
    /// 开书设定改过 → 已有定稿阶段将标记过期。
    #[serde(default)]
    pub baseline_mismatch: bool,
    #[serde(default)]
    pub view: Option<PipelineView>,
}

/// 启动 / 续跑流水线。`note` 是作者额外交代的话（可空）。
pub async fn start_pipeline(project_id: &str, note: &str) -> Result<StartResult, ApiError> {
    scope(project_id);
    let body = serde_json::json!({ "note": note });
    api_post("/plugins/autowrite/pipeline/start", &body).await
}

/// 落库统计（approve 之后才有）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SinkStats {
    #[serde(default)]
    pub characters: SinkCharacters,
    #[serde(default)]
    pub outline: i64,
    #[serde(default)]
    pub foreshadows: i64,
    #[serde(default)]
    pub skipped: i64,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SinkCharacters {
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub updated: i64,
}

/// `POST /plugins/autowrite/pipeline/decision` 的响应。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionResult {
    #[serde(default)]
    pub view: Option<PipelineView>,
    /// 决策后游标停在哪个阶段（approve/revise 时后端可能给 null）。
    #[serde(default)]
    pub moved_to: Option<String>,
    /// 因打回 / 退回作废的已批准阶段。
    #[serde(default)]
    pub invalidated: Vec<String>,
    #[serde(default)]
    pub stats: Option<SinkStats>,
    #[serde(default)]
    pub revision_limit: i64,
    /// 撞上修订上限：把「按现状继续 / 从更早阶段重开」的选择交回作者。
    #[serde(default)]
    pub hit_revision_limit: bool,
}

/// 闸门决策。`action` 取 `approve` / `revise` / `reject`；
/// 打回（revise）必须带 `note`，否则后端返回 `NOTE_REQUIRED`。
pub async fn decision(
    project_id: &str,
    stage: &str,
    action: &str,
    note: &str,
) -> Result<DecisionResult, ApiError> {
    scope(project_id);
    let body = serde_json::json!({ "stage": stage, "action": action, "note": note });
    api_post("/plugins/autowrite/pipeline/decision", &body).await
}

/// 落库统计 → 一行摘要（approve 的 toast 用）。
pub fn stats_summary(stats: Option<&SinkStats>) -> String {
    let Some(stats) = stats else {
        return "已批准".to_string();
    };
    let mut parts: Vec<String> = Vec::new();
    if stats.characters.created > 0 {
        parts.push(format!("角色 +{}", stats.characters.created));
    }
    if stats.characters.updated > 0 {
        parts.push(format!("角色补全 {}", stats.characters.updated));
    }
    if stats.outline > 0 {
        parts.push(format!("大纲/设定 +{}", stats.outline));
    }
    if stats.foreshadows > 0 {
        parts.push(format!("伏笔 +{}", stats.foreshadows));
    }
    if stats.skipped > 0 {
        parts.push(format!("跳过 {}", stats.skipped));
    }
    if parts.is_empty() {
        "已批准".to_string()
    } else {
        format!("已批准并落库：{}", parts.join(" · "))
    }
}

/// 在 `"stage_turn"` 等事件里取字符串字段。
fn event_str(event: &Value, key: &str) -> String {
    event
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn event_num(event: &Value, key: &str) -> i64 {
    event.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn event_bool(event: &Value, key: &str) -> bool {
    event.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// 阶段 key → 中文名（`STAGE_FALLBACK` 兜底）。
pub fn stage_label(key: &str) -> &'static str {
    STAGE_FALLBACK
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, label)| *label)
        .unwrap_or("未知阶段")
}

/// 一条 SSE 事件的展示形态（面板按此渲染「流式日志」）。
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineEventLine {
    /// 后端事件名（如 `stage_phase` / `awaiting_user`）。
    pub kind: String,
    pub text: String,
    pub tone: PipelineEventTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineEventTone {
    Info,
    Ok,
    Warn,
}

/// 单个 SSE 帧 → 可展示的事件行。
///
/// 返回 `None` 表示不是合法 `data:` 帧（心跳注释 / 半截 JSON）。
/// 未知事件类型也保留 —— 至少把**事件名**显示出来，便于排查。
pub fn parse_pipeline_event(frame: &str) -> Option<PipelineEventLine> {
    let parsed = crate::features::ai::sse::parse_frame(frame)?;
    describe_event(&Value::Object(parsed.data))
}

fn describe_event(event: &Value) -> Option<PipelineEventLine> {
    use PipelineEventTone::{Info, Ok, Warn};

    let kind = event.get("type").and_then(Value::as_str)?.to_string();
    let stage = event_str(event, "stage");
    let label = stage_label(&stage);

    let (text, tone) = match kind.as_str() {
        "stage_start" => (
            format!("开始跑「{label}」（第 {} 版）", event_num(event, "revision")),
            Info,
        ),
        "stage_phase" => (event_str(event, "label"), Info),
        "interjection" => {
            let texts = event
                .get("texts")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .unwrap_or_default();
            (format!("作者插话已生效：{texts}"), Info)
        }
        "stage_turn" => {
            let name = event_str(event, "name");
            (format!("{name}：{}", event_str(event, "text")), Info)
        }
        "stage_summary" => (format!("「{label}」收敛：{}", event_str(event, "text")), Info),
        "stage_auto_approved" => (
            format!("「{label}」无需确认，自动通过：{}", event_str(event, "summary")),
            Ok,
        ),
        "pilot_chapter" => {
            let order = event_num(event, "order");
            let index = event_num(event, "index");
            let total = event_num(event, "total");
            if event_str(event, "phase") == "start" {
                (format!("试写第 {index}/{total} 章（第 {order} 章）开写"), Info)
            } else if event_bool(event, "delivered") {
                (
                    format!(
                        "第 {order} 章已入项目库（{} 字）",
                        event_num(event, "wordCount")
                    ),
                    Ok,
                )
            } else {
                (
                    format!("⚠ 第 {order} 章未入项目库（{} 字）", event_num(event, "wordCount")),
                    Warn,
                )
            }
        }
        "premiere_review" => {
            let verdict = match event_str(event, "verdict").as_str() {
                "pass" => "通过",
                "major" => "建议停下重写",
                _ => "可按报告修正后继续",
            };
            (
                format!(
                    "跨章审阅：{verdict}（{} 处问题）\n{}",
                    event_num(event, "issues"),
                    event_str(event, "text")
                ),
                if event_str(event, "verdict") == "major" { Warn } else { Ok },
            )
        }
        "production_chapter" => {
            let order = event_num(event, "order");
            let index = event_num(event, "index");
            let total = event_num(event, "total");
            if event_str(event, "phase") == "start" {
                (format!("长跑第 {index}/{total} 章（第 {order} 章）开写"), Info)
            } else if event_bool(event, "delivered") {
                let cursor = event_num(event, "cursor");
                (
                    format!(
                        "第 {order} 章已交付（{} 字），全书已交付到第 {cursor} 章",
                        event_num(event, "wordCount")
                    ),
                    Ok,
                )
            } else {
                (
                    format!("⚠ 第 {order} 章未交付（{} 字）", event_num(event, "wordCount")),
                    Warn,
                )
            }
        }
        "supervise_report" => {
            let verdict = match event_str(event, "verdict").as_str() {
                "halt" => "叫停",
                "watch" => "观察",
                _ => "正常",
            };
            let issues = event
                .get("issues")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .unwrap_or_default();
            (
                format!(
                    "监工第 {} 章：{verdict}{}",
                    event_num(event, "order"),
                    if issues.is_empty() {
                        String::new()
                    } else {
                        format!("（{issues}）")
                    }
                ),
                if event_str(event, "verdict") == "halt" { Warn } else { Info },
            )
        }
        "track_review" => {
            let verdict = match event_str(event, "verdict").as_str() {
                "on_track" => "在轨",
                "minor_drift" => "小幅偏离",
                _ => "明显跑偏",
            };
            (
                format!(
                    "轨迹确认（第 {}–{} 章）：{verdict} {}",
                    event_num(event, "from"),
                    event_num(event, "to"),
                    event_str(event, "note")
                ),
                if event_str(event, "verdict") == "major_drift" { Warn } else { Info },
            )
        }
        "stage_drift_blocked" => (
            format!(
                "{}（硬偏离 {} 条 · 软偏离 {} 条）",
                event_str(event, "message"),
                event_num(event, "hard"),
                event_num(event, "soft")
            ),
            Warn,
        ),
        "awaiting_user" => (
            format!(
                "「{label}」已跑完，等你确认：{}",
                event_str(event, "summary")
            ),
            Ok,
        ),
        "stage_sinked" => {
            let stats = event
                .get("stats")
                .and_then(|value| serde_json::from_value::<SinkStats>(value.clone()).ok());
            (stats_summary(stats.as_ref()), Ok)
        }
        "stage_skipped" => (
            format!("「{label}」已跳过：{}", event_str(event, "reason")),
            Info,
        ),
        "stage_failed" => (event_str(event, "message"), Warn),
        "baseline_changed" => {
            let stale = event
                .get("stale")
                .and_then(Value::as_array)
                .map(|list| list.len())
                .unwrap_or(0);
            (
                format!("开书设定有变：{stale} 个已定稿阶段标记为过期（从本段起重跑）"),
                Warn,
            )
        }
        "error" => (event_str(event, "message"), Warn),
        "done" => ("事件流结束".to_string(), Info),
        other => (format!("（{other}）"), Info),
    };

    let text = if text.trim().is_empty() {
        kind.clone()
    } else {
        text
    };
    Some(PipelineEventLine { kind, text, tone })
}

/// 跑一个阶段（SSE）。
///
/// `on_event` 在主线程被逐帧调用；`on_end` 在流结束 / 出错时调用一次。
/// 返回的句柄 `abort()` 即停止（前端「停止」按钮）。
pub fn advance_pipeline<F, E>(
    project_id: &str,
    stage: &str,
    extra: Option<&str>,
    on_event: F,
    on_end: E,
) -> PluginSseHandle
where
    F: Fn(PipelineEventLine) + 'static,
    E: FnOnce(Option<ApiError>) + 'static,
{
    let body = serde_json::json!({ "stage": stage, "extra": extra });
    super::sse::post_json(
        "/plugins/autowrite/pipeline/advance",
        project_id,
        JsValue::from_str(&body.to_string()),
        move |frame| {
            if let Some(line) = parse_pipeline_event(&frame) {
                on_event(line);
            }
        },
        on_end,
    )
}

// ---------------------------------------------------------------------------
// 讨论回看
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionView {
    #[serde(default)]
    pub turns: Vec<DiscussionTurn>,
}

/// 一条落库发言（`agent_memory` 的 `exp.*.turnN`）。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionTurn {
    /// 角色 id（如 plot-designer）。
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub name: String,
    /// 头像字。
    #[serde(default)]
    pub short: String,
    /// 角色配色（后端给，与实时交流流同一套）。
    #[serde(default)]
    pub color: String,
    /// 本轮第几条发言（1 起）。
    #[serde(default)]
    pub turn: i64,
    #[serde(default)]
    pub text: String,
    /// 毫秒时间戳。
    #[serde(default)]
    pub at: i64,
}

/// 取某段（stage）或某章（chapter）的逐条发言；二者给一个。
pub async fn fetch_turns(
    project_id: &str,
    stage: Option<String>,
    chapter: Option<i64>,
) -> Result<DiscussionView, ApiError> {
    scope(project_id);
    let query = match (stage, chapter) {
        (_, Some(order)) => format!("chapter={order}"),
        (Some(key), None) => format!("stage={}", seg(&key)),
        (None, None) => String::new(),
    };
    api_get(&format!("/plugins/autowrite/pipeline/turns?{query}")).await
}

/// 流水线阶段的中文名兜底（后端 `STAGE_LABEL` 是契约；取不到流水线时用这份）。
pub const STAGE_FALLBACK: &[(&str, &str)] = &[
    ("brief", "开书信息"),
    ("cast", "角色与节奏宪章"),
    ("bible", "世界圣经"),
    ("plot", "剧情总纲"),
    ("beats", "章节大纲与节拍卡"),
    ("drift", "偏离核查"),
    ("pilot", "前三章试写"),
    ("production", "长跑与监工"),
];

// ---------------------------------------------------------------------------
// 记忆审计
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryView {
    /// 项目库是否就绪（未跑过任何一段时为 false）。
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub audit: Vec<MemoryAuditRow>,
    #[serde(default)]
    pub conflicts: Vec<MemoryConflict>,
    #[serde(default)]
    pub agents: Vec<MemoryAgentStat>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryAuditRow {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub agent_id: String,
    /// assemble / read_l1 / deny_l1 / write_l2 / ingest / conflict
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub allow: bool,
    #[serde(default)]
    pub keys: Vec<Value>,
    #[serde(default)]
    pub detail: Option<String>,
    /// 毫秒时间戳（服务端已从秒换算）。
    #[serde(default)]
    pub at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConflict {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub slot: String,
    #[serde(default)]
    pub existing: Option<String>,
    #[serde(default)]
    pub incoming: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryAgentStat {
    #[serde(default)]
    pub agent_id: String,
    /// 经历流条数（L2-N）。
    #[serde(default)]
    pub said: i64,
    /// 事实引用条数（L2-F）。
    #[serde(default)]
    pub fact_ref: i64,
    /// 它自己的水车斗位（斗 1 最新）。
    #[serde(default)]
    pub wheel: Vec<i64>,
    /// 已压成一句话的章号。
    #[serde(default)]
    pub summaries: Vec<i64>,
}

pub async fn fetch_memory(project_id: &str) -> Result<MemoryView, ApiError> {
    scope(project_id);
    api_get("/plugins/autowrite/memory").await
}

/// `POST /plugins/autowrite/memory/conflicts/resolve` 的响应。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub decision: String,
    /// accept / drop 需要重跑该章沉淀才真正改库。
    #[serde(default)]
    pub need_resink: bool,
    /// 后端给作者的一句提示（如「要让新值真正入库，需重跑该章沉淀」）。
    #[serde(default)]
    pub hint: String,
}

/// 裁决一条事实冲突。`decision` 取 `accept`（采用新值）/ `keep`（保留旧值）/ `drop`（丢弃）。
pub async fn resolve_conflict(
    project_id: &str,
    id: &str,
    decision: &str,
    note: &str,
) -> Result<ResolveResult, ApiError> {
    scope(project_id);
    let body = serde_json::json!({ "id": id, "decision": decision, "note": note });
    api_post("/plugins/autowrite/memory/conflicts/resolve", &body).await
}

// ---------------------------------------------------------------------------
// 章节体检
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    #[serde(default)]
    pub band: HealthBand,
    #[serde(default)]
    pub dialogue: HealthDialogue,
    #[serde(default)]
    pub chapters: Vec<HealthRow>,
    #[serde(default)]
    pub summary: HealthSummary,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthBand {
    #[serde(default)]
    pub min: i64,
    #[serde(default)]
    pub max: i64,
    #[serde(default)]
    pub target: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthDialogue {
    #[serde(default)]
    pub floor: f64,
    #[serde(default)]
    pub ceiling: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthRow {
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub chars: i64,
    /// low / high / ok
    #[serde(default)]
    pub length: String,
    #[serde(default)]
    pub dialogue_ratio: f64,
    #[serde(default)]
    pub dialogue_low: bool,
    #[serde(default)]
    pub dialogue_high: bool,
    #[serde(default)]
    pub dialogue_fragmented: bool,
    #[serde(default)]
    pub intra_dup: i64,
    #[serde(default)]
    pub cross_dup: i64,
    #[serde(default)]
    pub intra_dup_excessive: bool,
    #[serde(default)]
    pub cross_dup_excessive: bool,
    /// 按流水线口径是否需关注。
    #[serde(default)]
    pub flagged: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSummary {
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub total_chars: i64,
    #[serde(default)]
    pub avg_chars: i64,
    #[serde(default)]
    pub out_of_band: i64,
    #[serde(default)]
    pub dialogue_low: i64,
    #[serde(default)]
    pub dialogue_high: i64,
    #[serde(default)]
    pub dialogue_fragmented: i64,
    #[serde(default)]
    pub intra_dup: i64,
    #[serde(default)]
    pub cross_dup: i64,
    #[serde(default)]
    pub clean: i64,
}

pub async fn fetch_health(project_id: &str) -> Result<HealthReport, ApiError> {
    scope(project_id);
    api_get("/plugins/autowrite/chapters/health").await
}

// ---------------------------------------------------------------------------
// 正文阅读
// ---------------------------------------------------------------------------

/// 已落库章节（含正文 HTML）。只读，不提供编辑入口。
pub async fn fetch_chapters(project_id: &str) -> Result<Vec<Chapter>, ApiError> {
    scope(project_id);
    api_get(&format!("/chapters/projects/{}", seg(project_id))).await
}

// ---------------------------------------------------------------------------
// 实体计数（实体总览面板）
// ---------------------------------------------------------------------------

/// 统计某类实体的条数（只取长度，不解析具体字段）。
pub async fn fetch_entity_count(project_id: &str, kind: &str) -> Result<usize, ApiError> {
    scope(project_id);
    let rows: Vec<Value> = api_get(&format!("/{kind}/projects/{}", seg(project_id))).await?;
    Ok(rows.len())
}

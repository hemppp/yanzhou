//! 信号驱动的实体识别状态机。
//!
//! # 与 React 版的行为差异
//!
//! React 版（`useAutoEntityDetection.ts`）在编辑器内常驻：
//! - 正文变化后 1.5s 防抖，自动调用 `/ai/scan-timeline-stream`；
//! - SSE 边到边写 store，用户不需要确认；
//! - 未配置 API key 时只 `console.warn` + 一条 toast。
//!
//! Rust/WASM 版刻意改成「显式面板 + 可选自动」：
//! - 默认只扫描用户点「扫描当前章节」的章节，结果先列出来，勾选后才写入；
//! - 先用 `/ai/scan-locations`（算法，不需要 AI 配置）识别地点，配置了 AI 时再调
//!   `/ai/scan` 兜底核对并识别角色 / 物品 / 事件；
//! - 「保存后自动」由 [`AUTO_AFTER_SAVE`] 这个 `AtomicBool` 控制，默认 **关**，
//!   调用方保存后调用 [`detection_after_save`] 即可（开关关时立即返回）。
//!
//! 状态机由 `RwSignal<DetectionState>` 驱动：
//! `Idle -> Scanning -> Ready -> Saving -> Ready`，错误写入 `state.error`。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use leptos::prelude::*;
use serde_json::Value;
use wasm_bindgen_futures::spawn_local;

use crate::components::{push_toast, ToastKind};
use crate::features::entities::EntityKind;

use super::api::{self, ExistingEntities, PreparedInput, ScanRequest, ScanResult};

/// 「保存后自动识别」开关。默认关闭。
static AUTO_AFTER_SAVE: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// 每个项目一份探测器：面板与保存钩子共享同一组信号，自动扫描的结果
    /// 在面板打开时能直接看到。
    static DETECTORS: RefCell<HashMap<String, EntityDetector>> = RefCell::new(HashMap::new());
}

pub fn auto_after_save_enabled() -> bool {
    AUTO_AFTER_SAVE.load(Ordering::Relaxed)
}

pub fn set_auto_after_save_enabled(enabled: bool) {
    AUTO_AFTER_SAVE.store(enabled, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// 状态
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScanStatus {
    #[default]
    Idle,
    Scanning,
    Ready,
    Saving,
}

impl ScanStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Scanning => "扫描中…",
            Self::Ready => "扫描完成",
            Self::Saving => "写入中…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CandidateKind {
    Character,
    Location,
    Item,
    Event,
}

impl CandidateKind {
    pub const ALL: [Self; 4] = [Self::Character, Self::Location, Self::Item, Self::Event];

    pub fn label(self) -> &'static str {
        match self {
            Self::Character => "角色",
            Self::Location => "地点",
            Self::Item => "物品",
            Self::Event => "事件",
        }
    }

    fn sort_key(self) -> u8 {
        match self {
            Self::Character => 0,
            Self::Location => 1,
            Self::Item => 2,
            Self::Event => 3,
        }
    }

    fn entity_kind(self) -> EntityKind {
        match self {
            Self::Character => EntityKind::Characters,
            Self::Location => EntityKind::Locations,
            Self::Item => EntityKind::Items,
            Self::Event => EntityKind::Events,
        }
    }
}

/// 写入时需要保留的额外信息（扫描结果里的扩展字段 / 事件元数据）。
#[derive(Clone, Debug)]
pub enum CandidatePayload {
    Character {
        role: Option<String>,
        appearance: Option<String>,
        personality: Option<String>,
        speech_style: Option<String>,
    },
    Location,
    Item {
        item_type: Option<String>,
    },
    Event {
        event_type: String,
        timestamp: Option<String>,
        chapter_order: i64,
        character_names: Vec<String>,
    },
}

/// 候选的来源：算法先扫地点，AI 兜底核对 / 补充。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateSource {
    Algorithm,
    Ai,
    AlgorithmAndAi,
}

impl CandidateSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Algorithm => "算法",
            Self::Ai => "AI",
            Self::AlgorithmAndAi => "算法+AI",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub kind: CandidateKind,
    pub name: String,
    pub description: String,
    /// `/ai/scan` 对 entities/events 不返回 confidence；只有模型额外附带时才有。
    pub confidence: Option<f64>,
    /// 与项目里已有实体重名（含角色别名）。
    pub duplicate: bool,
    pub selected: bool,
    pub chapter_order: i64,
    pub payload: CandidatePayload,
    pub source: CandidateSource,
}

impl Candidate {
    fn key(&self) -> String {
        format!("{:?}:{}", self.kind, self.name.trim().to_lowercase())
    }
}

#[derive(Clone, Debug, Default)]
pub struct DetectionState {
    pub status: ScanStatus,
    pub candidates: Vec<Candidate>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub chapter_id: Option<String>,
    pub chapter_title: String,
    pub chapter_order: i64,
    /// 名称/别名 → 角色 id，事件参与者解析用。
    pub character_ids: HashMap<String, String>,
}

impl DetectionState {
    /// 各类「新」候选的数量（不含已存在项）。
    pub fn new_counts(&self) -> [usize; 4] {
        let mut counts = [0usize; 4];
        for candidate in self.candidates.iter().filter(|candidate| !candidate.duplicate) {
            counts[candidate.kind.sort_key() as usize] += 1;
        }
        counts
    }

    pub fn selected_count(&self) -> usize {
        self.candidates
            .iter()
            .filter(|candidate| candidate.selected && !candidate.duplicate)
            .count()
    }

    /// 「发现 N 个新角色 / 地点 / 物品 / 事件」摘要。
    pub fn summary(&self) -> String {
        let [chars, locs, items, events] = self.new_counts();
        format!("发现 {chars} 个新角色、{locs} 个新地点、{items} 个新物品、{events} 个新事件")
    }
}

// ---------------------------------------------------------------------------
// 探测器
// ---------------------------------------------------------------------------

/// 项目级探测器。
///
/// 两个字段都是 `RwSignal`（Copy），因此探测器本身也是 `Copy`：
/// 可以安全地被多个 `'static` 闭包捕获，而不用到处 `clone()`。
#[derive(Clone, Copy)]
pub struct EntityDetector {
    pub project_id: RwSignal<String>,
    pub state: RwSignal<DetectionState>,
}

impl EntityDetector {
    fn new(project_id: String) -> Self {
        Self {
            project_id: RwSignal::new(project_id),
            state: RwSignal::new(DetectionState::default()),
        }
    }

    /// 取得（必要时创建）项目级共享探测器。
    pub fn for_project(project_id: impl Into<String>) -> Self {
        let key = project_id.into();
        DETECTORS.with(|map| {
            let mut map = map.borrow_mut();
            map.entry(key.clone())
                .or_insert_with(|| EntityDetector::new(key.clone()))
                .clone()
        })
    }

    /// 手动扫描：传入章节 id，正文从 `GET /chapters/:id` 读取。
    ///
    /// 调用方若手里有未保存的正文，请改用 [`Self::scan_with_content`]。
    pub fn scan_chapter(&self, chapter_id: Option<String>) {
        let Some(chapter_id) = chapter_id.filter(|id| !id.trim().is_empty()) else {
            self.report_error("请先选择要扫描的章节");
            return;
        };
        self.start_scan(InputSource::ChapterId(chapter_id));
    }

    /// 手动扫描：直接传入已保存/正在编辑的正文（由调用方提供）。
    pub fn scan_with_content(
        &self,
        chapter_id: &str,
        content: &str,
        chapter_title: &str,
        chapter_order: i64,
    ) {
        self.start_scan(InputSource::Content(PreparedInput {
            chapter_id: chapter_id.to_string(),
            content: content.to_string(),
            title: chapter_title.to_string(),
            order: chapter_order,
        }));
    }

    /// 保存钩子：仅当「保存后自动」开关打开时才扫描。
    pub fn scan_after_save(
        &self,
        chapter_id: &str,
        content: &str,
        chapter_title: &str,
        chapter_order: i64,
    ) {
        if !auto_after_save_enabled() {
            return;
        }
        let plain = api::html_to_text(content);
        if plain.trim().chars().count() < 20 {
            return;
        }
        self.scan_with_content(chapter_id, content, chapter_title, chapter_order);
    }

    pub fn report_error(&self, message: impl Into<String>) {
        let message = message.into();
        self.state.update(|state| {
            state.error = Some(message);
            state.status = ScanStatus::Idle;
        });
    }

    pub fn reset(&self) {
        self.state.update(|state| {
            let chapter_id = state.chapter_id.clone();
            let chapter_title = state.chapter_title.clone();
            let chapter_order = state.chapter_order;
            *state = DetectionState {
                chapter_id,
                chapter_title,
                chapter_order,
                ..DetectionState::default()
            };
        });
    }

    // ---- 选择 ----

    pub fn toggle(&self, index: usize) {
        self.state.update(|state| {
            if let Some(candidate) = state.candidates.get_mut(index) {
                if !candidate.duplicate {
                    candidate.selected = !candidate.selected;
                }
            }
        });
    }

    pub fn select_all(&self) {
        self.state.update(|state| {
            for candidate in state.candidates.iter_mut() {
                candidate.selected = !candidate.duplicate;
            }
        });
    }

    pub fn invert(&self) {
        self.state.update(|state| {
            for candidate in state.candidates.iter_mut() {
                if !candidate.duplicate {
                    candidate.selected = !candidate.selected;
                }
            }
        });
    }

    // ---- 扫描实现 ----

    fn start_scan(&self, source: InputSource) {
        if matches!(
            self.state.get_untracked().status,
            ScanStatus::Scanning | ScanStatus::Saving
        ) {
            return;
        }
        self.state.update(|state| {
            state.status = ScanStatus::Scanning;
            state.error = None;
            state.notice = None;
        });

        let detector = *self;
        spawn_local(async move {
            if let Err(error) = detector.perform_scan(source).await {
                detector.state.update(|state| {
                    state.status = ScanStatus::Idle;
                    state.error = Some(error.to_string());
                });
            }
        });
    }

    async fn perform_scan(&self, source: InputSource) -> Result<(), crate::services::ApiError> {
        let project_id = self.project_id.get_untracked();
        let input = match source {
            InputSource::Content(input) => input,
            InputSource::ChapterId(chapter_id) => {
                let chapter = api::fetch_chapter(&project_id, &chapter_id).await?;
                PreparedInput {
                    chapter_id,
                    content: chapter.content,
                    title: chapter.title,
                    order: chapter.order,
                }
            }
        };

        let text = api::html_to_text(&input.content);
        if text.trim().chars().count() < 20 {
            return Err(crate::services::ApiError {
                status: 0,
                code: "CONTENT_TOO_SHORT".into(),
                message: "章节正文过短（少于 20 字），请先写一点内容".into(),
            });
        }

        let project_name = api::fetch_project(&project_id)
            .await
            .map(|project| project.name)
            .unwrap_or_default();
        let existing = api::load_existing(&project_id).await;
        let existing_prompt = (!existing.prompt.trim().is_empty()).then(|| existing.prompt.clone());

        let request = ScanRequest {
            chapter_content: &text,
            chapter_title: &input.title,
            chapter_order: input.order,
            project_name: &project_name,
            previous_summary: None,
            existing_entities: existing_prompt,
        };

        // 1. 算法先扫地点：不依赖 AI 配置，先展示候选。
        let algorithm_result = api::scan_locations(&request, &project_id).await?;
        let algorithm_candidates =
            build_candidates(algorithm_result, &existing, &input, CandidateSource::Algorithm);
        let location_count = algorithm_candidates.len();
        let algorithm_notice = if location_count == 0 {
            "未识别到地点，正在核对…".to_string()
        } else {
            format!("算法识别到 {location_count} 个地点，正在核对…")
        };
        self.state.update(|state| {
            state.chapter_id = Some(input.chapter_id.clone());
            state.chapter_title = input.title.clone();
            state.chapter_order = input.order;
            state.character_ids = existing.character_ids.clone();
            state.candidates = algorithm_candidates.clone();
            state.error = None;
            state.notice = Some(algorithm_notice);
        });

        // 2. 明确未配置 AI：保留算法地点，明确告知而不报错。
        //    配置读取失败（Unknown）不视为未配置，继续尝试 AI 核对。
        if api::check_ai_availability().await == api::AiAvailability::NotConfigured {
            self.state.update(|state| {
                state.status = ScanStatus::Ready;
                state.notice = Some(
                    "未配置 AI：已用算法识别地点；配置 AI 后可识别角色 / 物品 / 事件并兜底核对地点"
                        .to_string(),
                );
            });
            return Ok(());
        }

        // 3. AI 兜底核对：成功则与算法地点合并，失败则保留算法地点。
        self.state.update(|state| {
            state.notice = Some(if location_count == 0 {
                "未识别到地点，正在用 AI 核对…".to_string()
            } else {
                format!("算法识别到 {location_count} 个地点，正在用 AI 核对…")
            });
        });
        match api::scan(&request, &project_id).await {
            Ok(ai_result) => {
                let ai_candidates =
                    build_candidates(ai_result, &existing, &input, CandidateSource::Ai);
                let merged = merge_candidates(algorithm_candidates, ai_candidates);
                self.state.update(|state| {
                    state.status = ScanStatus::Ready;
                    state.error = None;
                    state.candidates = merged;
                    state.notice = Some(state.summary());
                });
            }
            Err(error) => {
                let reason = if error.message.trim().is_empty() {
                    error.to_string()
                } else {
                    error.message
                };
                self.state.update(|state| {
                    state.status = ScanStatus::Ready;
                    state.notice = None;
                    state.error =
                        Some(format!("AI 核对失败：{reason}（已保留算法识别的地点）"));
                });
            }
        }
        Ok(())
    }

    // ---- 写入 ----

    pub fn write_selected(&self) {
        let snapshot = self.state.get_untracked();
        if matches!(
            snapshot.status,
            ScanStatus::Scanning | ScanStatus::Saving
        ) {
            return;
        }
        let mut selected: Vec<Candidate> = snapshot
            .candidates
            .iter()
            .filter(|candidate| candidate.selected && !candidate.duplicate)
            .cloned()
            .collect();
        if selected.is_empty() {
            self.report_error("请先勾选要写入的实体");
            return;
        }
        selected.sort_by_key(|candidate| candidate.kind.sort_key());

        let detector = *self;
        let project_id = self.project_id.get_untracked();
        let mut character_ids = snapshot.character_ids.clone();
        let chapter_id = snapshot.chapter_id.clone();
        detector.state.update(|state| {
            state.status = ScanStatus::Saving;
            state.error = None;
            state.notice = None;
        });

        spawn_local(async move {
            let mut created = 0usize;
            let mut failed: Vec<String> = Vec::new();
            let mut succeeded: HashSet<String> = HashSet::new();

            for candidate in selected {
                let body = create_body(
                    &project_id,
                    &candidate,
                    &character_ids,
                    chapter_id.as_deref(),
                );
                match crate::features::entities::repository::create(
                    candidate.kind.entity_kind(),
                    &project_id,
                    &body,
                )
                .await
                {
                    Ok(value) => {
                        created += 1;
                        succeeded.insert(candidate.key());
                        if candidate.kind == CandidateKind::Character {
                            if let Some(id) = value.get("id").and_then(Value::as_str) {
                                character_ids
                                    .entry(candidate.name.trim().to_lowercase())
                                    .or_insert_with(|| id.to_string());
                            }
                        }
                    }
                    Err(error) => failed.push(format!(
                        "{}「{}」：{}",
                        candidate.kind.label(),
                        candidate.name,
                        error
                    )),
                }
            }

            detector.state.update(|state| {
                state.status = ScanStatus::Ready;
                state.character_ids = character_ids;
                state.candidates.retain(|candidate| !succeeded.contains(&candidate.key()));
                if failed.is_empty() {
                    state.error = None;
                    state.notice = Some(format!("已写入 {created} 个实体"));
                } else {
                    state.notice = (created > 0)
                        .then(|| format!("已写入 {created} 个，{} 个失败", failed.len()));
                    state.error = Some(failed.join("；"));
                }
            });

            if failed.is_empty() {
                push_toast(ToastKind::Success, format!("已写入 {created} 个实体"));
            } else {
                push_toast(
                    ToastKind::Error,
                    format!("{} 个实体写入失败，详见自动识别面板", failed.len()),
                );
            }
        });
    }
}

// ---------------------------------------------------------------------------
// 保存钩子（供编辑器 / 协调者接线）
// ---------------------------------------------------------------------------

/// 正文保存后调用。只有「保存后自动」开关打开时才真正发起扫描。
///
/// ```ignore
/// // 编辑器保存成功后：
/// detection::detection_after_save(&project_id, &chapter.id, &chapter.content, &chapter.title, chapter.order);
/// ```
pub fn detection_after_save(
    project_id: &str,
    chapter_id: &str,
    content: &str,
    chapter_title: &str,
    chapter_order: i64,
) {
    if !auto_after_save_enabled() {
        return;
    }
    EntityDetector::for_project(project_id.to_string()).scan_after_save(
        chapter_id,
        content,
        chapter_title,
        chapter_order,
    );
}

// ---------------------------------------------------------------------------
// 扫描结果 → 候选
// ---------------------------------------------------------------------------

enum InputSource {
    ChapterId(String),
    Content(PreparedInput),
}

fn build_candidates(
    result: ScanResult,
    existing: &ExistingEntities,
    input: &PreparedInput,
    source: CandidateSource,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for entity in result.entities {
        let kind = match entity.kind.as_str() {
            "character" => CandidateKind::Character,
            "location" => CandidateKind::Location,
            "item" => CandidateKind::Item,
            _ => continue,
        };
        let name = entity.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let normalized = name.to_lowercase();
        if !seen.insert(format!("{kind:?}:{normalized}")) {
            continue;
        }
        let duplicate = match kind {
            CandidateKind::Character => existing.characters.contains(&normalized),
            CandidateKind::Location => existing.locations.contains(&normalized),
            CandidateKind::Item => existing.items.contains(&normalized),
            CandidateKind::Event => false,
        };
        let description = if !entity.description.trim().is_empty() {
            entity.description.trim().to_string()
        } else {
            entity.text("context").unwrap_or_default()
        };
        let payload = match kind {
            CandidateKind::Character => CandidatePayload::Character {
                role: entity.text("role"),
                appearance: entity.text("appearance"),
                personality: entity.text("personality"),
                speech_style: entity.text("speechStyle"),
            },
            CandidateKind::Location => CandidatePayload::Location,
            CandidateKind::Item => CandidatePayload::Item {
                item_type: entity.text("itemType").or_else(|| entity.text("subtype")),
            },
            CandidateKind::Event => continue,
        };
        candidates.push(Candidate {
            kind,
            name,
            description,
            confidence: entity.confidence(),
            duplicate,
            selected: !duplicate,
            chapter_order: input.order,
            payload,
            source,
        });
    }

    for event in result.events {
        let title = event.title.trim().to_string();
        if title.is_empty() {
            continue;
        }
        let normalized = title.to_lowercase();
        if !seen.insert(format!("{:?}:{normalized}", CandidateKind::Event)) {
            continue;
        }
        let duplicate = existing.events.contains(&normalized);
        let chapter_order = event
            .chapter_order
            .unwrap_or(input.order)
            .max(0);
        candidates.push(Candidate {
            kind: CandidateKind::Event,
            name: title,
            description: event.description.trim().to_string(),
            confidence: None,
            duplicate,
            selected: !duplicate,
            chapter_order,
            payload: CandidatePayload::Event {
                event_type: if event.event_type.trim().is_empty() {
                    "event".to_string()
                } else {
                    event.event_type
                },
                timestamp: event.timestamp,
                chapter_order,
                character_names: event.character_names,
            },
            source,
        });
    }

    candidates
}

/// 与后端 `location_filter::location_key_from_normalized` 一致的紧凑地点键：
/// 转半角、小写、去掉空白与包裹标点，只保留字母数字。
fn location_key(name: &str) -> String {
    name.chars()
        .map(|character| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&character) {
                char::from_u32(character as u32 - 0xfee0).unwrap_or(character)
            } else if character == '\u{3000}' {
                ' '
            } else {
                character
            }
        })
        .flat_map(char::to_lowercase)
        .filter(|character| {
            !character.is_whitespace()
                && !matches!(
                    character,
                    '「' | '」'
                        | '『'
                        | '』'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '"'
                        | '\''
                        | '《'
                        | '》'
                        | '〈'
                        | '〉'
                        | '【'
                        | '】'
                        | '['
                        | ']'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                        | '·'
                        | '・'
                )
        })
        .filter(|character| character.is_alphanumeric())
        .collect()
}

/// 合并算法地点与 AI 结果：
/// - 角色 / 物品 / 事件直接用 AI 结果；
/// - 地点取并集，按 [`location_key`] 去重；两边都有时合并为一条，
///   描述优先 AI 的非空描述，否则保留算法描述，来源记为 `算法+AI`。
fn merge_candidates(algorithm: Vec<Candidate>, ai: Vec<Candidate>) -> Vec<Candidate> {
    let mut merged = algorithm;
    for candidate in ai {
        if candidate.kind == CandidateKind::Location {
            let key = location_key(&candidate.name);
            if let Some(existing) = merged.iter_mut().find(|item| {
                item.kind == CandidateKind::Location && location_key(&item.name) == key
            }) {
                existing.source = CandidateSource::AlgorithmAndAi;
                if !candidate.description.trim().is_empty() {
                    existing.description = candidate.description;
                }
                if candidate.confidence.is_some() {
                    existing.confidence = candidate.confidence;
                }
                continue;
            }
        }
        if !merged.iter().any(|item| item.key() == candidate.key()) {
            merged.push(candidate);
        }
    }
    merged
}

fn create_body(
    project_id: &str,
    candidate: &Candidate,
    character_ids: &HashMap<String, String>,
    chapter_id: Option<&str>,
) -> Value {
    match &candidate.payload {
        CandidatePayload::Character {
            role,
            appearance,
            personality,
            speech_style,
        } => api::character_body(
            project_id,
            &candidate.name,
            &candidate.description,
            chapter_id,
            role.as_deref(),
            appearance.as_deref(),
            personality.as_deref(),
            speech_style.as_deref(),
        ),
        CandidatePayload::Location => api::location_body(
            project_id,
            &candidate.name,
            &candidate.description,
            chapter_id,
        ),
        CandidatePayload::Item { item_type } => api::item_body(
            project_id,
            &candidate.name,
            &candidate.description,
            chapter_id,
            item_type.as_deref(),
        ),
        CandidatePayload::Event {
            chapter_order,
            character_names,
            ..
        } => {
            let participants = api::resolve_participants(character_names, character_ids);
            api::event_body(
                project_id,
                &candidate.name,
                &candidate.description,
                *chapter_order,
                &participants,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(name: &str, description: &str, source: CandidateSource) -> Candidate {
        Candidate {
            kind: CandidateKind::Location,
            name: name.to_string(),
            description: description.to_string(),
            confidence: None,
            duplicate: false,
            selected: true,
            chapter_order: 1,
            payload: CandidatePayload::Location,
            source,
        }
    }

    #[test]
    fn location_key_matches_backend_compact_rules() {
        assert_eq!(location_key("圣·玛丽医院"), "圣玛丽医院");
        assert_eq!(location_key("「圣玛丽医院」"), "圣玛丽医院");
        assert_eq!(location_key("Ａ区"), "a区");
        assert_eq!(location_key("（旧） 货市场"), "旧货市场");
    }

    #[test]
    fn merge_combines_punctuation_variants_into_algorithm_and_ai() {
        let algorithm = vec![location("圣·玛丽医院", "算法描述", CandidateSource::Algorithm)];
        let ai = vec![location("圣玛丽医院", "AI 描述", CandidateSource::Ai)];
        let merged = merge_candidates(algorithm, ai);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].source, CandidateSource::AlgorithmAndAi);
        assert_eq!(merged[0].description, "AI 描述");
    }

    #[test]
    fn merge_keeps_algorithm_description_when_ai_empty() {
        let algorithm = vec![location("「城隍庙」", "算法描述", CandidateSource::Algorithm)];
        let ai = vec![location("城隍庙", "", CandidateSource::Ai)];
        let merged = merge_candidates(algorithm, ai);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].source, CandidateSource::AlgorithmAndAi);
        assert_eq!(merged[0].description, "算法描述");
    }

    #[test]
    fn merge_keeps_algorithm_only_and_ai_only_locations() {
        let algorithm = vec![location("青山村", "村", CandidateSource::Algorithm)];
        let ai = vec![location("落霞镇", "镇", CandidateSource::Ai)];
        let merged = merge_candidates(algorithm, ai);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].source, CandidateSource::Algorithm);
        assert_eq!(merged[1].source, CandidateSource::Ai);
    }
}

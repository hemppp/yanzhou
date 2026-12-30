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
//! - 先用 `/ai/scan-characters` 与 `/ai/scan-locations`（算法，不需要 AI 配置）识别
//!   角色 / 显式别名与地点，配置了 AI 时再调 `/ai/scan` 兜底核对并识别物品 / 事件；
//!   角色按 [`character_key`]（与后端 `person_key` 等价）合并、别名取并集，AI 不否决算法；
//! - 别名匹配（`aliasMatches`）转成 Character 候选并入候选列表：命中已有角色时显示
//!   「已有角色 · 补充别名」，写入走 `POST /api/characters/merge-aliases`（只增不删）；
//!   新角色写入走 `POST /api/characters` 并带上 `aliases`；
//! - 正文保存成功后调用 [`track_after_save`]（串行队列，只保留最新内容）维护角色
//!   `chapters` 里的当前章引用，失败静默；
//! - 「保存后自动」由 [`AUTO_AFTER_SAVE`] 这个 `AtomicBool` 控制，默认 **关**，
//!   调用方保存后调用 [`detection_after_save`] 即可（开关关时立即返回）。
//!
//! 状态机由 `RwSignal<DetectionState>` 驱动：
//! `Idle -> Scanning -> Ready -> Saving -> Ready`，错误写入 `state.error`。

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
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
        /// 新别名（去重、去空、已剔除与 name 相同 / 已有别名 / 地点物品同名）。
        aliases: Vec<String>,
        /// 已有角色 id：`Some` → 写入时走 `merge-aliases`；`None` → 新建角色。
        existing_id: Option<String>,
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

    /// 角色候选的新别名（非角色 / 无别名时为空）。
    pub fn character_aliases(&self) -> &[String] {
        match &self.payload {
            CandidatePayload::Character { aliases, .. } => aliases,
            _ => &[],
        }
    }

    /// 角色候选命中的已有角色 id（仅 Character 且 `existing_id` 为 `Some`）。
    pub fn character_existing_id(&self) -> Option<&str> {
        match &self.payload {
            CandidatePayload::Character { existing_id: Some(id), .. } => Some(id.as_str()),
            _ => None,
        }
    }

    /// 已有角色且有可补充的新别名：`duplicate` 但可写入（走 merge-aliases）。
    pub fn can_write_existing(&self) -> bool {
        matches!(
            &self.payload,
            CandidatePayload::Character { existing_id: Some(_), aliases, .. } if !aliases.is_empty()
        )
    }

    /// 复选框是否可用：新候选，或「已有角色 · 补充别名」。
    pub fn selectable(&self) -> bool {
        !self.duplicate || self.can_write_existing()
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
    /// 本次扫描用的纯文本（写入新角色 / 补充别名后 best-effort 跟踪出场章节用）。
    pub plain_text: String,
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

    /// 已勾选且可写入的候选数（新候选 + 「已有角色 · 补充别名」）。
    pub fn selected_count(&self) -> usize {
        self.candidates
            .iter()
            .filter(|candidate| candidate.selected && candidate.selectable())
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
                if candidate.selectable() {
                    candidate.selected = !candidate.selected;
                }
            }
        });
    }

    pub fn select_all(&self) {
        self.state.update(|state| {
            for candidate in state.candidates.iter_mut() {
                if candidate.selectable() {
                    candidate.selected = true;
                }
            }
        });
    }

    pub fn invert(&self) {
        self.state.update(|state| {
            for candidate in state.candidates.iter_mut() {
                if candidate.selectable() {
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

        // 1. 算法先扫角色与地点：不依赖 AI 配置，先展示候选。
        //    两个接口都发；两者都失败才返回错误，单个失败只提示失败方、另一方照常展示。
        let character_request = api::CharacterScanRequest {
            chapter_content: &text,
            chapter_order: input.order,
            existing_characters: Some(&existing.character_refs),
        };
        let char_res = api::scan_characters(&character_request, &project_id).await;
        let loc_res = api::scan_locations(&request, &project_id).await;
        let (algorithm_candidates, algorithm_error) =
            combine_algorithm_results(char_res, loc_res, &existing, &input)?;
        let location_count = algorithm_candidates
            .iter()
            .filter(|candidate| candidate.kind == CandidateKind::Location)
            .count();
        let character_count = algorithm_candidates
            .iter()
            .filter(|candidate| candidate.kind == CandidateKind::Character)
            .count();
        let algorithm_notice = if location_count == 0 && character_count == 0 {
            "未识别到地点或角色，正在核对…".to_string()
        } else {
            format!(
                "算法识别到 {location_count} 个地点、{character_count} 个角色，正在核对…"
            )
        };
        self.state.update(|state| {
            state.chapter_id = Some(input.chapter_id.clone());
            state.chapter_title = input.title.clone();
            state.chapter_order = input.order;
            state.character_ids = existing.character_ids.clone();
            state.candidates = algorithm_candidates.clone();
            state.plain_text = text.clone();
            state.error = algorithm_error.clone();
            state.notice = Some(algorithm_notice);
        });

        // 2. 明确未配置 AI：保留算法地点与角色，明确告知而不报错。
        //    配置读取失败（Unknown）不视为未配置，继续尝试 AI 核对。
        if api::check_ai_availability().await == api::AiAvailability::NotConfigured {
            self.state.update(|state| {
                state.status = ScanStatus::Ready;
                state.notice = Some(AI_UNAVAILABLE_NOTICE.to_string());
            });
            return Ok(());
        }

        // 3. AI 兜底核对：成功则与算法结果合并（角色按 character_key 合并、别名取并集），
        //    失败则保留算法结果。
        self.state.update(|state| {
            state.notice = Some(if location_count == 0 && character_count == 0 {
                "未识别到地点或角色，正在用 AI 核对…".to_string()
            } else {
                format!(
                    "算法识别到 {location_count} 个地点、{character_count} 个角色，正在用 AI 核对…"
                )
            });
        });
        match api::scan(&request, &project_id).await {
            Ok(ai_result) => {
                let ai_alias_matches = ai_result.alias_matches.clone();
                let mut ai_candidates =
                    build_candidates(ai_result, &existing, &input, CandidateSource::Ai);
                for alias in
                    alias_candidates(&ai_alias_matches, &existing, &input, CandidateSource::Ai)
                {
                    push_character_candidate(&mut ai_candidates, alias);
                }
                let mut merged = merge_candidates(algorithm_candidates, ai_candidates);
                resolve_character_alias_ownership(&mut merged, &existing);
                self.state.update(|state| {
                    state.status = ScanStatus::Ready;
                    state.error = algorithm_error.clone();
                    state.candidates = merged;
                    state.notice = Some(state.summary());
                });
            }
            Err(error) => {
                let ai_error = ai_failure_message(&error_reason(&error));
                self.state.update(|state| {
                    state.status = ScanStatus::Ready;
                    state.notice = None;
                    state.error = Some(match algorithm_error.clone() {
                        Some(previous) => format!("{previous}；{ai_error}"),
                        None => ai_error,
                    });
                });
            }
        }
        Ok(())
    }

    // ---- 写入 ----

    pub fn write_selected(&self) {
        let snapshot = self.state.get_untracked();
        if matches!(snapshot.status, ScanStatus::Scanning | ScanStatus::Saving) {
            return;
        }
        let mut selected: Vec<Candidate> = snapshot
            .candidates
            .iter()
            .filter(|candidate| candidate.selected && candidate.selectable())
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
        let plain_text = snapshot.plain_text.clone();
        detector.state.update(|state| {
            state.status = ScanStatus::Saving;
            state.error = None;
            state.notice = None;
        });

        spawn_local(async move {
            let mut created = 0usize;
            let mut merged_candidates = 0usize;
            let mut added_aliases = 0usize;
            let mut character_written = false;
            let mut failed: Vec<String> = Vec::new();
            let mut succeeded: HashSet<String> = HashSet::new();
            let mut changed_kinds: Vec<&'static str> = Vec::new();

            for candidate in selected {
                // 角色：已有角色（existing_id 或运行时 name/别名命中）→ merge-aliases（只增不删）；
                // 否则 → POST /characters（带 aliases 与当前章）。
                if candidate.kind == CandidateKind::Character {
                    if let CharacterWrite::MergeAliases { id, aliases } =
                        character_write_route(&candidate, &character_ids)
                    {
                        match crate::features::entities::characters::merge_aliases(
                            &project_id,
                            Some(&id),
                            None,
                            &aliases,
                        )
                        .await
                        {
                            Ok(result) => {
                                merged_candidates += 1;
                                added_aliases += result.added.len();
                                character_written = true;
                                succeeded.insert(candidate.key());
                                if !changed_kinds.contains(&"characters") {
                                    changed_kinds.push("characters");
                                }
                                for alias in result.added {
                                    let key = character_key(&alias);
                                    if !key.is_empty() {
                                        character_ids.entry(key).or_insert_with(|| id.clone());
                                    }
                                }
                            }
                            Err(error) => failed.push(format!(
                                "角色「{}」：{}",
                                candidate.name, error
                            )),
                        }
                        continue;
                    }
                }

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
                        let slug = candidate.kind.entity_kind().slug();
                        if !changed_kinds.contains(&slug) {
                            changed_kinds.push(slug);
                        }
                        if candidate.kind == CandidateKind::Character {
                            character_written = true;
                            if let Some(id) = value.get("id").and_then(Value::as_str) {
                                let name_key = character_key(&candidate.name);
                                if !name_key.is_empty() {
                                    character_ids
                                        .entry(name_key)
                                        .or_insert_with(|| id.to_string());
                                }
                                for alias in candidate.character_aliases() {
                                    let key = character_key(alias);
                                    if !key.is_empty() {
                                        character_ids
                                            .entry(key)
                                            .or_insert_with(|| id.to_string());
                                    }
                                }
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

            // 新角色 / 补充别名写入后 best-effort 跟踪出场章节（失败静默，不影响写入结果）。
            if should_track_chapter(character_written, chapter_id.as_deref(), &plain_text) {
                if let Ok(result) = crate::features::entities::characters::track_chapter(
                    &project_id,
                    chapter_id.as_deref().unwrap_or_default().trim(),
                    &plain_text,
                )
                .await
                {
                    if track_result_changed(&result) {
                        if !changed_kinds.contains(&"characters") {
                            changed_kinds.push("characters");
                        }
                    }
                }
            }

            let success_text = write_success_text(created, merged_candidates, added_aliases);

            detector.state.update(|state| {
                state.status = ScanStatus::Ready;
                state.character_ids = character_ids;
                state.candidates.retain(|candidate| !succeeded.contains(&candidate.key()));
                if failed.is_empty() {
                    state.error = None;
                    state.notice = Some(success_text.clone());
                } else {
                    let written = created + merged_candidates;
                    state.notice = (written > 0)
                        .then(|| format!("已写入 {written} 个，{} 个失败", failed.len()));
                    state.error = Some(failed.join("；"));
                }
            });

            // 通知已挂载的实体面板 / 地图刷新：它们不会因为面板切走再切回而重挂载，
            // 不派发事件会一直显示旧列表（例如地点管理仍显示 0 项）。
            for kind in changed_kinds {
                crate::features::editor::dispatch_entities_changed(kind);
            }

            if failed.is_empty() {
                push_toast(ToastKind::Success, success_text);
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

/// 出场章节跟踪的串行队列：同一时刻只有一个 `track-chapter` 在途；按章节保存待处理内容，
/// 同一章只接受/处理代次不小于已见代次的内容（低代次旧回调直接丢弃，防止旧正文覆盖新正文；
/// 最新一次保存失败时，上一代成功保存的回调仍会被跟踪），不同章互不覆盖。
#[derive(Debug, Default)]
pub struct TrackQueue {
    busy: bool,
    /// 每章已接受的最大保存代次。
    seen: HashMap<String, u64>,
    /// 待处理内容：chapter_id → (generation, text)。
    pending: BTreeMap<String, (u64, String)>,
}

impl TrackQueue {
    /// 入队：同一章覆盖尚未开始的旧内容并保留代次更大者；低于该章已见代次的旧回调直接丢弃。
    /// 返回 `true` 表示此前空闲、调用方需要启动 worker。
    pub fn enqueue(&mut self, chapter_id: String, generation: u64, text: String) -> bool {
        if let Some(&seen) = self.seen.get(&chapter_id) {
            if generation < seen {
                return false;
            }
        }
        self.seen.insert(chapter_id.clone(), generation);
        self.pending.insert(chapter_id, (generation, text));
        if self.busy {
            false
        } else {
            self.busy = true;
            true
        }
    }

    /// 只记录代次（空正文等本次不跟踪的保存），用于丢弃之后可能晚到的旧代次回调。
    pub fn mark_seen(&mut self, chapter_id: &str, generation: u64) {
        let entry = self.seen.entry(chapter_id.to_string()).or_insert(0);
        if generation > *entry {
            *entry = generation;
        }
    }

    /// worker 取下一条待处理内容（按章节 id 升序，确定性）；没有时把队列标记为空闲并返回 `None`。
    pub fn take(&mut self) -> Option<(String, u64, String)> {
        if let Some(chapter_id) = self.pending.keys().next().cloned() {
            let (generation, text) = self
                .pending
                .remove(&chapter_id)
                .unwrap_or((0, String::new()));
            return Some((chapter_id, generation, text));
        }
        self.busy = false;
        None
    }
}

thread_local! {
    /// 每个项目一条 track 队列：同一时刻只有一个 `track-chapter` 在途，切换项目也不会把
    /// A 项目的正文跟到 B 项目上。
    static TRACK_QUEUES: RefCell<HashMap<String, TrackQueue>> = RefCell::new(HashMap::new());
    /// 按 `(project_id, chapter_id)` 全局单调递增的保存代次（跨页面挂载保留）：
    /// 离开项目重进或路由重建后不会从 1 重新计数，避免 `TrackQueue.seen` 误丢新保存。
    static SAVE_GENERATIONS: RefCell<HashMap<(String, String), u64>> = RefCell::new(HashMap::new());
}

/// 正文保存成功后调用：按角色 `name + aliases` 在正文中的出现，维护角色 `chapters` 里的
/// 当前章引用（`POST /api/characters/track-chapter`）。与「保存后自动扫描」开关无关。
///
/// - 始终触发（不看 AI 配置、不看开关）；内容为 `html_to_text(content)`；
/// - 串行队列按章节保留待处理内容；同章按保存代次判定：低于已见代次的旧回调直接丢弃，
///   同一章较新的成功保存覆盖尚未处理的旧内容，不同章都会跟踪；
/// - 空正文 / 仅空白直接跳过（不增不删），但记录代次以丢弃晚到的旧回调；
/// - 失败静默丢弃（不 toast、不阻断保存）；下一次保存会重新触发；
/// - 有新增或移除时派发 `nm:entities-changed("characters")` 刷新角色面板。
pub fn track_after_save(project_id: &str, chapter_id: &str, generation: u64, content: &str) {
    let chapter_id = chapter_id.trim();
    if chapter_id.is_empty() {
        return;
    }
    let plain = api::html_to_text(content);
    if plain.trim().is_empty() {
        TRACK_QUEUES.with(|queues| {
            if let Some(queue) = queues.borrow_mut().get_mut(project_id) {
                queue.mark_seen(chapter_id, generation);
            }
        });
        return;
    }
    let project_id = project_id.to_string();
    let chapter_id = chapter_id.to_string();
    let start = TRACK_QUEUES.with(|queues| {
        queues
            .borrow_mut()
            .entry(project_id.clone())
            .or_default()
            .enqueue(chapter_id, generation, plain)
    });
    if !start {
        return;
    }
    spawn_local(async move {
        loop {
            let next = TRACK_QUEUES.with(|queues| {
                let mut queues = queues.borrow_mut();
                // 保留队列条目（含每章已见代次），防止队列空闲后晚到的旧代次回调被重新接受。
                queues.get_mut(&project_id)?.take()
            });
            let Some((cid, _generation, text)) = next else {
                break;
            };
            if let Ok(result) =
                crate::features::entities::characters::track_chapter(&project_id, &cid, &text)
                    .await
            {
                if track_result_changed(&result) {
                    crate::features::editor::dispatch_entities_changed("characters");
                }
            }
            // Err：静默丢弃（不 toast、不阻断保存）；下一次保存会重新触发。
        }
    });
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
        // 角色索引使用紧凑键（`character_key`），与 `load_existing` / 后端 `person_key` 一致；
        // 地点/物品/事件沿用原始小写键。
        let dedupe_key = match kind {
            CandidateKind::Character => character_key(&name),
            _ => normalized.clone(),
        };
        if !seen.insert(format!("{kind:?}:{dedupe_key}")) {
            continue;
        }
        let duplicate = match kind {
            CandidateKind::Character => existing.characters.contains(&dedupe_key),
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
            CandidateKind::Character => {
                // 命中已有角色（name 或别名）：解析 existing_id；只保留可补充的新别名。
                let existing_id = if duplicate {
                    existing.character_ids.get(&dedupe_key).cloned()
                } else {
                    None
                };
                let aliases = filter_character_aliases(
                    &name,
                    &entity.string_list("aliases"),
                    existing_id.as_deref(),
                    existing,
                );
                CandidatePayload::Character {
                    role: entity.text("role"),
                    appearance: entity.text("appearance"),
                    personality: entity.text("personality"),
                    speech_style: entity.text("speechStyle"),
                    aliases,
                    existing_id,
                }
            }
            CandidateKind::Location => CandidatePayload::Location,
            CandidateKind::Item => CandidatePayload::Item {
                item_type: entity.text("itemType").or_else(|| entity.text("subtype")),
            },
            CandidateKind::Event => continue,
        };
        // 已有角色只有「有可补充别名」才默认勾选；新候选默认勾选。
        let selected = match &payload {
            CandidatePayload::Character { existing_id, aliases, .. } if duplicate => {
                existing_id.is_some() && !aliases.is_empty()
            }
            _ => !duplicate,
        };
        candidates.push(Candidate {
            kind,
            name,
            description,
            confidence: entity.confidence(),
            duplicate,
            selected,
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
        let chapter_order = event.chapter_order.unwrap_or(input.order).max(0);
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

/// 与后端 `location_filter::location_key_from_normalized` 一致的紧凑键：
/// 转半角、小写、去掉空白与包裹标点，只保留字母数字。
fn location_key(name: &str) -> String {
    api::compact_key(name)
}

/// 角色紧凑键：与后端 `person_key` 等价（复用 `location_key` 的紧凑键实现）。
fn character_key(name: &str) -> String {
    location_key(name)
}

/// 角色别名过滤（前端轻量安全过滤）：
/// 去空、2–20 字、`character_key != character_key(name)`、不在已有角色 name / aliases、
/// 不在 `existing.locations ∪ existing.items`、请求内去重、最多 50 个。
fn filter_character_aliases(
    name: &str,
    raw: &[String],
    existing_id: Option<&str>,
    existing: &ExistingEntities,
) -> Vec<String> {
    let name_key = character_key(name);
    let canonical_key = existing_id
        .and_then(|id| existing.character_refs.iter().find(|reference| reference.id == id))
        .map(|reference| character_key(&reference.name));
    let existing_aliases: &[String] = existing_id
        .and_then(|id| existing.character_aliases.get(id))
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut out: Vec<String> = Vec::new();
    for alias in raw {
        let trimmed = alias.trim();
        let len = trimmed.chars().count();
        if !(2..=20).contains(&len) {
            continue;
        }
        let key = character_key(trimmed);
        if key.is_empty() || key == name_key || canonical_key.as_deref() == Some(key.as_str()) {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if is_location_or_item(&lower, &key, existing) {
            continue;
        }
        if existing_aliases
            .iter()
            .any(|item| item.trim().to_lowercase() == lower || character_key(item) == key)
        {
            continue;
        }
        if out
            .iter()
            .any(|item| item.to_lowercase() == lower || character_key(item) == key)
        {
            continue;
        }
        out.push(trimmed.to_string());
        if out.len() >= 50 {
            break;
        }
    }
    out
}

fn is_location_or_item(lower: &str, key: &str, existing: &ExistingEntities) -> bool {
    existing.locations.contains(lower)
        || existing.items.contains(lower)
        || existing.locations.iter().any(|item| character_key(item) == key)
        || existing.items.iter().any(|item| character_key(item) == key)
}

/// 把 `AliasMatch`（接口形状）转成 Character 候选并并入候选列表。
///
/// - 主名命中已有角色（name 或别名）→ `name = 已有角色规范名`、`duplicate = true`、
///   `existing_id = Some(id)`；否则 `name = primary`、`duplicate = false`；
/// - 别名做前端轻量过滤（非空、2–20 字、≠name、不在已有别名、不在地点/物品同名、去重），
///   为空则丢弃该 match；
/// - `description = context`（trim ≤ 120）；`selected = true`；
/// - 与已有 Character 候选同 `(existing_id or character_key(name))` 时合并别名而非新增。
fn alias_candidates(
    matches: &[api::AliasMatch],
    existing: &ExistingEntities,
    input: &PreparedInput,
    source: CandidateSource,
) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for matched in matches {
        let primary = matched.primary_name.trim();
        if primary.is_empty() {
            continue;
        }
        let key = character_key(primary);
        let existing_id = existing.character_ids.get(&key).cloned();
        let (name, duplicate) = match &existing_id {
            Some(id) => {
                let canonical = existing
                    .character_refs
                    .iter()
                    .find(|reference| &reference.id == id)
                    .map(|reference| reference.name.trim().to_string())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| primary.to_string());
                (canonical, true)
            }
            None => (primary.to_string(), false),
        };
        let aliases =
            filter_character_aliases(&name, &matched.aliases, existing_id.as_deref(), existing);
        if aliases.is_empty() {
            continue;
        }
        let description: String = matched.context.trim().chars().take(120).collect();
        let candidate = Candidate {
            kind: CandidateKind::Character,
            name,
            description,
            confidence: None,
            duplicate,
            selected: true,
            chapter_order: input.order,
            payload: CandidatePayload::Character {
                role: None,
                appearance: None,
                personality: None,
                speech_style: None,
                aliases,
                existing_id,
            },
            source,
        };
        push_character_candidate(&mut out, candidate);
        if out.len() >= 50 {
            break;
        }
    }
    out
}

/// 两个角色候选是否同一角色：两边都有 `existing_id` 时按 id 比，否则按 `character_key(name)`。
fn same_character(a: &Candidate, b: &Candidate) -> bool {
    match (a.character_existing_id(), b.character_existing_id()) {
        (Some(left), Some(right)) => left == right,
        _ => character_key(&a.name) == character_key(&b.name),
    }
}

fn push_unique_alias(aliases: &mut Vec<String>, name: &str, alias: &str) {
    let trimmed = alias.trim();
    let len = trimmed.chars().count();
    if !(2..=20).contains(&len) {
        return;
    }
    let key = character_key(trimmed);
    if key.is_empty() || key == character_key(name) {
        return;
    }
    let lower = trimmed.to_lowercase();
    if aliases
        .iter()
        .any(|item| item.trim().to_lowercase() == lower || character_key(item) == key)
    {
        return;
    }
    if aliases.len() >= 50 {
        return;
    }
    aliases.push(trimmed.to_string());
}

/// 把角色候选并入列表：同角色已存在 → 合并别名（并集），否则新增。
fn push_character_candidate(list: &mut Vec<Candidate>, candidate: Candidate) {
    if let Some(existing) = list
        .iter_mut()
        .find(|item| item.kind == CandidateKind::Character && same_character(item, &candidate))
    {
        merge_character_candidate(existing, &candidate, false);
        return;
    }
    list.push(candidate);
}

/// 合并两条同一角色的候选：
/// - 别名取并集（target 在前、incoming 追加；去重 / 2–20 字 / ≠name / ≤ 50）；
/// - `existing_id`：target 有则保留，否则取 incoming 的；
/// - `duplicate` 任一为 true 即 true；
/// - `selected`：可写（新角色，或已有角色且有别名）→ true，否则取 `!duplicate`；
/// - `prefer_incoming_description`：AI 兜底合并时为 true（AI 非空描述优先）。
fn merge_character_candidate(
    target: &mut Candidate,
    incoming: &Candidate,
    prefer_incoming_description: bool,
) {
    let (incoming_aliases, incoming_id) = match &incoming.payload {
        CandidatePayload::Character { aliases, existing_id, .. } => {
            (aliases.clone(), existing_id.clone())
        }
        _ => (Vec::new(), None),
    };
    if !incoming.description.trim().is_empty()
        && (prefer_incoming_description || target.description.trim().is_empty())
    {
        target.description = incoming.description.clone();
    }
    if incoming.confidence.is_some() {
        target.confidence = incoming.confidence;
    }
    if target.source != incoming.source {
        target.source = CandidateSource::AlgorithmAndAi;
    }
    let target_name = target.name.clone();
    let writable = match &mut target.payload {
        CandidatePayload::Character { aliases, existing_id, .. } => {
            if existing_id.is_none() {
                *existing_id = incoming_id;
            }
            for alias in incoming_aliases {
                push_unique_alias(aliases, &target_name, &alias);
            }
            existing_id.is_none() || !aliases.is_empty()
        }
        _ => true,
    };
    target.duplicate = target.duplicate || incoming.duplicate;
    target.selected = if writable { true } else { !target.duplicate };
}

/// 合并算法与 AI 结果：
/// - 角色按 `character_key`（或同一 `existing_id`）匹配；两边都有时合并为一条：来源 `算法+AI`、
///   别名取并集（算法在前）、描述优先 AI 的非空描述、置信度优先 AI、`existing_id` 算法有则保留；
///   AI 不否决算法；
/// - 地点按 `location_key` 去重合并（现状）；
/// - 物品 / 事件：AI 结果去重后补入。
fn merge_candidates(algorithm: Vec<Candidate>, ai: Vec<Candidate>) -> Vec<Candidate> {
    let mut merged = algorithm;
    for candidate in ai {
        if candidate.kind == CandidateKind::Character {
            let key = character_key(&candidate.name);
            let same_existing = |item: &Candidate| match (
                item.character_existing_id(),
                candidate.character_existing_id(),
            ) {
                (Some(left), Some(right)) => left == right,
                _ => false,
            };
            if let Some(existing) = merged.iter_mut().find(|item| {
                item.kind == CandidateKind::Character
                    && (character_key(&item.name) == key || same_existing(item))
            }) {
                merge_character_candidate(existing, &candidate, true);
                continue;
            }
        }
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

/// 角色别名全局归属：在合并后的角色候选上，结合已有角色（name + aliases）、候选主名与
/// `existing_id` 对应角色，重建别名归属表（`character_key` 紧凑键）。
///
/// 顺序：已有角色 → 候选主名（算法在前、AI 在后）→ 各候选别名（按候选顺序）。
/// 同一别名已归属其他角色时，后出现者的该别名被丢弃；确定性。
fn resolve_character_alias_ownership(candidates: &mut [Candidate], existing: &ExistingEntities) {
    let mut owners: HashMap<String, String> = HashMap::new();
    let claim = |owners: &mut HashMap<String, String>, key: &str, owner: &str| {
        if !key.is_empty() {
            owners
                .entry(key.to_string())
                .or_insert_with(|| owner.to_string());
        }
    };
    // 已有角色：name + aliases 归其 id。
    for reference in &existing.character_refs {
        let owner = format!("id:{}", reference.id);
        claim(&mut owners, &character_key(&reference.name), &owner);
        for alias in &reference.aliases {
            claim(&mut owners, &character_key(alias), &owner);
        }
    }
    // 候选主名先占位，避免被其他角色的别名占用。
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.kind == CandidateKind::Character)
    {
        let owner = character_owner(candidate);
        claim(&mut owners, &character_key(&candidate.name), &owner);
    }
    // 各候选别名：冲突则丢弃后出现者；别名被丢弃导致已有角色无可补充别名时取消勾选。
    for candidate in candidates
        .iter_mut()
        .filter(|candidate| candidate.kind == CandidateKind::Character)
    {
        let owner = character_owner(candidate);
        let duplicate = candidate.duplicate;
        let existing_id = candidate.character_existing_id().map(str::to_string);
        let mut dropped = false;
        let mut has_alias = false;
        if let CandidatePayload::Character { aliases, .. } = &mut candidate.payload {
            let before = aliases.len();
            aliases.retain(|alias| {
                let key = character_key(alias);
                if key.is_empty() {
                    return false;
                }
                match owners.get(&key) {
                    Some(current) if current != &owner => false,
                    Some(_) => true,
                    None => {
                        owners.insert(key, owner.clone());
                        true
                    }
                }
            });
            dropped = aliases.len() != before;
            has_alias = !aliases.is_empty();
        }
        if dropped {
            candidate.selected = if duplicate {
                existing_id.is_some() && has_alias
            } else {
                !duplicate
            };
        }
    }
}

/// 角色候选的归属标识：已有角色按 id，新角色按紧凑名。
fn character_owner(candidate: &Candidate) -> String {
    match candidate.character_existing_id() {
        Some(id) => format!("id:{id}"),
        None => format!("name:{}", character_key(&candidate.name)),
    }
}

/// 未配置 AI 时的提示（保留算法识别结果）。
pub const AI_UNAVAILABLE_NOTICE: &str =
    "未配置 AI：已用算法识别地点和角色；配置 AI 后可识别物品 / 事件并兜底核对";

fn ai_failure_message(reason: &str) -> String {
    format!("AI 核对失败：{reason}（已保留算法识别的地点和角色）")
}

fn error_reason(error: &crate::services::ApiError) -> String {
    if error.message.trim().is_empty() {
        error.to_string()
    } else {
        error.message.trim().to_string()
    }
}

/// 合并两个算法接口的结果：两者都失败返回第一个错误（角色接口在前），单个失败只提示失败方。
fn combine_algorithm_results(
    char_res: Result<ScanResult, crate::services::ApiError>,
    loc_res: Result<ScanResult, crate::services::ApiError>,
    existing: &ExistingEntities,
    input: &PreparedInput,
) -> Result<(Vec<Candidate>, Option<String>), crate::services::ApiError> {
    if char_res.is_err() && loc_res.is_err() {
        return Err(char_res.err().expect("checked is_err"));
    }
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut alias_candidates_list: Vec<Candidate> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    match char_res {
        Ok(result) => {
            let alias_matches = result.alias_matches.clone();
            candidates.extend(build_candidates(
                result,
                existing,
                input,
                CandidateSource::Algorithm,
            ));
            alias_candidates_list.extend(alias_candidates(
                &alias_matches,
                existing,
                input,
                CandidateSource::Algorithm,
            ));
        }
        Err(error) => errors.push(format!("角色识别失败：{}", error_reason(&error))),
    }
    match loc_res {
        Ok(result) => candidates.extend(build_candidates(
            result,
            existing,
            input,
            CandidateSource::Algorithm,
        )),
        Err(error) => errors.push(format!("地点识别失败：{}", error_reason(&error))),
    }
    for alias in alias_candidates_list {
        push_character_candidate(&mut candidates, alias);
    }
    resolve_character_alias_ownership(&mut candidates, existing);
    Ok((candidates, (!errors.is_empty()).then(|| errors.join("；"))))
}

/// `track-chapter` 结果是否改动了任何角色的出场章节（added/removed 非空）。
fn track_result_changed(result: &crate::features::entities::characters::TrackChapterResult) -> bool {
    !result.added.is_empty() || !result.removed.is_empty()
}

/// 写入新角色 / 补充别名后是否需要跟踪出场章节。
fn should_track_chapter(character_written: bool, chapter_id: Option<&str>, plain_text: &str) -> bool {
    character_written
        && chapter_id.is_some_and(|id| !id.trim().is_empty())
        && !plain_text.trim().is_empty()
}

/// 写入成功提示文案。
///
/// `added_aliases` 是 `merge-aliases` 实际新增的别名数（`result.added.len()`），
/// 不是合并的候选数；`merged_candidates` 只在「合并成功但别名都已存在」时用于提示。
fn write_success_text(created: usize, merged_candidates: usize, added_aliases: usize) -> String {
    if created == 0 && added_aliases > 0 {
        format!("已补充 {added_aliases} 个别名")
    } else if created > 0 && added_aliases > 0 {
        format!("已写入 {created} 个实体，补充 {added_aliases} 个别名")
    } else if created > 0 {
        format!("已写入 {created} 个实体")
    } else if merged_candidates > 0 {
        "别名已是最新，未新增".to_string()
    } else {
        "已写入 0 个实体".to_string()
    }
}

/// 按 `(project_id, chapter_id)` 全局单调分配保存代次：同一章每次保存启动时递增并返回本次代次；
/// 代次保存在 thread_local，离开项目重进或路由重建后仍单调递增（不会回到 1，避免被
/// `TrackQueue.seen` 误丢）；不同章节互不影响。代次随成功回调交给 `TrackQueue` 按章节判定。
pub(crate) fn next_save_generation(project_id: &str, chapter_id: &str) -> u64 {
    SAVE_GENERATIONS.with(|generations| {
        let mut generations = generations.borrow_mut();
        let entry = generations
            .entry((project_id.to_string(), chapter_id.to_string()))
            .or_insert(0);
        *entry += 1;
        *entry
    })
}

/// 角色候选的写入路由：已有角色（existing_id 或运行时 name/别名命中）且有别名 → `merge-aliases`；
/// 否则 → 新建角色（`POST /api/characters` 带 aliases）。
#[derive(Debug, Clone, PartialEq, Eq)]
enum CharacterWrite {
    MergeAliases { id: String, aliases: Vec<String> },
    Create,
}

fn character_write_route(
    candidate: &Candidate,
    character_ids: &HashMap<String, String>,
) -> CharacterWrite {
    let aliases = candidate.character_aliases().to_vec();
    let existing_id = candidate
        .character_existing_id()
        .map(str::to_string)
        .or_else(|| {
            character_ids
                .get(&character_key(&candidate.name))
                .cloned()
        });
    match existing_id {
        Some(id) if !aliases.is_empty() => CharacterWrite::MergeAliases { id, aliases },
        _ => CharacterWrite::Create,
    }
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
            aliases,
            ..
        } => api::character_body(
            project_id,
            &candidate.name,
            &candidate.description,
            chapter_id,
            role.as_deref(),
            appearance.as_deref(),
            personality.as_deref(),
            speech_style.as_deref(),
            aliases,
        ),
        CandidatePayload::Location => {
            api::location_body(project_id, &candidate.name, &candidate.description, chapter_id)
        }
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
    use crate::features::entities::characters::{TrackChapterResult, TrackedCharacter};
    use serde_json::json;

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

    #[allow(clippy::too_many_arguments)]
    fn character(
        name: &str,
        description: &str,
        aliases: &[&str],
        existing_id: Option<&str>,
        duplicate: bool,
        selected: bool,
        source: CandidateSource,
    ) -> Candidate {
        Candidate {
            kind: CandidateKind::Character,
            name: name.to_string(),
            description: description.to_string(),
            confidence: None,
            duplicate,
            selected,
            chapter_order: 1,
            payload: CandidatePayload::Character {
                role: None,
                appearance: None,
                personality: None,
                speech_style: None,
                aliases: aliases.iter().map(|alias| alias.to_string()).collect(),
                existing_id: existing_id.map(str::to_string),
            },
            source,
        }
    }

    fn existing_index(names: &[(&str, &str, &[&str])]) -> ExistingEntities {
        let mut index = ExistingEntities::default();
        for (id, name, aliases) in names {
            let lower = character_key(name);
            index.characters.insert(lower.clone());
            index.character_ids.insert(lower, id.to_string());
            let mut alias_keys = Vec::new();
            for alias in aliases.iter() {
                let key = character_key(alias);
                index.characters.insert(key.clone());
                index
                    .character_ids
                    .entry(key.clone())
                    .or_insert_with(|| id.to_string());
                alias_keys.push(key);
            }
            index.character_aliases.insert(id.to_string(), alias_keys);
            index.character_refs.push(api::CharacterRef {
                id: id.to_string(),
                name: name.to_string(),
                aliases: aliases.iter().map(|alias| alias.to_string()).collect(),
            });
        }
        index
    }

    fn input() -> PreparedInput {
        PreparedInput {
            chapter_id: "ch-1".into(),
            content: String::new(),
            title: "第一章".into(),
            order: 1,
        }
    }

    // ---- F1：character_key 与后端 person_key 等价 ----

    #[test]
    fn character_key_matches_backend_person_key_compact_rules() {
        assert_eq!(character_key("陈·默"), "陈默");
        assert_eq!(character_key("「陈默」"), "陈默");
        assert_eq!(character_key(" 阿 默 "), "阿默");
        assert_eq!(character_key("Ａlice"), "alice");
        assert_eq!(character_key("（陈默）"), "陈默");
        // 地点键行为不回归。
        assert_eq!(location_key("圣·玛丽医院"), "圣玛丽医院");
        assert_eq!(location_key("「圣玛丽医院」"), "圣玛丽医院");
        assert_eq!(location_key("Ａ区"), "a区");
        assert_eq!(location_key("（旧） 货市场"), "旧货市场");
    }

    // ---- F2：build_candidates / alias_candidates ----

    #[test]
    fn build_candidates_character_aliases_and_existing_id() {
        let mut existing = existing_index(&[("c-1", "陈默", &["默哥"])]);
        existing.locations.insert("玄毒山脉".into());
        existing.items.insert("玉佩".into());
        let result: ScanResult = serde_json::from_value(json!({
            "entities": [
                {
                    "type": "character",
                    "name": "陈默",
                    "description": "陈默推开门",
                    "aliases": ["默哥", "阿默", "陈默", "玄毒山脉", "玉佩", "默", "阿默"]
                },
                {
                    "type": "character",
                    "name": "林疏",
                    "description": "林疏站在廊下",
                    "aliases": ["阿疏", "林疏", "玄毒山脉"]
                },
                { "type": "character", "name": "默哥", "description": "默哥笑了" }
            ]
        }))
        .unwrap();
        let candidates = build_candidates(result, &existing, &input(), CandidateSource::Algorithm);
        assert_eq!(candidates.len(), 3);

        // 已有角色「陈默」：别名只剩「阿默」（已有别名 / 主名 / 地点物品同名 / 1 字 / 重复都被剔除）。
        assert!(candidates[0].duplicate);
        assert_eq!(candidates[0].character_existing_id(), Some("c-1"));
        assert_eq!(candidates[0].character_aliases(), &["阿默".to_string()]);
        assert!(candidates[0].selected);
        assert!(candidates[0].can_write_existing());
        assert!(candidates[0].selectable());

        // 新角色「林疏」：别名过滤掉主名与地点同名。
        assert!(!candidates[1].duplicate);
        assert_eq!(candidates[1].character_existing_id(), None);
        assert_eq!(candidates[1].character_aliases(), &["阿疏".to_string()]);
        assert!(candidates[1].selected);

        // 已有角色的别名「默哥」：duplicate、existing_id 解析到 c-1，没有新别名 → 不可写不勾选。
        assert!(candidates[2].duplicate);
        assert_eq!(candidates[2].character_existing_id(), Some("c-1"));
        assert!(candidates[2].character_aliases().is_empty());
        assert!(!candidates[2].selected);
        assert!(!candidates[2].can_write_existing());
        assert!(!candidates[2].selectable());
    }

    #[test]
    fn alias_candidates_resolve_existing_canonical_name_and_filter_aliases() {
        let mut existing = existing_index(&[("c-1", "陈默", &["默哥"])]);
        existing.locations.insert("玄毒山脉".into());
        existing.items.insert("玉佩".into());
        let matches = vec![
            api::AliasMatch {
                primary_name: " 陈默 ".into(),
                aliases: vec![
                    "默哥".into(),
                    "陈默".into(),
                    "  ".into(),
                    "阿默".into(),
                    "玄毒山脉".into(),
                    "玉佩".into(),
                    "默".into(),
                    "阿默".into(),
                ],
                context: "陈默，人称默哥".into(),
            },
            api::AliasMatch {
                primary_name: "默哥".into(),
                aliases: vec!["陈哥".into()],
                context: "别名命中已有角色".into(),
            },
            api::AliasMatch {
                primary_name: "新人".into(),
                aliases: vec!["阿新".into()],
                context: "新人又叫阿新".into(),
            },
            api::AliasMatch {
                primary_name: "  ".into(),
                aliases: vec!["无效".into()],
                context: String::new(),
            },
            api::AliasMatch {
                primary_name: "林疏".into(),
                aliases: vec!["林疏".into()],
                context: "别名等于主名".into(),
            },
        ];
        let out = alias_candidates(&matches, &existing, &input(), CandidateSource::Algorithm);
        assert_eq!(out.len(), 2);

        // 「陈默」与「默哥」两条都归到已有角色 c-1：规范名、existing_id、别名并集只剩 阿默 / 陈哥。
        assert_eq!(out[0].name, "陈默");
        assert_eq!(out[0].character_existing_id(), Some("c-1"));
        assert!(out[0].duplicate);
        assert_eq!(
            out[0].character_aliases(),
            &["阿默".to_string(), "陈哥".to_string()]
        );
        assert!(out[0].selected);
        assert_eq!(out[0].description, "陈默，人称默哥");

        // 「新人」是新角色候选：无 existing_id、不 duplicate、默认勾选。
        assert_eq!(out[1].name, "新人");
        assert_eq!(out[1].character_existing_id(), None);
        assert!(!out[1].duplicate);
        assert_eq!(out[1].character_aliases(), &["阿新".to_string()]);
        assert!(out[1].selected);
        // 「林疏」别名等于主名 → 过滤后为空 → 整条丢弃；空主名丢弃。
        assert!(out.iter().all(|candidate| candidate.name != "林疏"));
    }

    #[test]
    fn alias_candidates_merge_into_existing_entity_candidate_instead_of_adding() {
        let existing = existing_index(&[]);
        let result: ScanResult = serde_json::from_value(json!({
            "entities": [
                { "type": "character", "name": "陈默", "description": "陈默推开门", "aliases": ["默哥"] }
            ],
            "aliasMatches": [
                { "primaryName": "陈默", "aliases": ["默哥", "阿默"], "context": "陈默人称阿默" }
            ]
        }))
        .unwrap();
        let mut candidates = build_candidates(result, &existing, &input(), CandidateSource::Algorithm);
        for alias in alias_candidates(&[], &existing, &input(), CandidateSource::Algorithm) {
            push_character_candidate(&mut candidates, alias);
        }
        // 别名候选与实体候选同名 → 合并，不新增。
        let alias_list = vec![api::AliasMatch {
            primary_name: "陈默".into(),
            aliases: vec!["默哥".into(), "阿默".into()],
            context: "陈默人称阿默".into(),
        }];
        for alias in alias_candidates(&alias_list, &existing, &input(), CandidateSource::Algorithm) {
            push_character_candidate(&mut candidates, alias);
        }
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            candidates[0].character_aliases(),
            &["默哥".to_string(), "阿默".to_string()]
        );
        assert!(candidates[0].selected);
    }

    // ---- F3：merge_candidates ----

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

    #[test]
    fn merge_characters_by_character_key_unions_aliases_and_ai_never_vetoes() {
        let algorithm = vec![
            character(
                "陈·默",
                "算法描述",
                &["默哥"],
                Some("c-1"),
                true,
                true,
                CandidateSource::Algorithm,
            ),
            character(
                "苏晚",
                "只在算法里",
                &[],
                None,
                false,
                true,
                CandidateSource::Algorithm,
            ),
        ];
        let ai = vec![
            character(
                "陈默",
                "AI 描述",
                &["阿默", "默哥", "陈默"],
                Some("c-1"),
                true,
                true,
                CandidateSource::Ai,
            ),
            character(
                "林疏",
                "只在 AI 里",
                &["冷面书生"],
                None,
                false,
                true,
                CandidateSource::Ai,
            ),
        ];
        let merged = merge_candidates(algorithm, ai);
        assert_eq!(merged.len(), 3);
        // 紧凑键相同 → 合并为一条：来源 算法+AI、描述 AI 优先、别名算法在前 + AI 追加。
        assert_eq!(merged[0].name, "陈·默");
        assert_eq!(merged[0].source, CandidateSource::AlgorithmAndAi);
        assert_eq!(merged[0].description, "AI 描述");
        assert_eq!(merged[0].character_existing_id(), Some("c-1"));
        assert_eq!(
            merged[0].character_aliases(),
            &["默哥".to_string(), "阿默".to_string()]
        );
        assert!(merged[0].selected);
        // 算法独有角色保留（AI 不否决），AI 独有角色补入。
        assert_eq!(merged[1].name, "苏晚");
        assert_eq!(merged[1].source, CandidateSource::Algorithm);
        assert_eq!(merged[2].name, "林疏");
        assert_eq!(merged[2].source, CandidateSource::Ai);
    }

    #[test]
    fn merge_character_keeps_algorithm_existing_id_and_selected_rules() {
        // 算法只给实体行（无 existing_id），AI 给别名行（existing_id Some）→ 合并为 existing_id Some。
        let algorithm = vec![character(
            "陈默",
            "算法",
            &[],
            None,
            false,
            true,
            CandidateSource::Algorithm,
        )];
        let ai = vec![character(
            "陈默",
            "AI 别名",
            &["阿默"],
            Some("c-1"),
            true,
            true,
            CandidateSource::Ai,
        )];
        let merged = merge_candidates(algorithm, ai);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].character_existing_id(), Some("c-1"));
        assert_eq!(merged[0].character_aliases(), &["阿默".to_string()]);
        assert!(merged[0].duplicate);
        assert!(merged[0].selected);

        // 算法有 existing_id、AI 没有 → 保留算法的。
        let algorithm = vec![character(
            "陈默",
            "算法",
            &["默哥"],
            Some("c-1"),
            true,
            true,
            CandidateSource::Algorithm,
        )];
        let ai = vec![character(
            "陈默",
            "AI",
            &[],
            None,
            false,
            true,
            CandidateSource::Ai,
        )];
        let merged = merge_candidates(algorithm, ai);
        assert_eq!(merged[0].character_existing_id(), Some("c-1"));
        assert_eq!(merged[0].character_aliases(), &["默哥".to_string()]);
        assert!(merged[0].selected);

        // 已有角色但没有任何可补别名 → 不可写、不勾选。
        let algorithm = vec![character(
            "陈默",
            "算法",
            &[],
            Some("c-1"),
            true,
            false,
            CandidateSource::Algorithm,
        )];
        let ai = vec![character(
            "陈默",
            "AI",
            &[],
            None,
            true,
            false,
            CandidateSource::Ai,
        )];
        let merged = merge_candidates(algorithm, ai);
        assert!(!merged[0].can_write_existing());
        assert!(!merged[0].selectable());
        assert!(!merged[0].selected);
    }

    #[test]
    fn merge_keeps_items_and_events_ai_results_without_regression() {
        let item = |name: &str, source: CandidateSource| Candidate {
            kind: CandidateKind::Item,
            name: name.to_string(),
            description: String::new(),
            confidence: None,
            duplicate: false,
            selected: true,
            chapter_order: 1,
            payload: CandidatePayload::Item { item_type: None },
            source,
        };
        let merged = merge_candidates(vec![item("玉佩", CandidateSource::Ai)], vec![item("玉佩", CandidateSource::Ai)]);
        assert_eq!(merged.len(), 1);
    }

    // ---- F4：写入路由 / 选择过滤 / track 条件 ----

    #[test]
    fn character_write_route_merges_existing_and_creates_new() {
        let ids: HashMap<String, String> = [("陈默".to_string(), "c-1".to_string())]
            .into_iter()
            .collect();
        // 新角色 → create（body 带 aliases）。
        let new_char = character(
            "林疏",
            "",
            &["阿疏"],
            None,
            false,
            true,
            CandidateSource::Algorithm,
        );
        assert_eq!(character_write_route(&new_char, &ids), CharacterWrite::Create);
        // 已有角色（existing_id）→ merge-aliases，不 create。
        let existing_char = character(
            "陈默",
            "",
            &["阿默"],
            Some("c-1"),
            true,
            true,
            CandidateSource::Algorithm,
        );
        assert_eq!(
            character_write_route(&existing_char, &ids),
            CharacterWrite::MergeAliases {
                id: "c-1".into(),
                aliases: vec!["阿默".into()],
            }
        );
        // 运行时 name/别名命中（payload 无 existing_id）→ 也走 merge-aliases。
        let runtime_hit = character(
            "陈默",
            "",
            &["阿默"],
            None,
            true,
            true,
            CandidateSource::Algorithm,
        );
        assert_eq!(
            character_write_route(&runtime_hit, &ids),
            CharacterWrite::MergeAliases {
                id: "c-1".into(),
                aliases: vec!["阿默".into()],
            }
        );
        // 别名候选选中但无新别名 → 不可写、不勾选。
        let alias_only = character(
            "陈默",
            "",
            &[],
            Some("c-1"),
            true,
            true,
            CandidateSource::Algorithm,
        );
        assert!(!alias_only.can_write_existing());
        assert!(!alias_only.selectable());
    }

    #[test]
    fn selected_count_allows_supplement_aliases_only_when_writable() {
        let state = DetectionState {
            candidates: vec![
                character(
                    "陈默",
                    "",
                    &["阿默"],
                    Some("c-1"),
                    true,
                    true,
                    CandidateSource::Algorithm,
                ),
                character(
                    "陈默",
                    "",
                    &[],
                    Some("c-1"),
                    true,
                    true,
                    CandidateSource::Algorithm,
                ),
                character(
                    "林疏",
                    "",
                    &[],
                    None,
                    false,
                    true,
                    CandidateSource::Algorithm,
                ),
                location("青山村", "", CandidateSource::Algorithm),
            ],
            ..DetectionState::default()
        };
        // 新角色 1 + 地点 1 + 补充别名 1 = 3；不可写的已有角色候选不计。
        assert_eq!(state.selected_count(), 3);
        assert_eq!(state.new_counts(), [1, 1, 0, 0]);
        assert_eq!(
            state.summary(),
            "发现 1 个新角色、1 个新地点、0 个新物品、0 个新事件"
        );
    }

    #[test]
    fn track_after_write_only_when_character_written_with_chapter_and_text() {
        assert!(should_track_chapter(true, Some("ch-1"), "陈默推开门"));
        assert!(!should_track_chapter(false, Some("ch-1"), "陈默推开门"));
        assert!(!should_track_chapter(true, None, "陈默推开门"));
        assert!(!should_track_chapter(true, Some("  "), "陈默推开门"));
        assert!(!should_track_chapter(true, Some("ch-1"), "  "));
    }

    // ---- F5：create_body ----

    #[test]
    fn create_body_writes_character_aliases() {
        let candidate = character(
            "陈默",
            "陈默推开门",
            &["默哥", "阿默"],
            None,
            false,
            true,
            CandidateSource::Algorithm,
        );
        let body = create_body("project", &candidate, &HashMap::new(), Some("ch-1"));
        assert_eq!(body["aliases"], json!(["默哥", "阿默"]));
        assert_eq!(body["chapters"], json!(["ch-1"]));
        assert_eq!(body["name"], json!("陈默"));
        // 写入请求体不带任何来源/渠道识别标签。
        assert!(body.get("tags").is_none());
    }

    #[test]
    fn create_body_never_writes_source_tags() {
        for source in [
            CandidateSource::Algorithm,
            CandidateSource::Ai,
            CandidateSource::AlgorithmAndAi,
        ] {
            let candidate =
                character("小少年", "小少年坐在巨石上", &[], None, false, true, source);
            let body = create_body("project", &candidate, &HashMap::new(), Some("ch-1"));
            assert!(body.get("tags").is_none(), "source {source:?} wrote tags");

            let loc = location("玄毒山脉", "玄毒山脉", source);
            let body = create_body("project", &loc, &HashMap::new(), Some("ch-1"));
            assert!(body.get("tags").is_none(), "source {source:?} wrote tags");
        }
    }

    // ---- F6：扫描流程（算法角色 + 地点 / 单失败 / 双失败 / 文案） ----

    #[test]
    fn algorithm_scan_keeps_characters_and_locations_without_ai() {
        let existing = existing_index(&[]);
        let char_result: ScanResult = serde_json::from_value(json!({
            "entities": [
                { "type": "character", "name": "陈默", "description": "陈默推开门", "aliases": ["默哥"] }
            ],
            "aliasMatches": [
                { "primaryName": "陈默", "aliases": ["阿默"], "context": "陈默人称阿默" }
            ]
        }))
        .unwrap();
        let loc_result: ScanResult = serde_json::from_value(json!({
            "entities": [
                { "type": "location", "name": "青山村", "description": "村" }
            ]
        }))
        .unwrap();
        let (candidates, error) =
            combine_algorithm_results(Ok(char_result), Ok(loc_result), &existing, &input()).unwrap();
        assert!(error.is_none());
        // 角色实体 + 别名匹配合并为一条（别名并集），地点保留。
        let names: Vec<(&str, CandidateKind)> = candidates
            .iter()
            .map(|candidate| (candidate.name.as_str(), candidate.kind))
            .collect();
        assert_eq!(
            names,
            vec![
                ("陈默", CandidateKind::Character),
                ("青山村", CandidateKind::Location),
            ]
        );
        assert_eq!(
            candidates[0].character_aliases(),
            &["默哥".to_string(), "阿默".to_string()]
        );
        assert_eq!(
            AI_UNAVAILABLE_NOTICE,
            "未配置 AI：已用算法识别地点和角色；配置 AI 后可识别物品 / 事件并兜底核对"
        );
    }

    #[test]
    fn algorithm_scan_single_failure_keeps_other_and_both_failure_returns_first_error() {
        let existing = existing_index(&[]);
        let loc_result: ScanResult = serde_json::from_value(json!({
            "entities": [
                { "type": "location", "name": "青山村", "description": "村" }
            ]
        }))
        .unwrap();
        let err = || crate::services::ApiError {
            status: 500,
            code: "X".into(),
            message: "接口挂了".into(),
        };
        // 角色失败、地点成功 → 展示地点并提示角色失败。
        let (candidates, error) =
            combine_algorithm_results(Err(err()), Ok(loc_result), &existing, &input()).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].kind, CandidateKind::Location);
        assert_eq!(error.as_deref(), Some("角色识别失败：接口挂了"));

        // 地点失败、角色成功 → 展示角色并提示地点失败。
        let char_result: ScanResult = serde_json::from_value(json!({
            "entities": [
                { "type": "character", "name": "陈默", "description": "陈默推开门" }
            ]
        }))
        .unwrap();
        let (candidates, error) =
            combine_algorithm_results(Ok(char_result), Err(err()), &existing, &input()).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].kind, CandidateKind::Character);
        assert_eq!(error.as_deref(), Some("地点识别失败：接口挂了"));

        // 两者都失败 → 返回第一个错误（角色接口）。
        let error = combine_algorithm_results(Err(err()), Err(err()), &existing, &input())
            .expect_err("both failed");
        assert_eq!(error.message, "接口挂了");
        assert_eq!(
            ai_failure_message("超时"),
            "AI 核对失败：超时（已保留算法识别的地点和角色）"
        );
    }

    // ---- F7：track 串行队列 ----

    #[test]
    fn track_queue_keeps_latest_and_runs_serially() {
        let mut queue = TrackQueue::default();
        assert!(queue.enqueue("ch-1".into(), 1, "旧内容".into()));
        // 在途期间再次入队：不启动新 worker，只把 pending 覆盖为最新一份。
        assert!(!queue.enqueue("ch-1".into(), 2, "新内容".into()));
        assert!(!queue.enqueue("ch-1".into(), 3, "最新内容".into()));
        assert_eq!(
            queue.take(),
            Some(("ch-1".to_string(), 3, "最新内容".to_string()))
        );
        // 取空后队列空闲，下一次入队重新启动 worker。
        assert_eq!(queue.take(), None);
        assert!(queue.enqueue("ch-2".into(), 1, "下一章".into()));
        assert_eq!(
            queue.take(),
            Some(("ch-2".to_string(), 1, "下一章".to_string()))
        );
        assert_eq!(queue.take(), None);
    }

    #[test]
    fn track_result_changed_only_when_added_or_removed_non_empty() {
        let empty = TrackChapterResult::default();
        assert!(!track_result_changed(&empty));
        let added = TrackChapterResult {
            added: vec![TrackedCharacter {
                id: "c-1".into(),
                name: "陈默".into(),
            }],
            removed: Vec::new(),
        };
        assert!(track_result_changed(&added));
        let removed = TrackChapterResult {
            added: Vec::new(),
            removed: vec![TrackedCharacter {
                id: "c-1".into(),
                name: "陈默".into(),
            }],
        };
        assert!(track_result_changed(&removed));
    }

    // ---- 审查 P2-4：已有角色查重统一用紧凑键（character_key） ----

    #[test]
    fn compact_key_matches_existing_characters_with_punctuation_and_fullwidth() {
        let existing = existing_index(&[
            ("c-1", "陈·默", &["默哥"]),
            ("c-2", "Ｃｈｅｎ", &["Boss"]),
        ]);
        let result: ScanResult = serde_json::from_value(json!({
            "entities": [
                {
                    "type": "character",
                    "name": "陈默",
                    "description": "陈默推开门",
                    "aliases": ["夜行者", "默哥"]
                },
                {
                    "type": "character",
                    "name": "Chen",
                    "description": "Chen 站在门口",
                    "aliases": ["Boss", "Old Chen"]
                }
            ]
        }))
        .unwrap();
        let candidates = build_candidates(result, &existing, &input(), CandidateSource::Ai);
        assert_eq!(candidates.len(), 2);

        // 已有「陈·默」，AI 返回「陈默」：判 duplicate、拿到 existing_id，不重复新建。
        assert!(candidates[0].duplicate);
        assert_eq!(candidates[0].character_existing_id(), Some("c-1"));
        assert_eq!(candidates[0].character_aliases(), &["夜行者".to_string()]);
        assert!(candidates[0].selected);

        // 已有全角「Ｃｈｅｎ」，AI 返回半角「Chen」：同样判 duplicate 且只补新别名。
        assert!(candidates[1].duplicate);
        assert_eq!(candidates[1].character_existing_id(), Some("c-2"));
        assert_eq!(candidates[1].character_aliases(), &["Old Chen".to_string()]);
        assert!(candidates[1].selected);

        // aliasMatches 的 primaryName 用紧凑键解析到已有角色，规范展示名保留「陈·默」。
        let aliases = alias_candidates(
            &[api::AliasMatch {
                primary_name: "陈默".into(),
                aliases: vec!["阿默".into()],
                context: "陈默，人称阿默".into(),
            }],
            &existing,
            &input(),
            CandidateSource::Ai,
        );
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].name, "陈·默");
        assert!(aliases[0].duplicate);
        assert_eq!(aliases[0].character_existing_id(), Some("c-1"));

        // 运行时 character_ids 查找（写入路由）同样走紧凑键。
        assert_eq!(
            character_write_route(&aliases[0], &existing.character_ids),
            CharacterWrite::MergeAliases {
                id: "c-1".into(),
                aliases: vec!["阿默".into()],
            }
        );
        let spaced = character(" 陈 默 ", "", &["阿默"], None, false, true, CandidateSource::Ai);
        assert_eq!(
            character_write_route(&spaced, &existing.character_ids),
            CharacterWrite::MergeAliases {
                id: "c-1".into(),
                aliases: vec!["阿默".into()],
            }
        );
    }

    // ---- 审查 P3：成功提示按 merge-aliases 实际新增别名数 ----

    #[test]
    fn write_success_text_uses_actual_added_alias_count() {
        // 合并 2 个已有角色候选，但只有 1 个别名是真正新增的。
        assert_eq!(
            write_success_text(0, 2, 1),
            "已补充 1 个别名"
        );
        assert_eq!(
            write_success_text(2, 2, 1),
            "已写入 2 个实体，补充 1 个别名"
        );
        // 合并成功但别名都已存在：不再提示「已补充 0 个别名」。
        assert_eq!(write_success_text(0, 1, 0), "别名已是最新，未新增");
        assert_eq!(write_success_text(1, 1, 0), "已写入 1 个实体");
        assert_eq!(write_success_text(3, 0, 0), "已写入 3 个实体");
    }

    // ---- 审查 P3（第五波）：代次语义放进 TrackQueue ----

    #[test]
    fn save_generation_increments_per_chapter() {
        // 用唯一 project id，避免 thread_local 在测试间污染。
        let project = "test-save-gen-project-a";
        let a1 = next_save_generation(project, "ch-a");
        let b1 = next_save_generation(project, "ch-b");
        let a2 = next_save_generation(project, "ch-a");
        assert_eq!((a1, b1, a2), (1, 1, 2));
        // 模拟离开项目重进（页面组件重建）：同一 (project, chapter) 继续递增，不回到 1。
        let a3 = next_save_generation(project, "ch-a");
        assert_eq!(a3, 3);
        assert!(a3 > a2);
        // 另一个项目独立计数。
        assert_eq!(next_save_generation("test-save-gen-project-b", "ch-a"), 1);
    }

    #[test]
    fn track_queue_drops_stale_generation_for_same_chapter() {
        // ① 同章 gen2 成功先到、gen1 成功后到 ⇒ 只跟踪 gen2（队列空闲后晚到的 gen1 仍被丢弃）。
        let mut queue = TrackQueue::default();
        assert!(queue.enqueue("ch-a".into(), 2, "gen2".into()));
        assert!(!queue.enqueue("ch-a".into(), 1, "gen1".into()));
        assert_eq!(queue.take(), Some(("ch-a".to_string(), 2, "gen2".to_string())));
        assert!(!queue.enqueue("ch-a".into(), 1, "gen1 晚到".into()));
        assert_eq!(queue.take(), None);

        // ② 同章 gen1 成功、gen2 失败（失败的回调不入队）⇒ gen1 被跟踪。
        let mut queue = TrackQueue::default();
        assert!(queue.enqueue("ch-a".into(), 1, "gen1".into()));
        assert_eq!(queue.take(), Some(("ch-a".to_string(), 1, "gen1".to_string())));
        assert_eq!(queue.take(), None);

        // ③ 跨章互不影响：A 章 gen2 之后 B 章 gen1 仍被接受；A 章 gen1 被丢弃。
        let mut queue = TrackQueue::default();
        assert!(queue.enqueue("ch-a".into(), 2, "a2".into()));
        assert!(!queue.enqueue("ch-b".into(), 1, "b1".into()));
        assert!(!queue.enqueue("ch-a".into(), 1, "a1".into()));
        assert_eq!(queue.take(), Some(("ch-a".to_string(), 2, "a2".to_string())));
        assert_eq!(queue.take(), Some(("ch-b".to_string(), 1, "b1".to_string())));
        assert_eq!(queue.take(), None);

        // 空正文等不跟踪的保存只记录代次：之后晚到的旧代次回调被丢弃，更大代次仍接受。
        let mut queue = TrackQueue::default();
        queue.mark_seen("ch-a", 2);
        assert!(!queue.enqueue("ch-a".into(), 1, "旧".into()));
        assert_eq!(queue.take(), None);
        assert!(queue.enqueue("ch-a".into(), 3, "新".into()));
        assert_eq!(queue.take(), Some(("ch-a".to_string(), 3, "新".to_string())));
    }

    // ---- 审查 P2：跨来源别名全局归属 ----

    #[test]
    fn alias_ownership_drops_conflicts_between_algorithm_and_ai() {
        let existing = existing_index(&[("c-1", "陈默", &["默哥"])]);
        // 算法：陈默（已有角色，补充别名 阿默）；AI：林疏（别名 阿默/默哥/陈默/阿疏）。
        let algorithm = vec![character(
            "陈默",
            "",
            &["阿默"],
            Some("c-1"),
            true,
            true,
            CandidateSource::Algorithm,
        )];
        let ai = vec![character(
            "林疏",
            "",
            &["阿默", "默哥", "陈默", "阿疏"],
            None,
            false,
            true,
            CandidateSource::Ai,
        )];
        let mut merged = merge_candidates(algorithm, ai);
        resolve_character_alias_ownership(&mut merged, &existing);
        assert_eq!(merged.len(), 2);
        // 算法在前：阿默归陈默。
        assert_eq!(merged[0].character_aliases(), &["阿默".to_string()]);
        // 林疏：阿默（陈默占用）、默哥（已有陈默别名）、陈默（已有角色主名）都被丢弃，只剩阿疏。
        assert_eq!(merged[1].name, "林疏");
        assert_eq!(merged[1].character_aliases(), &["阿疏".to_string()]);
        assert!(merged[1].selected);

        // 已有角色占用别名：新角色别名与已有角色 name / alias 冲突时丢弃。
        let mut only_new = vec![character(
            "苏婉",
            "",
            &["默哥", "陈默", "玉面狐狸"],
            None,
            false,
            true,
            CandidateSource::Ai,
        )];
        resolve_character_alias_ownership(&mut only_new, &existing);
        assert_eq!(
            only_new[0].character_aliases(),
            &["玉面狐狸".to_string()]
        );

        // 候选主名同样占位：另一个候选的别名不能占用它。
        let mut two_new = vec![
            character("陈默", "", &["林疏"], None, false, true, CandidateSource::Ai),
            character("林疏", "", &["阿疏"], None, false, true, CandidateSource::Ai),
        ];
        resolve_character_alias_ownership(&mut two_new, &existing);
        assert!(two_new[0].character_aliases().is_empty());
        assert_eq!(two_new[1].character_aliases(), &["阿疏".to_string()]);
    }

    #[test]
    fn alias_ownership_unselects_existing_candidate_left_without_aliases() {
        let existing = existing_index(&[("c-1", "陈默", &["默哥"])]);
        // 林疏先占用「阿默」；已有角色「默哥」（c-1）唯一的补充别名「阿默」被丢弃后不可写、取消勾选。
        let mut candidates = vec![
            character("林疏", "", &["阿默"], None, false, true, CandidateSource::Ai),
            character(
                "默哥",
                "",
                &["阿默"],
                Some("c-1"),
                true,
                true,
                CandidateSource::Ai,
            ),
        ];
        resolve_character_alias_ownership(&mut candidates, &existing);
        assert_eq!(candidates[0].character_aliases(), &["阿默".to_string()]);
        assert!(candidates[1].character_aliases().is_empty());
        assert!(!candidates[1].selected);
        assert!(!candidates[1].selectable());
    }

    // ---- 审查 P2：TrackQueue 按章节保留待处理项 ----

    #[test]
    fn track_queue_keeps_pending_per_chapter() {
        let mut queue = TrackQueue::default();
        // A 章在途。
        assert!(queue.enqueue("ch-a".into(), 1, "a1".into()));
        // B、C 章在 A 在途时入队：都保留，不被后来的覆盖。
        assert!(!queue.enqueue("ch-b".into(), 1, "b1".into()));
        assert!(!queue.enqueue("ch-c".into(), 1, "c1".into()));
        // 同一章再次保存：只保留该章最新一份。
        assert!(!queue.enqueue("ch-a".into(), 2, "a2".into()));
        assert_eq!(queue.take(), Some(("ch-a".to_string(), 2, "a2".to_string())));
        assert_eq!(queue.take(), Some(("ch-b".to_string(), 1, "b1".to_string())));
        assert_eq!(queue.take(), Some(("ch-c".to_string(), 1, "c1".to_string())));
        assert_eq!(queue.take(), None);
        // 队列空闲后重新入队会启动 worker。
        assert!(queue.enqueue("ch-b".into(), 2, "b2".into()));
        assert_eq!(queue.take(), Some(("ch-b".to_string(), 2, "b2".to_string())));
        assert_eq!(queue.take(), None);
    }
}

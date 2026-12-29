//! 自动实体识别 / 同步（Rust/WASM 版）。
//!
//! # 与 React 版的差异
//!
//! React 版（`apps/plugins/manual/workbench/web/hooks/useAutoEntityDetection.ts`
//! 等）在编辑器内常驻：
//! - 正文变化 1.5s 防抖后自动调用 `/ai/scan-timeline-stream`（SSE）；
//! - 流式结果边到边直接写入 store，用户无确认步骤；
//! - 未配置 API key 时只打日志 + toast。
//!
//! 本模块刻意换成「显式面板 + 可选自动」：
//! - 先用算法 `POST /ai/scan-locations` 与 `POST /ai/scan-characters` 识别地点与角色
//!   （不需要 AI 配置），配置了 AI 时再用非流式 `POST /ai/scan` 兜底核对并识别物品 / 事件；
//! - 结果先列在 [`DetectionPanel`] 里，勾选后才批量写入各 domain 的 POST 接口；
//! - 「保存后自动」是 [`detector::auto_after_save_enabled`] 控制的 `AtomicBool`，
//!   默认 **关**；调用方在保存成功后调用 [`detector::detection_after_save`] 即可；
//! - 角色出场章节跟踪由保存后的 [`detector::track_after_save`] 维护（与开关无关）。
//!
//! 接线：
//! ```ignore
//! use crate::features::detection::detection_panel;
//! let view = detection_panel(project_id);
//! ```
//!
//! 扫描接口的真实请求/响应形状见 [`api`] 模块文档。

pub mod api;
pub mod detector;
pub mod panel;

use std::cell::RefCell;

thread_local! {
    /// 地点面板等外部入口点「识别地点」时暂存待扫描章节：
    /// 实体扫描面板还没挂载（首次打开）时由它消费；已挂载时走窗口事件。
    static PENDING_SCAN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// 外部入口请求打开「实体扫描」并立即扫描指定章节（空串 / None 表示最新章节）。
///
/// 面板已打开：派发 `nm:detection-scan-request` 事件并聚焦；
/// 面板未打开：先暂存请求，待面板挂载后读取章节列表再触发扫描。
pub fn request_scan_for_chapter(chapter_id: Option<String>) {
    let chapter_id = chapter_id.unwrap_or_default();
    if crate::features::shell::dock::is_panel_open("detection") {
        let detail = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &detail,
            &wasm_bindgen::JsValue::from_str("chapterId"),
            &wasm_bindgen::JsValue::from_str(&chapter_id),
        );
        crate::features::editor::dispatch_custom_event("nm:detection-scan-request", detail.as_ref());
        crate::features::shell::open_panel("detection");
    } else {
        PENDING_SCAN.with(|slot| *slot.borrow_mut() = Some(chapter_id));
        crate::features::shell::open_panel("detection");
    }
}

pub(crate) fn take_pending_scan() -> Option<String> {
    PENDING_SCAN.with(|slot| slot.borrow_mut().take())
}

#[allow(unused_imports)]
pub use api::{
    character_body, event_body, fetch_chapter, fetch_project, html_to_text, item_body,
    load_existing, location_body, resolve_participants, scan_characters, AliasMatch,
    CharacterRef, CharacterScanRequest, ScanEntity, ScanEvent, ScanRequest, ScanResult,
};
#[allow(unused_imports)]
pub use detector::{
    auto_after_save_enabled, detection_after_save, set_auto_after_save_enabled, track_after_save,
    Candidate, CandidateKind, CandidatePayload, CandidateSource, DetectionState, EntityDetector,
    ScanStatus, TrackQueue,
};
#[allow(unused_imports)]
pub use panel::{detection_panel, DetectionPanel};

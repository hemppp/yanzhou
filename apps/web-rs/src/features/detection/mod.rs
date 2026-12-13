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
//! - 使用非流式 `POST /ai/scan`，一次拿到候选；
//! - 结果先列在 [`DetectionPanel`] 里，勾选后才批量写入各 domain 的 POST 接口；
//! - 「保存后自动」是 [`detector::auto_after_save_enabled`] 控制的 `AtomicBool`，
//!   默认 **关**，避免未配置 API Key 时每次保存都刷错误；
//!   调用方在保存成功后调用 [`detector::detection_after_save`] 即可。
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

#[allow(unused_imports)]
pub use api::{
    character_body, event_body, fetch_chapter, fetch_project, html_to_text, item_body,
    load_existing, location_body, resolve_participants, ScanEntity, ScanEvent, ScanRequest,
    ScanResult,
};
#[allow(unused_imports)]
pub use detector::{
    auto_after_save_enabled, detection_after_save, set_auto_after_save_enabled, Candidate,
    CandidateKind, CandidatePayload, DetectionState, EntityDetector, ScanStatus,
};
#[allow(unused_imports)]
pub use panel::{detection_panel, DetectionPanel};

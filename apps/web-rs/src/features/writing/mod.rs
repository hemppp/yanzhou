//! writing 功能域（Leptos 0.8 CSR）。
//!
//! 覆盖章节、大纲、时间线、笔记、参考书、快照六类写作辅助数据的
//! model / api / 面板组件。面板只负责列表与元数据；章节正文编辑由
//! `features::editor` 负责，后续路由可直接挂载这里导出的组件。
//!
//! 约定：
//! - 所有项目级请求经 `api` 模块调用 `set_current_project_id`；
//! - 组件接收 `project_id: String`，章节栏额外接受可选的
//!   `selected: RwSignal<Option<String>>` 以便与 editor 共享当前章节。

pub mod api;
pub mod chapters;
pub mod models;
pub mod notes;
pub mod outline;
pub mod references;
pub mod snapshots;
pub mod timeline;
pub mod ui;

// 路由接线前这些导出暂时没有调用方。
#[allow(unused_imports)]
pub use chapters::ChaptersPanel;
#[allow(unused_imports)]
pub use notes::NotesPanel;
#[allow(unused_imports)]
pub use outline::OutlinePanel;
#[allow(unused_imports)]
pub use references::ReferencesPanel;
#[allow(unused_imports)]
pub use snapshots::SnapshotsPanel;
#[allow(unused_imports)]
pub use timeline::TimelinePanel;

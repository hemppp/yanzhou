//! Auto 工作台（AI 写作模式）的 8 个面板。
//!
//! 对应 React 版 `apps/plugins/auto/workbench/web/index.tsx` 里注册的
//! `AUTO_WORKBENCH_PANELS`（key / label 逐项对齐）：
//!
//! | key         | label        | 组件                    | 数据源 |
//! |-------------|--------------|-------------------------|--------|
//! | pipeline    | 流水线       | [`PipelinePanel`]       | `GET /plugins/autowrite/pipeline` |
//! | discussion  | 讨论回看     | [`DiscussionPanel`]     | `GET /plugins/autowrite/pipeline/turns` |
//! | chapterPlan | 本章计划     | [`ChapterPlanPanel`]    | `/pipeline` 的 `beats.artifact` |
//! | entities    | 实体与设定   | [`EntityOverviewPanel`] | 复用 `features::entities` |
//! | memory      | 记忆审计     | [`MemoryPanel`]         | `GET /plugins/autowrite/memory` |
//! | skills      | 技能库       | [`SkillsSlot`]          | 占位（另一批次实现） |
//! | manuscript  | 正文阅读     | [`ManuscriptPanel`]     | `GET /chapters/projects/:id` |
//! | health      | 章节体检     | [`ChapterHealthPanel`]  | `GET /plugins/autowrite/chapters/health` |
//!
//! 插件路由经 Rust 宿主的 `/api/plugins/*` 反代；sidecar 未启动时返回 503，
//! 各面板统一显示「AI 写作服务未启动」。
//!
//! 协调者按 key 渲染：`auto_panel(key, project_id)`。
//!
//! 流水线与记忆面板已接入写操作：
//! - 流水线推进（SSE，可停止）/ 启动 / 闸门三态决策；
//! - 事实冲突裁决（采用新值 / 保留旧值 / 丢弃）。
//! 写操作成功或失败都会弹 toast，并回读服务端真相刷新只读数据。

pub mod api;
pub mod chapter_plan;
pub mod discussion;
pub mod entities;
pub mod health;
pub mod manuscript;
pub mod memory;
pub mod pipeline;
pub mod shell;
pub mod skills;
pub mod sse;
pub mod ui;

use leptos::prelude::*;

// 协调者按 key 渲染时使用；本模块自身不消费，显式豁免未使用告警。
#[allow(unused_imports)]
pub use chapter_plan::ChapterPlanPanel;
#[allow(unused_imports)]
pub use discussion::DiscussionPanel;
#[allow(unused_imports)]
pub use entities::EntityOverviewPanel;
#[allow(unused_imports)]
pub use health::ChapterHealthPanel;
#[allow(unused_imports)]
pub use manuscript::ManuscriptPanel;
#[allow(unused_imports)]
pub use memory::MemoryPanel;
#[allow(unused_imports)]
pub use pipeline::PipelinePanel;
#[allow(unused_imports)]
pub use shell::AutoWorkbench;
#[allow(unused_imports)]
pub use skills::SkillsSlot;

/// 面板 key → 中文标签（与 React `AUTO_WORKBENCH_PANELS` 的 key / label 一致）。
#[allow(dead_code)]
pub const PANELS: &[(&str, &str)] = &[
    ("pipeline", "流水线"),
    ("discussion", "讨论回看"),
    ("chapterPlan", "本章计划"),
    ("entities", "实体与设定"),
    ("memory", "记忆审计"),
    ("skills", "技能库"),
    ("manuscript", "正文阅读"),
    ("health", "章节体检"),
];

/// 按面板 key 渲染。未知 key 返回 `None`，由调用方决定回退。
///
/// 各组件的数据层会在发请求前设置 `X-Project-Id`，这里无需重复设置。
#[allow(dead_code)]
pub fn auto_panel(key: &str, project_id: String) -> Option<AnyView> {
    match key {
        "pipeline" => Some(view! { <PipelinePanel project_id=project_id/> }.into_any()),
        "discussion" => Some(view! { <DiscussionPanel project_id=project_id/> }.into_any()),
        "chapterPlan" => Some(view! { <ChapterPlanPanel project_id=project_id/> }.into_any()),
        "entities" => Some(view! { <EntityOverviewPanel project_id=project_id/> }.into_any()),
        "memory" => Some(view! { <MemoryPanel project_id=project_id/> }.into_any()),
        "skills" => Some(view! { <SkillsSlot/> }.into_any()),
        "manuscript" => Some(view! { <ManuscriptPanel project_id=project_id/> }.into_any()),
        "health" => Some(view! { <ChapterHealthPanel project_id=project_id/> }.into_any()),
        _ => None,
    }
}

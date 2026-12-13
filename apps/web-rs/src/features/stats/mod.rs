//! stats 功能域：写作统计仪表盘。
//!
//! - [`api`]          后端 `/stats/projects/:id/summary` 与成就判定所需的列表接口；
//! - [`models`]       汇总 / 章节 / 角色 / 大纲 / 伏笔的最小模型；
//! - [`achievements`] 12 枚成就徽章定义、判定与 `novelmuse_achievements` 持久化；
//! - [`panel`]        [`StatsPanel`]：总字数、章节数、近 7 天 CSS 条形图、章节排名、徽章墙。
//!
//! 路由由上层页面接线；本模块不依赖 `app.rs` / `pages/*`。

pub mod achievements;
pub mod api;
pub mod models;
pub mod panel;

#[allow(unused_imports)]
pub use panel::StatsPanel;

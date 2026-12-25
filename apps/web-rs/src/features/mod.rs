//! 按功能域拆分的迁移模块。
//!
//! 每个子模块自带 model / api / UI，避免并行迁移时互相踩文件。

pub mod ai;
pub mod appearance;
pub mod creative;
pub mod auto;
pub mod bookscan;
pub mod credits;
pub mod detection;
pub mod editor;
pub mod entities;
pub mod export;
pub mod graph;
pub mod map;
pub mod plugin_panels;
pub mod plugins;
pub mod projects;
pub mod quick_phrases;
pub mod search;
pub mod settings;
pub mod shell;
pub mod skills;
pub mod stats;
pub mod tomatodl;
pub mod tour;
pub mod writing;

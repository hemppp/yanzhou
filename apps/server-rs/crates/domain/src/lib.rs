//! 业务域路由。当前已移植 projects / chapters / characters / items / locations / events /
//! foreshadows / earmarks / annotations / outline / timeline / notes / references /
//! snapshots / stats / search / credits，其余模块按批次补齐。

pub mod annotations;
pub mod chapter_impact;
pub mod chapters;
mod common;
pub mod characters;
pub mod credits;
pub mod earmarks;
pub mod events;
pub mod foreshadows;
pub mod items;
pub mod locations;
pub mod notes;
pub mod outline;
pub mod projects;
pub mod references;
pub mod search;
pub mod snapshots;
pub mod stats;
pub mod timeline;
pub mod volumes;

use std::sync::Arc;

use axum::Router;
use novel_ai::AiClient;
use novel_core::Config;
use novel_db::Db;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Db>,
    pub ai: Arc<AiClient>,
    pub config: Arc<Config>,
}

/// 汇总所有已移植业务路由。
pub fn api_router(state: AppState) -> Router {
    Router::new()
        .merge(projects::router())
        .merge(chapters::router())
        .merge(volumes::router())
        .merge(characters::router())
        .merge(items::router())
        .merge(locations::router())
        .merge(events::router())
        .merge(foreshadows::router())
        .merge(earmarks::router())
        .merge(annotations::router())
        .merge(outline::router())
        .merge(timeline::router())
        .merge(notes::router())
        .merge(references::router())
        .merge(snapshots::router())
        .merge(stats::router())
        .merge(search::router())
        .merge(credits::router())
        .with_state(state)
}

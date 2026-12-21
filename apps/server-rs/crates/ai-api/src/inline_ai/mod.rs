//! 内联 AI 后端（P0）：Ghost 预判 `POST /api/ai/ghost`。
//!
//! 设计稿：`docs/design/ghost-inline-continuation-design.md`。
//! - [`ghost`]   短续写预判（非流式、失败静默、LRU 缓存）；
//! - [`context`] 项目精简设定卡（角色 / 地点 / 未回收伏笔，60s 缓存）；
//! - [`cache`]   Ghost 结果 LRU（64 条，TTL 5 分钟）。
//!
//! 内联续写 SSE（`POST /api/ai/inline/continue`）属于 P1，后续在此模块扩展。

pub(crate) mod cache;
pub(crate) mod context;
pub(crate) mod ghost;

use axum::Router;

use crate::AiApiState;

pub(crate) fn router() -> Router<AiApiState> {
    ghost::router()
}

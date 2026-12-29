//! `/api/ai/*` HTTP 层（批次 A1）。
//!
//! 覆盖：AI 配置读写与连通性测试、模型列表、技能元数据、技能市场、技能库
//! （安装 / 删除）、以及各智能体的技能开关。
//!
//! 设计要点：
//! - 配置是「用户配置 > 环境变量」的**每次请求实时解析**，不维护进程内缓存
//!   （对应 TS 的 `user-config-loader.ts`；TS 的内存 loader 只是它的实现细节）。
//! - 调 AI 时按有效配置临时构造 [`novel_ai::AiClient`]；`AppState.ai` 是启动时的
//!   环境变量配置，不参与用户级覆盖。
//! - 运行时插件注册的技能经 Bun sidecar 的 `GET /internal/ai/skills` 桥接
//!   （`PLUGIN_HOST_URL`）：`GET /api/ai/skills` 透传 `listSkillMetas()`，
//!   技能库按 `ensureSeeded()` 语义种入。sidecar 不可用时回退空数组，不伪造。

mod analysis;
mod bookscan;
mod chat;
mod character_scan;
mod config;
mod context;
mod creative;
mod extract;
mod gateway;
mod generate;
mod inline_ai;
mod location_filter;
mod location_scan;
mod prompts;
mod prompts_analysis;
mod rate_limit;
mod scan;
mod scan_prompts;
mod scanner;
mod skills;
mod ssrf;
mod tool_runtime;

use std::sync::Arc;

use axum::Router;
use novel_ai::AiClient;
use novel_core::{AppError, AppResult, Config};
use novel_db::Db;
use serde_json::Value;

/// `/api/ai/*` 路由状态。
#[derive(Clone)]
pub struct AiApiState {
    pub db: Arc<Db>,
    pub ai: Arc<AiClient>,
    pub config: Arc<Config>,
}

/// 汇总本批次的 `/api/ai/*` 路由。
pub fn router(state: AiApiState) -> Router {
    Router::new()
        .merge(config::router())
        .merge(skills::router())
        .merge(inline_ai::router())
        .merge(chat::router())
        .merge(analysis::router())
        .merge(generate::router())
        .merge(scan::router())
        .merge(gateway::router())
        .merge(creative::router())
        .merge(bookscan::router())
        .with_state(state)
}

/// 本地单用户 id。对应 TS `requireAuth` 注入的本地用户。
pub(crate) async fn local_user_id(state: &AiApiState) -> AppResult<String> {
    state
        .db
        .ensure_local_user()
        .await
        .map_err(|_| AppError::internal("本地用户初始化失败"))
}

/// 秒级时间戳。本批次涉及的 `user_settings` / `skill_library` /
/// `agent_skill_toggles` 在 drizzle 中都是 `mode: 'timestamp'`（秒），
/// 与 TS `new Date()` 写入的语义保持一致。
pub(crate) fn now_secs() -> i64 {
    novel_db::now_sec()
}

/// 复刻 JavaScript `String(value)` 的字符串化语义（用于安装技能的入参兼容）。
pub(crate) fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    js_string(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

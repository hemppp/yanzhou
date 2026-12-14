use std::sync::Arc;

use axum::extract::State;
use axum::http::header;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use novel_ai::{AiClient, AiConfig};
use novel_core::Config;
use novel_db::{now_ms, Db};
use novel_domain::{api_router, AppState};
use serde_json::json;
use tokio::io::AsyncBufReadExt;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing::{error, info};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,novel_server_rs=debug".into()),
        )
        .init();

    if let Err(err) = run().await {
        error!("server 启动失败: {err}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let config = Arc::new(Config::from_env());
    info!(
        host = %config.host,
        port = config.port,
        db = %config.db_path.display(),
        "启动 Rust server"
    );

    let db = Db::open(&config.db_path, &config.projects_dir, &config.migrations_dir).await?;
    db.ensure_local_user().await?;

    // 与 TS 启动流程一致：项目库拆分失败不阻断启动（旧库仍可继续以主库方式工作）。
    match db.migrate_to_project_dbs().await {
        Ok(stats) => {
            if stats.projects_migrated > 0 || stats.rows_migrated > 0 {
                info!(
                    projects = stats.projects_migrated,
                    rows = stats.rows_migrated,
                    tables_dropped = stats.tables_dropped,
                    duration_ms = stats.duration_ms,
                    "项目库拆分完成"
                );
            }
        }
        Err(err) => tracing::warn!("项目库拆分跳过: {err}"),
    }

    // 启动自愈：项目库还在但主库行丢失时，把书重新挂回书架。
    match db.recover_orphan_projects().await {
        Ok(recovered) if recovered > 0 => {
            info!(recovered, "已从孤儿项目库恢复主库记录");
        }
        Ok(_) => {}
        Err(err) => tracing::warn!("孤儿项目自愈失败: {err}"),
    }

    // 插件宿主：优先使用外部 `PLUGIN_HOST_URL`；否则由 Supervisor 拉起 Bun sidecar。
    // 启动失败不阻断主服务（插件路由降级为 503）。
    let mut supervisor: Option<novel_plugin_host::Supervisor> = None;
    let plugin_host_url = if env_flag("PLUGIN_HOST_DISABLE") {
        info!("PLUGIN_HOST_DISABLE 已设置，跳过插件宿主");
        None
    } else if let Some(url) = config.plugin_host_url.clone() {
        info!(%url, "使用外部插件宿主");
        Some(url)
    } else {
        let mut candidate = novel_plugin_host::Supervisor::from_env();
        match candidate.start().await {
            Ok(url) => {
                info!(%url, "插件 sidecar 已就绪");
                supervisor = Some(candidate);
                Some(url)
            }
            Err(err) => {
                tracing::warn!("插件 sidecar 启动失败，/api/plugins/* 将返回 503: {err}");
                None
            }
        }
    };

    // 将 Supervisor 实际解析出的 sidecar 地址回填到配置，
    // 让 AI 技能桥接等模块无需显式设置 PLUGIN_HOST_URL 也能访问宿主。
    let effective_config = Arc::new(Config {
        plugin_host_url: plugin_host_url.clone(),
        ..(*config).clone()
    });

    let ai = Arc::new(AiClient::new(AiConfig::from_env()));
    let ai_api_state = novel_ai_api::AiApiState {
        db: db.clone(),
        ai: ai.clone(),
        config: effective_config.clone(),
    };
    let state = AppState {
        db: db.clone(),
        ai,
        config: effective_config,
    };

    // 与 TS 一致：每小时清理一次软删除超过 30 天的章节（回收站保留期）。
    {
        let cleanup_state = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
            // 跳过 tokio interval 的立即首拍，避免启动即扫描全部项目库。
            ticker.tick().await;
            loop {
                ticker.tick().await;
                match novel_domain::chapters::cleanup_expired_chapters(&cleanup_state).await {
                    Ok(removed) if removed > 0 => {
                        tracing::warn!(removed, "自动清理过期软删除章节");
                    }
                    Ok(_) => {}
                    Err(err) => tracing::error!("清理过期章节失败: {err}"),
                }
            }
        });
    }

    let health_router = Router::new()
        .route("/api/health", get(health))
        .with_state(state.clone());

    let mut app = health_router
        .merge(api_router(state))
        .merge(novel_ai_api::router(ai_api_state))
        .merge(novel_plugin_host::router(plugin_host_url))
        // 未注册的 /api/* 返回 404 JSON。否则启用 WEB_DIST_PATH 后会被 SPA
        // fallback 吞成 200 HTML，前端会拿到「200 但非 JSON」的响应。
        .route("/api/{*path}", any(unknown_api))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());

    // 可选：直接托管前端构建产物（桌面打包态不再需要独立静态服务器）。
    // 未匹配的路径回退到 index.html，支持前端路由。
    if let Some(dist) = config.web_dist_path.as_ref() {
        if dist.is_dir() {
            info!(dir = %dist.display(), "托管前端静态资源");
            // 构建产物文件名不带内容哈希（app.css / web-rs.css 等），浏览器默认
            // 缓存会让「重新构建后样式没生效」变成常见故障（已实际踩到）。
            // 本地单机场景一律 no-cache（仍可 304 协商），代价可忽略。
            // `fallback` 保留 200；`not_found_service` 会给 index.html 附 404 状态。
            let static_files = ServeDir::new(dist)
                .fallback(ServeFile::new(dist.join("index.html")));
            // 头加在 Router 层：ServeDir 自身没有 `.layer()`。
            app = app.fallback_service(static_files).layer(
                SetResponseHeaderLayer::overriding(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-cache"),
                ),
            );
        } else {
            tracing::warn!(dir = %dist.display(), "WEB_DIST_PATH 目录不存在，跳过静态资源");
        }
    }

    let addr = format!("{}:{}", config.host, config.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    let actual_port = listener
        .local_addr()
        .map(|addr| addr.port())
        .unwrap_or(config.port);

    // 桌面端依赖这一行做端口握手（逐字匹配）。必须打印实际监听端口，
    // 否则 `PORT=0`（自动选端口）时握手中的端口不可用。
    eprintln!("[Server] Cordis 基座已就绪 → http://localhost:{actual_port}");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    if let Some(mut supervisor) = supervisor {
        supervisor.shutdown().await;
    }
    db.close_all().await;
    info!("server 已退出");
    Ok(())
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| {
            let value = value.trim();
            value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

/// 未注册的 `/api/*`：保持 JSON 错误合同，不落入前端静态资源 fallback。
async fn unknown_api() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "error": { "code": "NOT_FOUND", "message": "接口不存在" }
        })),
    )
        .into_response()
}

async fn health(State(state): State<AppState>) -> Response {
    let database_ok = state.db.ping().await;
    // 与 TS 一致：health.plugins 由插件宿主提供（id/status/modes/error）。
    // sidecar 未配置或不可达时保持空数组。
    let plugins = match state.config.plugin_host_url.as_deref() {
        Some(base) => novel_plugin_host::fetch_health(base)
            .await
            .and_then(|body| body.get("plugins").cloned())
            .unwrap_or_else(|| json!([])),
        None => json!([]),
    };
    let body = json!({
        "status": if database_ok { "ok" } else { "degraded" },
        "database": if database_ok { "connected" } else { "unavailable" },
        "pluginStandard": "1.0.0",
        "hostMode": std::env::var("HOST_MODE").unwrap_or_else(|_| "all".to_string()),
        "plugins": plugins,
        "timestamp": now_ms(),
    });
    Json(body).into_response()
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    let stdin = async {
        let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.trim() == "novelmuse:shutdown" {
                return;
            }
        }
        // stdin 关闭不代表要退出（桌面端可能提前关闭管道）。
        std::future::pending::<()>().await;
    };

    tokio::select! {
        _ = ctrl_c => {},
        _ = stdin => {},
    }
}

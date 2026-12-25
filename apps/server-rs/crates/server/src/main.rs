use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use novel_ai::{AiClient, AiConfig};
use novel_core::Config;
use novel_db::{now_ms, Db};
use novel_domain::{api_router, AppState};
use serde_json::json;
use tokio::io::AsyncBufReadExt;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing::{error, info, warn};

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
    if !matches!(config.host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        warn!("番茄藏书 / API 无鉴权，当前绑定非回环地址，请勿暴露到不可信网络");
    }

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
    let fanqie_state = match novel_fanqie::FanqieState::from_config(&effective_config) {
        Ok(Some(state)) => Some(state),
        Ok(None) => None,
        Err(error) => {
            warn!("番茄藏书模块初始化失败，已跳过路由挂载: {error}");
            None
        }
    };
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

    let cors = cors_layer_from_env();
    let mut app = health_router
        .merge(api_router(state))
        .merge(novel_ai_api::router(ai_api_state));
    if let Some(fanqie_state) = fanqie_state {
        app = app.merge(novel_fanqie::router(fanqie_state));
    }
    let mut app = app
        .merge(novel_plugin_host::router(plugin_host_url))
        // 未注册的 /api/* 返回 404 JSON。否则启用 WEB_DIST_PATH 后会被 SPA
        // fallback 吞成 200 HTML，前端会拿到「200 但非 JSON」的响应。
        .route("/api/{*path}", any(unknown_api))
        .layer(cors)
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
            // 压缩与缓存头只包住静态资源 fallback：`/api/*` 在前面已匹配，
            // 不会进入这里，因此 SSE 流式响应不会被压缩、缓冲或改写缓存头。
            // ServeDir 已带 Last-Modified 并处理 304 / Range；这里只覆盖
            // Cache-Control，构建产物名不带内容哈希，保持 no-cache（可 304 协商）。
            let static_router = Router::new()
                .fallback_service(static_files)
                .layer(SetResponseHeaderLayer::overriding(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-cache"),
                ))
                .layer(CompressionLayer::new().gzip(true).br(true));
            app = app.fallback_service(static_router);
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

/// Tauri WebView 使用内置资源协议时可能出现的 Origin。生产态通常直接加载
/// 本服务的同源页面；这里保留这些值，兼容 Tauri 的本地/远程资源协议。
const TAURI_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

/// 跨源策略信任本机回环、RFC1918 局域网、本地桌面来源及显式配置的额外来源。
///
/// - 生产桌面端与 `WEB_DIST_PATH` 由本服务同源托管，不依赖 CORS；
/// - 本地开发实际使用 `localhost` / `127.0.0.1` 的任意端口（Tauri 3834、
///   Vite 5174、其他本地预览端口），因此按回环主机白名单放行；
/// - 局域网开发/部署沿用 TS 端口径，放行 `10/8`、`172.16/12`、`192.168/16`
///   的 HTTP(S) 来源（八位组按 0..=255 严格解析，不接受 `999` 之类伪 IP）；
/// - 非回环部署可通过 `CORS_EXTRA_ORIGINS`（逗号分隔、精确匹配）显式追加。
fn cors_layer_from_env() -> CorsLayer {
    let extra_origins =
        parse_extra_cors_origins(std::env::var("CORS_EXTRA_ORIGINS").ok().as_deref());
    if !extra_origins.is_empty() {
        let origins: Vec<&str> = extra_origins
            .iter()
            .filter_map(|origin| origin.to_str().ok())
            .collect();
        info!(origins = ?origins, "CORS 已追加显式允许来源");
    }

    let allowed_extra = extra_origins.clone();
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin, _| {
            is_allowed_cors_origin(origin, &allowed_extra)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::ACCEPT,
            header::AUTHORIZATION,
            header::CACHE_CONTROL,
            header::CONTENT_TYPE,
            header::PRAGMA,
            HeaderName::from_static("last-event-id"),
            HeaderName::from_static("x-project-id"),
            HeaderName::from_static("x-request-id"),
        ])
        .expose_headers([
            header::CONTENT_DISPOSITION,
            header::CONTENT_LENGTH,
            header::RETRY_AFTER,
            HeaderName::from_static("x-ratelimit-limit"),
            HeaderName::from_static("x-ratelimit-remaining"),
            HeaderName::from_static("x-ratelimit-reset"),
        ])
        .max_age(Duration::from_secs(600))
}

fn is_allowed_cors_origin(origin: &HeaderValue, extra_origins: &[HeaderValue]) -> bool {
    let Ok(origin_text) = origin.to_str() else {
        return false;
    };
    TAURI_ORIGINS.contains(&origin_text)
        || is_loopback_http_origin(origin_text)
        || is_private_lan_http_origin(origin_text)
        || extra_origins.iter().any(|allowed| allowed == origin)
}

/// 解析浏览器序列化后的 HTTP(S) Origin，拒绝路径、查询、片段及 userinfo。
fn parse_http_origin(origin: &str) -> Option<Uri> {
    if !has_origin_only_shape(origin) {
        return None;
    }
    let uri = origin.parse::<Uri>().ok()?;
    if !uri
        .path_and_query()
        .is_none_or(|path| path.as_str() == "/")
    {
        return None;
    }
    let scheme = uri.scheme_str()?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    uri.host()?;
    Some(uri)
}

fn is_loopback_http_origin(origin: &str) -> bool {
    let Some(uri) = parse_http_origin(origin) else {
        return false;
    };
    let Some(host) = uri.host() else {
        return false;
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]" | "::1"
    )
}

fn is_private_lan_http_origin(origin: &str) -> bool {
    let Some(uri) = parse_http_origin(origin) else {
        return false;
    };
    uri.host().is_some_and(is_private_ipv4)
}

fn is_private_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }
    let mut octets = [0u8; 4];
    for (index, part) in parts.iter().enumerate() {
        let Ok(value) = part.parse::<u8>() else {
            return false;
        };
        octets[index] = value;
    }
    matches!(octets, [10, ..] | [172, 16..=31, ..] | [192, 168, ..])
}

fn parse_extra_cors_origins(raw: Option<&str>) -> Vec<HeaderValue> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    raw.split(',')
        .map(str::trim)
        .filter(|candidate| !candidate.is_empty())
        .filter_map(|candidate| {
            let Ok(uri) = candidate.parse::<Uri>() else {
                warn!(origin = candidate, "忽略无法解析的 CORS_EXTRA_ORIGINS 项");
                return None;
            };
            let valid_origin = has_origin_only_shape(candidate)
                && uri.scheme_str().is_some()
                && uri
                    .authority()
                    .is_some_and(|authority| !authority.as_str().contains('@'))
                && uri
                    .path_and_query()
                    .is_none_or(|path| path.as_str() == "/");
            if !valid_origin {
                warn!(origin = candidate, "忽略非 Origin 形状的 CORS_EXTRA_ORIGINS 项");
                return None;
            }
            match HeaderValue::from_bytes(candidate.as_bytes()) {
                Ok(value) => Some(value),
                Err(_) => {
                    warn!(origin = candidate, "忽略含非法字节的 CORS_EXTRA_ORIGINS 项");
                    None
                }
            }
        })
        .collect()
}

/// `http::Uri` 会把省略的路径规范化为 `/`；浏览器 Origin 本身不含尾斜杠、
/// 查询或片段。按原始输入排除这些非 Origin 形状，避免把带路径的 URL 当来源。
fn has_origin_only_shape(origin: &str) -> bool {
    !origin.ends_with('/') && !origin.contains('?') && !origin.contains('#')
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

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(value: &str) -> HeaderValue {
        HeaderValue::from_str(value).unwrap()
    }

    #[test]
    fn cors_allows_loopback_and_tauri_origins() {
        for value in [
            "http://localhost",
            "http://localhost:5174",
            "http://127.0.0.1:3834",
            "https://localhost:8443",
            "http://[::1]:3834",
            "http://192.168.1.20:5174",
            "http://10.0.0.8:3774",
            "https://172.16.5.4:8443",
            "http://172.31.255.254",
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
        ] {
            assert!(
                is_allowed_cors_origin(&origin(value), &[]),
                "应允许 {value}"
            );
        }
    }

    #[test]
    fn cors_rejects_external_and_malformed_origins() {
        for value in [
            "https://evil.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "http://localhost@evil.example",
            "http://localhost:3834/",
            "http://localhost:3834/path",
            "http://localhost:3834?x=1",
            "http://127.0.0.2:3834",
            "http://0.0.0.0:3834",
            "http://192.169.1.1:5174",
            "http://172.15.0.1:5174",
            "http://172.32.0.1:5174",
            "http://192.168.1.999:5174",
            "http://10.0.0.1.evil.example",
            "http://192.168.1.20:5174/path",
            "null",
        ] {
            assert!(
                !is_allowed_cors_origin(&origin(value), &[]),
                "应拒绝 {value}"
            );
        }
    }

    #[test]
    fn cors_extra_origins_are_exact_and_validated() {
        let extras = parse_extra_cors_origins(Some(
            "https://app.example.test, , app://local, https://app.example.test/path, http://user@app.example.test, *",
        ));
        assert_eq!(
            extras
                .iter()
                .filter_map(|value| value.to_str().ok())
                .collect::<Vec<_>>(),
            vec!["https://app.example.test", "app://local"]
        );
        assert!(is_allowed_cors_origin(
            &origin("https://app.example.test"),
            &extras
        ));
        assert!(!is_allowed_cors_origin(
            &origin("https://app.example.test.evil"),
            &extras
        ));
    }
}

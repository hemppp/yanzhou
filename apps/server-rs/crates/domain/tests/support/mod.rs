//! 业务域 HTTP 集成测试夹具。
//!
//! 不启动真实端口：直接对 `api_router(state)` 调用 `tower::ServiceExt::oneshot`。
//! 每个测试使用独立的临时目录，包含主库 + 项目库目录，并执行仓库里的 drizzle 迁移。

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use novel_ai::{AiClient, AiConfig};
use novel_core::Config;
use novel_db::{now_sec, Db};
use novel_domain::{api_router, AppState};
use serde_json::{json, Value};
use tower::ServiceExt;

/// 测试用应用：路由 + 已初始化的数据库 + 一个预置项目。
pub struct TestApp {
    pub router: Router,
    pub db: Arc<Db>,
    pub project_id: String,
    /// 保持临时目录存活到测试结束。
    _temp: tempfile::TempDir,
}

impl TestApp {
    /// 未写入主库的项目 id（用于 404 项目作用域断言）。
    pub fn missing_project_id(&self) -> String {
        "missing-project".to_string()
    }
}

/// 初始化临时主库、项目库目录、迁移、本地用户与测试项目，构造 `AppState`。
pub async fn setup() -> TestApp {
    let temp = tempfile::tempdir().expect("创建临时目录失败");
    let main_path = temp.path().join("main.db");
    let projects_dir = temp.path().join("projects");
    let migrations_dir = migrations_dir();

    let db = Db::open(&main_path, &projects_dir, &migrations_dir)
        .await
        .expect("打开测试数据库失败");
    let user_id = db.ensure_local_user().await.expect("创建本地用户失败");

    let project_id = "project-a".to_string();
    let now = now_sec();
    sqlx::query(
        "INSERT INTO projects (id, user_id, name, description, current_word_count, created_at, \
         updated_at) VALUES (?, ?, 'Test Project', 'fixture', 0, ?, ?)",
    )
    .bind(&project_id)
    .bind(&user_id)
    .bind(now)
    .bind(now)
    .execute(db.main_pool())
    .await
    .expect("插入测试项目失败");

    let state = AppState {
        db: db.clone(),
        ai: Arc::new(AiClient::new(AiConfig::from_env())),
        config: Arc::new(Config::from_env()),
    };
    let router = api_router(state);

    TestApp {
        router,
        db,
        project_id,
        _temp: temp,
    }
}

/// 仓库内 drizzle 迁移目录（`packages/db/drizzle`）。
pub fn migrations_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("MIGRATIONS_DIR") {
        let path = PathBuf::from(dir);
        if path.join("project_tables.sql").exists() {
            return path;
        }
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/db/drizzle");
    assert!(
        path.join("project_tables.sql").exists(),
        "测试需要仓库中的 packages/db/drizzle/project_tables.sql: {}",
        path.display()
    );
    path
}

/// 发送一个 HTTP 请求并解析 JSON 响应。
///
/// - `project` 非空时附带 `X-Project-Id`；
/// - `body` 非空时附带 `content-type: application/json`。
pub async fn send(
    app: &TestApp,
    method: Method,
    uri: &str,
    project: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(project) = project {
        builder = builder.header("x-project-id", HeaderValue::from_str(project).unwrap());
    }
    let request = match body {
        Some(value) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&value).unwrap()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };

    let response = app.router.clone().oneshot(request).await.expect("路由调用失败");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体失败")
        .to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, json)
}

pub async fn get(app: &TestApp, uri: &str, project: Option<&str>) -> (StatusCode, Value) {
    send(app, Method::GET, uri, project, None).await
}

pub async fn post(
    app: &TestApp,
    uri: &str,
    project: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    send(app, Method::POST, uri, project, Some(body)).await
}

pub async fn put(
    app: &TestApp,
    uri: &str,
    project: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    send(app, Method::PUT, uri, project, Some(body)).await
}

pub async fn delete(app: &TestApp, uri: &str, project: Option<&str>) -> (StatusCode, Value) {
    send(app, Method::DELETE, uri, project, None).await
}

/// 断言错误响应形状 `{ error: { code } }`。
pub fn assert_error_code(body: &Value, code: &str) {
    assert_eq!(
        body["error"]["code"].as_str(),
        Some(code),
        "错误响应不符合预期: {body}"
    );
}

/// 断言 `{ data: { success: true } }`。
pub fn assert_success(body: &Value) {
    assert_eq!(body["data"]["success"], json!(true), "响应={body}");
}

/// 通过 HTTP 创建一个章节并返回 id（earmarks / annotations / snapshots 的外键依赖）。
pub async fn create_chapter_fixture(app: &TestApp) -> String {
    let (status, body) = post(
        app,
        "/api/chapters",
        Some(&app.project_id),
        json!({
            "projectId": app.project_id,
            "title": "Fixture Chapter",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建章节夹具失败: {body}");
    body["data"]["id"]
        .as_str()
        .expect("章节 id 缺失")
        .to_string()
}

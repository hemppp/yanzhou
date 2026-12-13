//! 时间戳单位回归测试。
//!
//! TS 后端用 Drizzle `integer(..., { mode: 'timestamp' })`，SQLite 中存 Unix **秒**，
//! 只有在 API 层才转换成毫秒。这里验证 Rust 后端遵守同一约定：
//! - 通过 API 写入数据库的时间戳是秒级；
//! - 通过 API 读出的是毫秒级；
//! - 手工写入的秒级历史数据读取后为毫秒，误写成毫秒的旧数据保持原样。

mod support;

use axum::http::StatusCode;
use novel_db::{db_ts_to_ms, now_ms, now_sec};
use serde_json::json;
use support::*;

/// 通过 API 创建项目/章节后，直接查原始行断言秒级；再通过 API 读取断言毫秒级。
#[tokio::test]
async fn api_writes_seconds_and_reads_milliseconds() {
    let app = setup().await;

    // ---- 项目（主库）----
    let (status, body) = post(
        &app,
        "/api/projects",
        None,
        json!({ "name": "Timestamp Book" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let project_id = body["data"]["id"]
        .as_str()
        .expect("缺少项目 id")
        .to_string();

    let raw_created: i64 = sqlx::query_scalar("SELECT created_at FROM projects WHERE id = ?")
        .bind(&project_id)
        .fetch_one(app.db.main_pool())
        .await
        .expect("读取项目 created_at 失败");
    assert!(
        (raw_created - now_sec()).abs() <= 60,
        "projects.created_at 应存秒，实际 {raw_created}"
    );

    let (status, body) = get(&app, &format!("/api/projects/{project_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let api_created = body["data"]["createdAt"].as_i64().expect("缺少 createdAt");
    let api_updated = body["data"]["updatedAt"].as_i64().expect("缺少 updatedAt");
    assert!(
        (api_created - now_ms()).abs() <= 60_000,
        "API createdAt 应为毫秒，实际 {api_created}"
    );
    assert!(
        (api_updated - now_ms()).abs() <= 60_000,
        "API updatedAt 应为毫秒，实际 {api_updated}"
    );
    assert_eq!(api_created, db_ts_to_ms(raw_created));

    // ---- 章节（项目库）----
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "title": "Timestamp Chapter" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let chapter_id = body["data"]["id"].as_str().expect("缺少章节 id").to_string();
    let pool = app
        .db
        .project_pool(&app.project_id)
        .await
        .expect("打开项目库失败");
    let raw_created: i64 = sqlx::query_scalar("SELECT created_at FROM chapters WHERE id = ?")
        .bind(&chapter_id)
        .fetch_one(&pool)
        .await
        .expect("读取章节 created_at 失败");
    assert!(
        (raw_created - now_sec()).abs() <= 60,
        "chapters.created_at 应存秒，实际 {raw_created}"
    );

    let (status, body) = get(
        &app,
        &format!("/api/chapters/{chapter_id}"),
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let api_created = body["data"]["createdAt"].as_i64().expect("缺少 createdAt");
    assert!(
        (api_created - now_ms()).abs() <= 60_000,
        "章节 API createdAt 应为毫秒，实际 {api_created}"
    );
    assert_eq!(api_created, db_ts_to_ms(raw_created));
}

/// 手工插入 / 更新秒级时间戳，读取后应放大为毫秒；误写成毫秒的旧数据应原样返回。
#[tokio::test]
async fn reads_seconds_as_milliseconds_and_keeps_legacy_milliseconds() {
    let app = setup().await;
    let pool = app
        .db
        .project_pool(&app.project_id)
        .await
        .expect("打开项目库失败");

    // 秒级（模拟 TS 写入的历史数据）。
    let sec_created = 1_700_000_000_i64;
    let sec_updated = 1_700_000_500_i64;
    sqlx::query(
        "INSERT INTO characters (id, project_id, name, created_at, updated_at) \
         VALUES ('char-sec', ?, '秒级角色', ?, ?)",
    )
    .bind(&app.project_id)
    .bind(sec_created)
    .bind(sec_updated)
    .execute(&pool)
    .await
    .expect("插入秒级角色失败");

    // 手工把 updated_at 更新成另一个秒级值，验证读取路径而非插入路径。
    let sec_updated_later = 1_700_001_000_i64;
    sqlx::query("UPDATE characters SET updated_at = ? WHERE id = 'char-sec'")
        .bind(sec_updated_later)
        .execute(&pool)
        .await
        .expect("更新秒级角色失败");

    let (status, body) = get(
        &app,
        "/api/characters/char-sec",
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["createdAt"], json!(sec_created * 1000));
    assert_eq!(body["data"]["updatedAt"], json!(sec_updated_later * 1000));

    // 误写成毫秒的旧数据（历史 Bug）——阈值兼容，原样返回。
    let legacy_ms = now_ms();
    sqlx::query(
        "INSERT INTO characters (id, project_id, name, created_at, updated_at) \
         VALUES ('char-ms', ?, '毫秒角色', ?, ?)",
    )
    .bind(&app.project_id)
    .bind(legacy_ms)
    .bind(legacy_ms)
    .execute(&pool)
    .await
    .expect("插入毫秒角色失败");

    let (status, body) = get(
        &app,
        "/api/characters/char-ms",
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["createdAt"], json!(legacy_ms));
    assert_eq!(body["data"]["updatedAt"], json!(legacy_ms));
}

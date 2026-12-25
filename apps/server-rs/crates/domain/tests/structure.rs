//! outline / timeline / notes / references：创建、列表、更新、PUT upsert、删除 +
//! 项目作用域错误。

mod support;

use axum::http::StatusCode;
use serde_json::json;
use support::*;

#[tokio::test]
async fn outline_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/outline",
        Some(&project),
        json!({
            "projectId": project,
            "type": "chapter",
            "title": "Opening",
            "order": 1,
            "linkedChapterIds": ["c1"],
            "tags": ["act1"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let node = body["data"].clone();
    let id = node["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(node["type"], "chapter");
    assert_eq!(node["title"], "Opening");
    assert_eq!(node["order"], 1);
    assert_eq!(node["linkedChapterIds"], json!(["c1"]));

    let (status, body) = get(&app, &format!("/api/outline/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/outline/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/outline/{id}"),
        Some(&project),
        json!({ "title": "Opening Revised", "order": 2 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["title"], "Opening Revised");
    assert_eq!(body["data"]["order"], 2);
    assert_eq!(body["data"]["linkedChapterIds"], json!(["c1"]));

    let (status, body) = put(
        &app,
        "/api/outline/outline-new",
        Some(&project),
        json!({
            "projectId": project,
            "type": "beat",
            "title": "New Beat",
            "order": 3,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "outline-new");

    // 校验：非法 type / 缺少 order。
    let (status, body) = post(
        &app,
        "/api/outline",
        Some(&project),
        json!({ "projectId": project, "type": "unknown", "title": "x", "order": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/outline",
        Some(&project),
        json!({ "projectId": project, "type": "beat", "title": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/outline/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = post(
        &app,
        "/api/outline",
        None,
        json!({ "projectId": project, "type": "beat", "title": "x", "order": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/outline",
        Some(&missing),
        json!({ "projectId": project, "type": "beat", "title": "x", "order": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/outline/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn timeline_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/timeline",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Arrival",
            "description": "the hero arrives",
            "chapter": 1,
            "type": "event",
            "order": 1,
            "characterIds": ["c1"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let event = body["data"].clone();
    let id = event["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(event["type"], "event");
    assert_eq!(event["title"], "Arrival");
    assert_eq!(event["chapter"], 1);
    assert_eq!(event["characterIds"], json!(["c1"]));

    let (status, body) = get(&app, &format!("/api/timeline/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/timeline/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // chapter 显式 null 清空。
    let (status, body) = put(
        &app,
        &format!("/api/timeline/{id}"),
        Some(&project),
        json!({ "chapter": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]["chapter"].is_null(), "body={body}");

    let (status, body) = put(
        &app,
        "/api/timeline/timeline-new",
        Some(&project),
        json!({
            "projectId": project,
            "title": "New Event",
            "type": "state_change",
            "order": 2,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "timeline-new");

    // 校验：非法 type / 缺少 order。
    let (status, body) = post(
        &app,
        "/api/timeline",
        Some(&project),
        json!({ "projectId": project, "title": "x", "type": "unknown", "order": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/timeline",
        Some(&project),
        json!({ "projectId": project, "title": "x", "type": "event" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/timeline/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = post(
        &app,
        "/api/timeline",
        None,
        json!({ "projectId": project, "title": "x", "type": "event", "order": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/timeline",
        Some(&missing),
        json!({ "projectId": project, "title": "x", "type": "event", "order": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/timeline/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn notes_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/notes",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Idea",
            "content": "Note body",
            "pinned": true,
            "tags": ["misc"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let note = body["data"].clone();
    let id = note["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(note["title"], "Idea");
    assert_eq!(note["content"], "Note body");
    assert_eq!(note["pinned"], true);
    assert_eq!(note["tags"], json!(["misc"]));

    let (status, body) = get(&app, &format!("/api/notes/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/notes/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/notes/{id}"),
        Some(&project),
        json!({ "content": "Note revised" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["content"], "Note revised");
    assert_eq!(body["data"]["pinned"], true);

    // PUT upsert（可选字段缺省）。
    let (status, body) = put(
        &app,
        "/api/notes/note-new",
        Some(&project),
        json!({ "content": "brand new" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "note-new");
    assert_eq!(body["data"]["content"], "brand new");

    // 校验：tags 必须是字符串数组。
    let (status, body) = post(
        &app,
        "/api/notes",
        Some(&project),
        json!({ "projectId": project, "content": "x", "tags": { "bad": true } }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/notes/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = post(
        &app,
        "/api/notes",
        None,
        json!({ "projectId": project, "content": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/notes",
        Some(&missing),
        json!({ "projectId": project, "content": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/notes/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn references_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/references",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Reference Book",
            "author": "Author",
            "content": "full text",
            "chapters": [{ "title": "c1", "content": "body", "extra": "ignored" }],
            "currentChapter": 0,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let book = body["data"].clone();
    let id = book["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(book["title"], "Reference Book");
    assert_eq!(book["author"], "Author");
    let chapters = book["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0]["title"], "c1");
    assert!(chapters[0].get("extra").is_none(), "多余字段应被剔除");

    let (status, body) = get(&app, &format!("/api/references/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/references/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/references/{id}"),
        Some(&project),
        json!({ "author": "Another Author" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["author"], "Another Author");
    assert_eq!(body["data"]["title"], "Reference Book");

    let (status, body) = put(
        &app,
        "/api/references/reference-new",
        Some(&project),
        json!({
            "projectId": project,
            "title": "New Reference",
            "chapters": [],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "reference-new");

    // 校验：chapters 必须是数组。
    let (status, body) = post(
        &app,
        "/api/references",
        Some(&project),
        json!({ "projectId": project, "title": "Bad", "chapters": "nope" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/references/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = post(
        &app,
        "/api/references",
        None,
        json!({ "projectId": project, "title": "No Header" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/references",
        Some(&missing),
        json!({ "projectId": project, "title": "Unknown" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/references/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

/// 整本导入会超过 Axum 默认 2 MiB JSON body 上限；references 路由应放宽到 64 MiB。
#[tokio::test]
async fn references_accept_body_over_default_limit() {
    let app = setup().await;
    let project = app.project_id.clone();
    let content = "x".repeat(2 * 1024 * 1024 + 1_024);
    let content_len = content.len();

    let (status, body) = post(
        &app,
        "/api/references",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Large Reference",
            "content": content,
            "chapters": [],
        }),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["content"].as_str().map(str::len), Some(content_len));
}

#[tokio::test]
async fn references_reject_body_over_64_mib() {
    let app = setup().await;
    let project = app.project_id.clone();
    let content = "x".repeat(64 * 1024 * 1024 + 1_024);

    let (status, body) = post(
        &app,
        "/api/references",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Too Large Reference",
            "content": content,
            "chapters": [],
        }),
    )
    .await;

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "body={body}");
}

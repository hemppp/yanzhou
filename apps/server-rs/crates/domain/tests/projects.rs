//! projects 模块：创建、列表、详情、更新、删除与校验。

mod support;

use axum::http::StatusCode;
use serde_json::json;
use support::*;

#[tokio::test]
async fn projects_crud_and_validation() {
    let app = setup().await;

    // 列表包含夹具项目。
    let (status, body) = get(&app, "/api/projects", None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let projects = body["data"].as_array().expect("data 不是数组");
    assert!(
        projects.iter().any(|item| item["id"] == app.project_id),
        "列表缺少夹具项目: {body}"
    );
    // camelCase 字段。
    let fixture = projects
        .iter()
        .find(|item| item["id"] == app.project_id)
        .unwrap();
    assert_eq!(fixture["name"], "Test Project");
    assert_eq!(fixture["userId"], "local-user");
    assert_eq!(fixture["mode"], "manual");

    // 创建：201 + 关键字段。
    let (status, body) = post(
        &app,
        "/api/projects",
        None,
        json!({
            "name": "Book One",
            "description": "desc",
            "mode": "auto",
            "targetWordCount": 1200,
            "brief": { "premise": "a hidden ring" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let created = body["data"].clone();
    let id = created["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(created["name"], "Book One");
    assert_eq!(created["description"], "desc");
    assert_eq!(created["mode"], "auto");
    assert_eq!(created["targetWordCount"], 1200);
    assert_eq!(created["currentWordCount"], 0);
    assert_eq!(created["brief"]["premise"], "a hidden ring");

    // 详情。
    let (status, body) = get(&app, &format!("/api/projects/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["id"], id);
    assert_eq!(body["data"]["mode"], "auto");

    // 更新：只改提供的字段。
    let (status, body) = put(
        &app,
        &format!("/api/projects/{id}"),
        None,
        json!({ "name": "Book One Revised", "mode": "manual" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["name"], "Book One Revised");
    assert_eq!(body["data"]["mode"], "manual");
    assert_eq!(body["data"]["description"], "desc");
    assert_eq!(body["data"]["targetWordCount"], 1200);

    // 校验：空名称拒绝；纯空白与 TS `z.string().min(1)` 一样放行且原样保存。
    let (status, body) = post(&app, "/api/projects", None, json!({ "name": "" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_error_code(&body, "BAD_REQUEST");

    let (status, body) = post(&app, "/api/projects", None, json!({ "name": "   " })).await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["name"], "   ");

    let (status, body) = post(
        &app,
        "/api/projects",
        None,
        json!({ "name": "Bad Mode", "mode": "chaos" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/projects/{id}"),
        None,
        json!({ "mode": "chaos" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 未知项目 404。
    let (status, body) = get(&app, "/api/projects/does-not-exist", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_error_code(&body, "NOT_FOUND");

    // 更新校验：name 空串拒绝（TS zod min(1)）；未知项目 PUT 走 upsert。
    let (status, body) = put(
        &app,
        &format!("/api/projects/{id}"),
        None,
        json!({ "name": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 删除 → `{ data: { success: true } }`，随后详情 404。
    let (status, body) = delete(&app, &format!("/api/projects/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], true, "body={body}");

    let (status, body) = get(&app, &format!("/api/projects/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

/// PUT 不存在的项目 → 201 创建；删除项目时同时清理项目库文件。
#[tokio::test]
async fn project_put_upserts_and_delete_removes_project_db() {
    let app = setup().await;
    let project_id = "upsert-project";

    let (status, body) = put(
        &app,
        &format!("/api/projects/{project_id}"),
        None,
        json!({ "name": "Upserted Project", "mode": "auto" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], project_id);
    assert_eq!(body["data"]["name"], "Upserted Project");
    assert_eq!(body["data"]["mode"], "auto");
    assert_eq!(body["data"]["currentWordCount"], 0);

    // 通过章节创建真正生成项目库文件。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(project_id),
        json!({ "projectId": project_id, "title": "Upsert Chapter" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let project_db = app.db.project_db_path(project_id).expect("项目库路径");
    assert!(project_db.exists(), "项目库未创建: {}", project_db.display());

    let (status, body) = delete(&app, &format!("/api/projects/{project_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], true, "body={body}");
    assert!(!project_db.exists(), "删除项目后项目库仍残留: {}", project_db.display());
}

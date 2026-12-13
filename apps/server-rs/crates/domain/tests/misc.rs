//! snapshots / stats / credits：创建、列表/汇总、删除；search：仅参数校验。

mod support;

use axum::http::StatusCode;
use serde_json::json;
use support::*;

#[tokio::test]
async fn snapshots_crud_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter_id = create_chapter_fixture(&app).await;

    let (status, body) = post(
        &app,
        "/api/snapshots",
        Some(&project),
        json!({
            "chapterId": chapter_id,
            "content": "version one",
            "wordCount": 10,
            "label": "manual",
            "auto": false,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let snapshot = body["data"].clone();
    let id = snapshot["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(snapshot["chapterId"], chapter_id);
    assert_eq!(snapshot["content"], "version one");
    assert_eq!(snapshot["wordCount"], 10);
    assert_eq!(snapshot["auto"], false);
    assert!(
        snapshot["updatedAt"].as_i64().unwrap_or(0) > 0,
        "updatedAt 应为非零: {body}"
    );

    let (status, body) = get(
        &app,
        &format!("/api/snapshots/chapters/{chapter_id}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/snapshots/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["wordCount"], 10);

    // 校验：负字数 / 缺 content。
    let (status, body) = post(
        &app,
        "/api/snapshots",
        Some(&project),
        json!({ "chapterId": chapter_id, "content": "x", "wordCount": -1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/snapshots",
        Some(&project),
        json!({ "chapterId": chapter_id, "wordCount": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/snapshots/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = get(&app, &format!("/api/snapshots/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    // 作用域：列表缺 header → 400；未知项目 → 404。
    let (status, body) = get(
        &app,
        &format!("/api/snapshots/chapters/{chapter_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/snapshots",
        Some(&missing),
        json!({ "chapterId": chapter_id, "content": "x", "wordCount": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn stats_create_list_summary_delete_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/stats",
        Some(&project),
        json!({
            "id": "stats-1",
            "projectId": project,
            "date": "2024-01-01",
            "wordCount": 100,
            "duration": 5,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let created = body["data"].clone();
    // 创建响应与 TS 一致：不含 id（但支持客户端提供 id）。
    assert_eq!(created["projectId"], project);
    assert_eq!(created["date"], "2024-01-01");
    assert_eq!(created["wordCount"], 100);
    assert_eq!(created["duration"], 5);

    let (status, body) = get(&app, &format!("/api/stats/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let list = body["data"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["wordCount"], 100);
    assert_eq!(list[0]["date"], "2024-01-01");

    let (status, body) = get(
        &app,
        &format!("/api/stats/projects/{project}/summary"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let summary = &body["data"];
    assert_eq!(summary["totalWords"], 100);
    assert_eq!(summary["totalDays"], 1);
    assert_eq!(summary["avgPerDay"], 100);
    assert_eq!(summary["last7Days"].as_array().unwrap().len(), 7);

    // 校验：日期格式 / body 缺 projectId。
    let (status, body) = post(
        &app,
        "/api/stats",
        Some(&project),
        json!({ "projectId": project, "date": "2024/01/01", "wordCount": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/stats",
        Some(&project),
        json!({ "date": "2024-01-01", "wordCount": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 删除：成功；再次删除 → 404。
    let (status, body) = delete(&app, "/api/stats/stats-1", Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = delete(&app, "/api/stats/stats-1", Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    // 作用域。
    let (status, body) = get(
        &app,
        &format!("/api/stats/projects/{project}/summary"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = get(&app, &format!("/api/stats/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn credits_crud_validation_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 1,
            "type": "gain",
            "amount": 10,
            "reason": "reward",
            "tags": ["main"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let credit = body["data"].clone();
    let id = credit["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(credit["projectId"], project);
    assert_eq!(credit["characterId"], "c1");
    assert_eq!(credit["type"], "gain");
    assert_eq!(credit["amount"].as_f64(), Some(10.0));
    assert_eq!(credit["tags"], json!(["main"]));

    let (status, body) = get(&app, &format!("/api/credits/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/credits/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/credits/{id}"),
        Some(&project),
        json!({ "amount": 20 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["amount"].as_f64(), Some(20.0));
    assert_eq!(body["data"]["type"], "gain");

    // 校验：gift 的 amount 必须为 0；gain 的 amount 必须为正。
    let (status, body) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 1,
            "type": "gift",
            "amount": 10,
            "reason": "gift",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 1,
            "type": "gain",
            "amount": 0,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/credits/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    // 作用域。
    let (status, body) = post(
        &app,
        "/api/credits",
        None,
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 1,
            "type": "gain",
            "amount": 1,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/credits",
        Some(&missing),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 1,
            "type": "gain",
            "amount": 1,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/credits/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn search_parameter_validation_does_not_use_network() {
    let app = setup().await;

    // 每个用例都在进入网络搜索前被参数校验拦下（4 次 < 10 次/分钟限流）。
    let cases = [
        ("empty query", json!({ "query": "" })),
        ("too long", json!({ "query": "a".repeat(501) })),
        ("maxResults lower bound", json!({ "query": "rust", "maxResults": 0 })),
        ("maxResults upper bound", json!({ "query": "rust", "maxResults": 21 })),
    ];

    for (label, body) in cases {
        let (status, response) = post(&app, "/api/search", None, body).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{label} 应返回 400: {response}"
        );
        assert_error_code(&response, "BAD_REQUEST");
    }
}

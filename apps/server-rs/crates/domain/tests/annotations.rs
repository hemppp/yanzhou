//! foreshadows / earmarks / annotations：创建、列表、PUT upsert、更新、删除 +
//! 项目作用域错误。

mod support;

use axum::http::StatusCode;
use serde_json::json;
use support::*;

#[tokio::test]
async fn foreshadows_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/foreshadows",
        Some(&project),
        json!({
            "projectId": project,
            "description": "The hidden ring",
            "type": "identity",
            "seedChapter": 1,
            "hints": [{ "chapter": 2, "text": "ring gleams" }],
            "relatedCharacters": ["c1"],
            "tags": ["main"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let foreshadow = body["data"].clone();
    let id = foreshadow["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(foreshadow["description"], "The hidden ring");
    assert_eq!(foreshadow["type"], "identity");
    assert_eq!(foreshadow["status"], "planted");
    assert_eq!(foreshadow["seedChapter"], 1);
    assert_eq!(foreshadow["hints"].as_array().unwrap().len(), 1);
    assert_eq!(foreshadow["relatedCharacters"], json!(["c1"]));

    // 列表 / active / overdue（无回收章节）都包含。
    let (status, body) = get(&app, &format!("/api/foreshadows/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(
        &app,
        &format!("/api/foreshadows/projects/{project}/active"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(
        &app,
        &format!("/api/foreshadows/projects/{project}/overdue"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/foreshadows/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // 部分更新。
    let (status, body) = put(
        &app,
        &format!("/api/foreshadows/{id}"),
        Some(&project),
        json!({ "status": "hinted" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["status"], "hinted");
    assert_eq!(body["data"]["description"], "The hidden ring");

    // PUT upsert：不存在 → 201。
    let (status, body) = put(
        &app,
        "/api/foreshadows/foreshadow-new",
        Some(&project),
        json!({
            "projectId": project,
            "description": "New seed",
            "type": "fate",
            "seedChapter": 3,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "foreshadow-new");

    // 校验：非法 type / 非法 hints。
    let (status, body) = post(
        &app,
        "/api/foreshadows",
        Some(&project),
        json!({
            "projectId": project,
            "description": "Bad",
            "type": "unknown",
            "seedChapter": 1,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/foreshadows",
        Some(&project),
        json!({
            "projectId": project,
            "description": "Bad hints",
            "type": "identity",
            "seedChapter": 1,
            "hints": [{ "text": "missing chapter" }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/foreshadows/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    // 作用域。
    let (status, body) = post(
        &app,
        "/api/foreshadows",
        None,
        json!({ "projectId": project, "description": "d", "type": "identity", "seedChapter": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/foreshadows",
        Some(&missing),
        json!({ "projectId": project, "description": "d", "type": "identity", "seedChapter": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/foreshadows/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn earmarks_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter_id = create_chapter_fixture(&app).await;

    let (status, body) = post(
        &app,
        "/api/earmarks",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "foreshadow_seed",
            "description": "seed",
            "probability": 50,
            "tags": ["x"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let earmark = body["data"].clone();
    let id = earmark["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(earmark["chapterId"], chapter_id);
    assert_eq!(earmark["type"], "foreshadow_seed");
    assert_eq!(earmark["probability"].as_f64(), Some(50.0));

    let (status, body) = get(&app, &format!("/api/earmarks/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/earmarks/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/earmarks/{id}"),
        Some(&project),
        json!({ "description": "seed revised" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["description"], "seed revised");
    assert_eq!(body["data"]["chapterId"], chapter_id);

    // PUT upsert。
    let (status, body) = put(
        &app,
        "/api/earmarks/earmark-new",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "possibility",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "earmark-new");

    // 校验：缺 chapterId / 概率越界 / 非法 type。
    let (status, body) = post(
        &app,
        "/api/earmarks",
        Some(&project),
        json!({ "projectId": project, "type": "possibility" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/earmarks",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "possibility",
            "probability": 101,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/earmarks",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "unknown",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/earmarks/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    // 作用域。
    let (status, body) = post(
        &app,
        "/api/earmarks",
        None,
        json!({ "projectId": project, "chapterId": chapter_id, "type": "possibility" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/earmarks",
        Some(&missing),
        json!({ "projectId": project, "chapterId": chapter_id, "type": "possibility" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/earmarks/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn annotations_crud_upsert_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter_id = create_chapter_fixture(&app).await;

    let (status, body) = post(
        &app,
        "/api/annotations",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "character",
            "startOffset": 0,
            "endOffset": 5,
            "selectedText": "Alice",
            "targetId": "c1",
            "targetType": "character",
            "color": "yellow",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let annotation = body["data"].clone();
    let id = annotation["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(annotation["chapterId"], chapter_id);
    assert_eq!(annotation["type"], "character");
    assert_eq!(annotation["startOffset"], 0);
    assert_eq!(annotation["endOffset"], 5);
    assert_eq!(annotation["selectedText"], "Alice");

    let (status, body) = get(&app, &format!("/api/annotations/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/annotations/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/annotations/{id}"),
        Some(&project),
        json!({ "selectedText": "Alicia", "color": "red" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["selectedText"], "Alicia");
    assert_eq!(body["data"]["color"], "red");
    assert_eq!(body["data"]["startOffset"], 0);

    // PUT upsert。
    let (status, body) = put(
        &app,
        "/api/annotations/annotation-new",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "item",
            "startOffset": 6,
            "endOffset": 10,
            "selectedText": "sword",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "annotation-new");

    // 校验：缺 selectedText / 负偏移 / 非法 targetType。
    let (status, body) = post(
        &app,
        "/api/annotations",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "character",
            "startOffset": 0,
            "endOffset": 5,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/annotations",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "character",
            "startOffset": -1,
            "endOffset": 5,
            "selectedText": "x",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/annotations",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "character",
            "startOffset": 0,
            "endOffset": 5,
            "selectedText": "x",
            "targetType": "unknown",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = delete(&app, &format!("/api/annotations/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    // 作用域。
    let (status, body) = post(
        &app,
        "/api/annotations",
        None,
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "character",
            "startOffset": 0,
            "endOffset": 5,
            "selectedText": "x",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/annotations",
        Some(&missing),
        json!({
            "projectId": project,
            "chapterId": chapter_id,
            "type": "character",
            "startOffset": 0,
            "endOffset": 5,
            "selectedText": "x",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/annotations/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

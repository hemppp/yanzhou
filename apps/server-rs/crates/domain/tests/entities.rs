//! characters / items / locations / events：创建、列表、详情、更新、删除 +
//! 项目作用域错误（缺 `X-Project-Id`、未知项目）。

mod support;

use axum::http::StatusCode;
use serde_json::json;
use support::*;

#[tokio::test]
async fn characters_crud_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/characters",
        Some(&project),
        json!({
            "projectId": project,
            "name": "Alice",
            "aliases": ["A", "Ali"],
            "states": ["young"],
            "tags": ["hero"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let character = body["data"].clone();
    let id = character["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(character["projectId"], project);
    assert_eq!(character["name"], "Alice");
    assert_eq!(character["aliases"], json!(["A", "Ali"]));
    assert_eq!(character["states"], json!(["young"]));
    assert_eq!(character["tags"], json!(["hero"]));

    // 列表 / 详情。
    let (status, body) = get(&app, &format!("/api/characters/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/characters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["name"], "Alice");

    // 更新：未提供的 JSON 列保留原值。
    let (status, body) = put(
        &app,
        &format!("/api/characters/{id}"),
        Some(&project),
        json!({ "name": "Alicia", "tags": ["hero", "lead"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["name"], "Alicia");
    assert_eq!(body["data"]["aliases"], json!(["A", "Ali"]));
    assert_eq!(body["data"]["tags"], json!(["hero", "lead"]));

    // PUT upsert：不存在的 id → 201。
    let (status, body) = put(
        &app,
        "/api/characters/character-new",
        Some(&project),
        json!({ "projectId": project, "name": "Bob" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["id"], "character-new");

    // 删除 → `{data:{success:true}}`，随后详情 404。
    let (status, body) = delete(&app, &format!("/api/characters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = get(&app, &format!("/api/characters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    // 作用域：缺 header → 400；未知项目 → 404；详情缺 header → 400。
    let (status, body) = post(
        &app,
        "/api/characters",
        None,
        json!({ "projectId": project, "name": "No Header" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_error_code(&body, "BAD_REQUEST");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/characters",
        Some(&missing),
        json!({ "projectId": project, "name": "Unknown Project" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/characters/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, "/api/characters/character-new", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
}

#[tokio::test]
async fn items_crud_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/items",
        Some(&project),
        json!({
            "projectId": project,
            "name": "Sword",
            "type": "weapon",
            "description": "old",
            "creditPrice": 25,
            "tags": ["combat"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let item = body["data"].clone();
    let id = item["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(item["type"], "weapon");
    assert_eq!(item["creditPrice"].as_f64(), Some(25.0));
    assert_eq!(item["tags"], json!(["combat"]));

    let (status, body) = get(&app, &format!("/api/items/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["id"] == id));

    let (status, body) = get(&app, &format!("/api/items/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/items/{id}"),
        Some(&project),
        json!({ "description": "sharp", "creditPrice": 30 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["description"], "sharp");
    assert_eq!(body["data"]["creditPrice"].as_f64(), Some(30.0));

    // 非法积分定价。
    let (status, body) = post(
        &app,
        "/api/items",
        Some(&project),
        json!({ "projectId": project, "name": "Free", "creditPrice": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // PUT upsert。
    let (status, body) = put(
        &app,
        "/api/items/item-new",
        Some(&project),
        json!({ "projectId": project, "name": "Shield" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");

    let (status, body) = delete(&app, &format!("/api/items/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = get(&app, &format!("/api/items/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = post(
        &app,
        "/api/items",
        None,
        json!({ "projectId": project, "name": "No Header" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/items",
        Some(&missing),
        json!({ "projectId": project, "name": "Unknown" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/items/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn locations_crud_nullable_coords_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/locations",
        Some(&project),
        json!({
            "projectId": project,
            "name": "Forest",
            "latitude": 1.5,
            "longitude": 2.5,
            "mapZoom": 3,
            "world": "A",
            "tags": ["wild"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let location = body["data"].clone();
    let id = location["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(location["latitude"].as_f64(), Some(1.5));
    assert_eq!(location["longitude"].as_f64(), Some(2.5));
    assert_eq!(location["mapZoom"], 3);
    assert_eq!(location["world"], "A");

    let (status, body) = get(&app, &format!("/api/locations/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["id"] == id));

    let (status, body) = get(&app, &format!("/api/locations/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // 显式 null 清空经纬度；未提供的 mapZoom 保留。
    let (status, body) = put(
        &app,
        &format!("/api/locations/{id}"),
        Some(&project),
        json!({ "latitude": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]["latitude"].is_null(), "body={body}");
    assert_eq!(body["data"]["mapZoom"], 3);

    let (status, body) = put(
        &app,
        "/api/locations/location-new",
        Some(&project),
        json!({ "projectId": project, "name": "Desert" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");

    let (status, body) = delete(&app, &format!("/api/locations/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = post(
        &app,
        "/api/locations",
        None,
        json!({ "projectId": project, "name": "No Header" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/locations",
        Some(&missing),
        json!({ "projectId": project, "name": "Unknown" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/locations/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn events_crud_validation_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    let (status, body) = post(
        &app,
        "/api/events",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Duel",
            "description": "at dawn",
            "chapter": 2,
            "participants": ["c1"],
            "tags": ["climax"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let event = body["data"].clone();
    let id = event["id"].as_str().expect("缺少 id").to_string();
    assert_eq!(event["title"], "Duel");
    assert_eq!(event["chapter"], 2);
    assert_eq!(event["participants"], json!(["c1"]));

    let (status, body) = get(&app, &format!("/api/events/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["id"] == id));

    let (status, body) = get(&app, &format!("/api/events/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = put(
        &app,
        &format!("/api/events/{id}"),
        Some(&project),
        json!({ "title": "Duel Revised" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["title"], "Duel Revised");
    assert_eq!(body["data"]["chapter"], 2);

    // 必填校验：缺少 / 负数 chapter。
    let (status, body) = post(
        &app,
        "/api/events",
        Some(&project),
        json!({ "projectId": project, "title": "No Chapter" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = post(
        &app,
        "/api/events",
        Some(&project),
        json!({ "projectId": project, "title": "Bad Chapter", "chapter": -1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let (status, body) = put(
        &app,
        "/api/events/event-new",
        Some(&project),
        json!({ "projectId": project, "title": "New Event", "chapter": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");

    let (status, body) = delete(&app, &format!("/api/events/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let (status, body) = post(
        &app,
        "/api/events",
        None,
        json!({ "projectId": project, "title": "No Header", "chapter": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = post(
        &app,
        "/api/events",
        Some(&missing),
        json!({ "projectId": project, "title": "Unknown", "chapter": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(&app, &format!("/api/events/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

//! 角色模块 P0：关系规范化、级联、合并与出场章节。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

fn data_id(body: &Value) -> String {
    body["data"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("缺少 data.id: {body}"))
        .to_string()
}

async fn create_character(app: &TestApp, project: &str, name: &str) -> String {
    let (status, body) = post(
        app,
        "/api/characters",
        Some(project),
        json!({ "projectId": project, "name": name }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    data_id(&body)
}

async fn create_chapter(app: &TestApp, project: &str, title: &str) -> String {
    let (status, body) = post(
        app,
        "/api/chapters",
        Some(project),
        json!({ "projectId": project, "title": title }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    data_id(&body)
}

#[tokio::test]
async fn relations_validate_upsert_back_relations_and_precise_delete() {
    let app = setup().await;
    let project = app.project_id.clone();
    let alice = create_character(&app, &project, "Alice").await;
    let bob = create_character(&app, &project, "Bob").await;

    let (status, body) = post(
        &app,
        &format!("/api/characters/{alice}/relations"),
        Some(&project),
        json!({ "type": "friend" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_code(&body, "BAD_REQUEST");

    let (status, _) = post(
        &app,
        &format!("/api/characters/{alice}/relations"),
        Some(&project),
        json!({ "targetId": alice, "type": "friend" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = post(
        &app,
        &format!("/api/characters/{alice}/relations"),
        Some(&project),
        json!({ "targetId": "missing-character", "type": "friend" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for invalid_type in ["   ", &"x".repeat(65), "bad\nkind"] {
        let (status, _) = post(
            &app,
            &format!("/api/characters/{alice}/relations"),
            Some(&project),
            json!({ "targetId": bob, "type": invalid_type }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "type={invalid_type:?}");
    }

    let (status, body) = post(
        &app,
        &format!("/api/characters/{alice}/relations"),
        Some(&project),
        json!({
            "targetId": bob,
            "type": "friend",
            "direction": "from",
            "description": "old"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");

    let (status, body) = post(
        &app,
        &format!("/api/characters/{alice}/relations"),
        Some(&project),
        json!({
            "targetId": bob,
            "type": " friend ",
            "direction": "invalid",
            "description": "new"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let relations = body["data"]["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 1, "body={body}");
    assert_eq!(relations[0]["direction"], "mutual");
    assert_eq!(relations[0]["description"], "new");

    let (status, body) = post(
        &app,
        &format!("/api/characters/{alice}/relations"),
        Some(&project),
        json!({ "targetId": bob, "type": "rival", "direction": "from" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["relations"].as_array().unwrap().len(), 2);

    let (status, body) = get(&app, &format!("/api/characters/{bob}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let back = body["data"]["backRelations"].as_array().unwrap();
    assert_eq!(back.len(), 2, "body={body}");
    let rival = back
        .iter()
        .find(|relation| relation["type"] == "rival")
        .expect("缺少 rival 入边");
    assert_eq!(rival["sourceId"], alice);
    assert_eq!(rival["direction"], "to");
    assert_eq!(rival["mirror"], true);

    let (status, body) = delete(
        &app,
        &format!("/api/characters/{alice}/relations/{bob}?type=friend"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["meta"]["deletedCount"], 1);
    assert_eq!(body["data"]["relations"].as_array().unwrap().len(), 1);

    let (status, body) = delete(
        &app,
        &format!("/api/characters/{alice}/relations/{bob}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["meta"]["deletedCount"], 1);
    assert!(body["data"]["relations"].as_array().unwrap().is_empty());

    let (status, body) = delete(
        &app,
        &format!("/api/characters/{alice}/relations/{bob}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["meta"]["deletedCount"], 0);
}

#[tokio::test]
async fn put_sanitizes_relations_and_chapters_and_delete_cleans_inbound_edges() {
    let app = setup().await;
    let project = app.project_id.clone();
    let alice = create_character(&app, &project, "Alice").await;
    let bob = create_character(&app, &project, "Bob").await;
    let carol = create_character(&app, &project, "Zephyr").await;
    let chapter1 = create_chapter(&app, &project, "One").await;
    let chapter2 = create_chapter(&app, &project, "Two").await;
    let long_description = "x".repeat(1005);

    let (status, body) = put(
        &app,
        &format!("/api/characters/{alice}"),
        Some(&project),
        json!({
            "name": "Alice",
            "relations": [
                { "targetId": bob, "type": "friend", "direction": "from", "description": "old" },
                { "targetId": alice, "type": "self" },
                { "targetId": "missing-character", "type": "friend" },
                { "targetId": carol, "type": "mirror", "mirror": true },
                { "targetId": carol, "type": "source", "sourceId": bob },
                { "targetId": carol, "type": "   " },
                {
                    "targetId": bob,
                    "type": " friend ",
                    "direction": "bogus",
                    "description": long_description
                },
                { "targetId": carol, "type": "rival", "direction": "to" }
            ],
            "chapters": [chapter1, chapter1, 1, { "id": chapter2 }, chapter2, "missing"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let relations = body["data"]["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 2, "body={body}");
    let friend = relations
        .iter()
        .find(|relation| relation["type"] == "friend")
        .unwrap();
    assert_eq!(friend["targetId"], bob);
    assert_eq!(friend["direction"], "mutual");
    assert_eq!(
        friend["description"].as_str().unwrap().chars().count(),
        1000
    );
    assert_eq!(body["data"]["chapters"], json!([chapter1, chapter2]));

    let (status, body) = put(
        &app,
        &format!("/api/characters/{bob}"),
        Some(&project),
        json!({
            "relations": [
                { "targetId": alice, "type": "friend" },
                { "targetId": carol, "type": "friend" }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let (status, body) = put(
        &app,
        &format!("/api/characters/{carol}"),
        Some(&project),
        json!({ "relations": [{ "targetId": alice, "type": "enemy" }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = delete(&app, &format!("/api/characters/{alice}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["removedRelations"], 2);

    let (_, body) = get(&app, &format!("/api/characters/{bob}"), Some(&project)).await;
    assert_eq!(body["data"]["relations"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"]["relations"][0]["targetId"], carol);
    let (_, body) = get(&app, &format!("/api/characters/{carol}"), Some(&project)).await;
    assert!(body["data"]["relations"].as_array().unwrap().is_empty());

    let (status, body) = delete(&app, &format!("/api/characters/{alice}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["removedRelations"], 0);
}

#[tokio::test]
async fn merge_rewrites_third_party_edges_and_keeps_chapter_id_union() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter1 = create_chapter(&app, &project, "One").await;
    let chapter2 = create_chapter(&app, &project, "Two").await;
    let third = create_character(&app, &project, "Zephyr").await;
    let secondary = create_character(&app, &project, "Bob").await;
    let primary = create_character(&app, &project, "Alexander").await;

    for (owner, target, relation_type, description) in [
        (&third, &secondary, "friend", "secondary-side"),
        (&third, &primary, "friend", "primary-side"),
        (&primary, &secondary, "old", "drop-primary"),
        (&secondary, &primary, "old", "drop-secondary"),
        (&secondary, &third, "ally", "keep"),
    ] {
        let (status, body) = post(
            &app,
            &format!("/api/characters/{owner}/relations"),
            Some(&project),
            json!({
                "targetId": target,
                "type": relation_type,
                "description": description
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "body={body}");
    }
    put(
        &app,
        &format!("/api/characters/{primary}"),
        Some(&project),
        json!({ "chapters": [chapter2] }),
    )
    .await;
    put(
        &app,
        &format!("/api/characters/{secondary}"),
        Some(&project),
        json!({ "chapters": [chapter1] }),
    )
    .await;

    let (status, body) = post(
        &app,
        &format!("/api/characters/{secondary}/merge/{primary}"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let character = &body["data"]["character"];
    assert_eq!(character["id"], primary);
    assert_eq!(character["chapters"], json!([chapter2, chapter1]));
    assert!(character["relations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|relation| relation["targetId"] != secondary));
    let ally = character["relations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|relation| relation["type"] == "ally")
        .expect("缺少 secondary -> third 的 ally 关系");
    assert_eq!(ally["targetId"], third);

    let (_, body) = get(&app, &format!("/api/characters/{third}"), Some(&project)).await;
    let relations = body["data"]["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 1, "body={body}");
    assert_eq!(relations[0]["targetId"], primary);
    assert_eq!(relations[0]["description"], "primary-side");
}

#[tokio::test]
async fn appearances_use_chapter_ids_exclude_annotations_and_survive_chapter_delete() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter1 = create_chapter(&app, &project, "One").await;
    let chapter2 = create_chapter(&app, &project, "Two").await;
    let chapter3 = create_chapter(&app, &project, "Three").await;
    let chapter4 = create_chapter(&app, &project, "Four").await;
    let character = create_character(&app, &project, "Alice").await;
    let only_deleted_chapter =
        create_character(&app, &project, "Bob").await;

    let (status, body) = put(
        &app,
        &format!("/api/characters/{character}"),
        Some(&project),
        json!({ "chapters": [chapter3, chapter1, chapter2] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let (status, body) = put(
        &app,
        &format!("/api/characters/{only_deleted_chapter}"),
        Some(&project),
        json!({ "chapters": [chapter2] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = post(
        &app,
        "/api/annotations",
        Some(&project),
        json!({
            "projectId": project,
            "chapterId": chapter4,
            "type": "character",
            "startOffset": 0,
            "endOffset": 2,
            "selectedText": "Alice",
            "targetId": character,
            "targetType": "character"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");

    let (status, body) = get(
        &app,
        &format!("/api/characters/{character}/appearances"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|appearance| appearance["chapterId"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![chapter1.as_str(), chapter2.as_str(), chapter3.as_str()]
    );

    let (status, body) = delete(
        &app,
        &format!("/api/chapters/{chapter2}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (status, body) = get(
        &app,
        &format!("/api/characters/{character}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["chapters"], json!([chapter3, chapter1]));

    let (status, body) = get(
        &app,
        &format!("/api/characters/{only_deleted_chapter}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]["chapters"].as_array().unwrap().is_empty());

    let (_, body) = get(
        &app,
        &format!("/api/characters/{character}/appearances"),
        Some(&project),
    )
    .await;
    let ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|appearance| appearance["chapterId"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![chapter1.as_str(), chapter3.as_str()]
    );
}

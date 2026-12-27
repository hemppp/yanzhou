//! 世界地图 2.0 后端：地点章节 ID 规范化、投影、删章联动与 assign-coords v2。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

fn created_id(body: &Value) -> String {
    body["data"]["id"]
        .as_str()
        .expect("创建响应缺少 id")
        .to_string()
}

async fn create_location(app: &TestApp, body: Value) -> String {
    let project = app.project_id.clone();
    let mut body = body;
    body["projectId"] = json!(project);
    let (status, response) = post(app, "/api/locations", Some(&project), body).await;
    assert_eq!(status, StatusCode::CREATED, "创建地点失败: {response}");
    created_id(&response)
}

fn location<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["data"]["locations"]
        .as_array()
        .or_else(|| body["data"].as_array())
        .expect("locations 不是数组")
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("找不到地点 {id}: {body}"))
}

#[tokio::test]
async fn locations_normalize_chapter_ids_and_relation_anchors() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter_fixture(&app).await;
    let c2 = create_chapter_fixture(&app).await;

    let (status, body) = post(
        &app,
        "/api/locations",
        Some(&project),
        json!({
            "projectId": project,
            "name": "山门",
            "chapters": [1, "c2", "missing", 2.0, 1],
            "relations": [
                {
                    "targetId": "loc-b",
                    "targetKind": "location",
                    "type": "nearby",
                    "chapter": 1,
                    "description": "保留"
                },
                {
                    "targetId": "char-a",
                    "targetKind": "character",
                    "type": "located_in",
                    "chapterId": c2
                },
                {
                    "targetId": "loc-c",
                    "targetKind": "location",
                    "type": "related_to",
                    "chapterId": "missing",
                    "chapter": 2,
                    "description": "只删锚点"
                },
                {
                    "targetId": "loc-d",
                    "targetKind": "location",
                    "type": "routes_to"
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let id = created_id(&body);
    assert_eq!(body["data"]["chapters"], json!([c1, c2]));
    let relations = body["data"]["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 4);
    assert_eq!(relations[0]["chapterId"], c1);
    assert_eq!(relations[0]["chapter"], 1);
    assert_eq!(relations[1]["chapterId"], c2);
    assert_eq!(relations[1]["chapter"], 2);
    assert!(
        relations[2].get("chapterId").is_none() && relations[2].get("chapter").is_none(),
        "无效锚点不得回退数字 chapter: {relations:?}"
    );
    assert_eq!(relations[2]["description"], "只删锚点");
    assert!(relations[3].get("chapterId").is_none());
    assert!(relations[3].get("chapter").is_none());

    let (status, body) = put(
        &app,
        &format!("/api/locations/{id}"),
        Some(&project),
        json!({
            "chapters": ["missing", 1, c2],
            "relations": [{
                "targetId": "loc-z",
                "targetKind": "location",
                "type": "nearby",
                "chapter": 2
            }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["chapters"], json!([c1, c2]));
    assert_eq!(body["data"]["relations"][0]["chapterId"], c2);
    assert_eq!(body["data"]["relations"][0]["chapter"], 2);

    let (status, body) = post(
        &app,
        "/api/locations",
        Some(&project),
        json!({ "projectId": project, "name": "坏章节", "chapters": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_eq!(body["error"]["message"], "chapters 必须是数组");

    let (status, body) = put(
        &app,
        &format!("/api/locations/{id}"),
        Some(&project),
        json!({ "relations": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_eq!(body["error"]["message"], "relations 必须是数组");
}

#[tokio::test]
async fn location_projection_keeps_deleted_chapter_ids_and_nulls_order() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter_fixture(&app).await;
    let c2 = create_chapter_fixture(&app).await;
    let c3 = create_chapter_fixture(&app).await;

    let (status, body) = delete(&app, &format!("/api/chapters/{c2}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "删除章节失败: {body}");

    let id = create_location(
        &app,
        json!({
            "name": "投影测试",
            "chapters": [c1, c2, c3],
            "relations": [
                { "targetId": "a", "targetKind": "location", "type": "nearby", "chapterId": c1 },
                { "targetId": "b", "targetKind": "character", "type": "located_in", "chapterId": c2 },
                { "targetId": "c", "targetKind": "location", "type": "route" }
            ]
        }),
    )
    .await;

    let (status, body) = get(
        &app,
        &format!("/api/locations/projects/{project}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let entry = location(&body, &id);
    assert_eq!(entry["chapters"], json!([c1, c2, c3]));
    assert_eq!(entry["relations"][0]["chapterId"], c1);
    assert_eq!(entry["relations"][0]["chapter"], 1);
    assert_eq!(entry["relations"][1]["chapterId"], c2);
    assert!(
        entry["relations"][1]["chapter"].is_null(),
        "回收站章节应投影为 null: {entry}"
    );
    assert!(entry["relations"][2].get("chapter").is_none());

    let (status, body) = get(&app, &format!("/api/locations/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["relations"][1]["chapterId"], c2);
    assert!(body["data"]["relations"][1]["chapter"].is_null());
}

#[tokio::test]
async fn chapter_delete_cleans_location_relations_but_content_clear_keeps_them() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter_fixture(&app).await;
    let c2 = create_chapter_fixture(&app).await;
    let target = create_location(&app, json!({ "name": "邻镇" })).await;
    let source = create_location(
        &app,
        json!({
            "name": "主城",
            "chapters": [c1, c2],
            "relations": [
                { "targetId": target, "targetKind": "location", "type": "nearby", "chapterId": c1 },
                { "targetId": target, "targetKind": "location", "type": "routes_to", "chapterId": c2 }
            ]
        }),
    )
    .await;

    let (status, body) = delete(&app, &format!("/api/chapters/{c1}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let locations = body["data"]["impact"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["key"] == "locations")
        .expect("删除报告缺少地点 section");
    let entry = locations["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == source)
        .expect("删除报告缺少地点 entry");
    assert!(
        entry["detail"]
            .as_str()
            .unwrap()
            .contains("章节引用 -1；关系锚点 -1（nearby → 邻镇）（保留地点）"),
        "detail={entry}"
    );

    let pool = app.db.project_pool(&project).await.expect("项目库");
    let (chapters, relations): (String, String) =
        sqlx::query_as("SELECT chapters, relations FROM locations WHERE id = ?")
            .bind(&source)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&chapters).unwrap(), json!([c2]));
    let relations = serde_json::from_str::<Value>(&relations).unwrap();
    assert_eq!(relations.as_array().unwrap().len(), 2);
    assert!(relations[0].get("chapterId").is_none());
    assert!(relations[0].get("chapter").is_none());
    assert_eq!(relations[1]["chapterId"], c2);

    // 清空正文：地点 chapters 引用清理，但关系锚点不动。
    let c3 = create_chapter_fixture(&app).await;
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
        json!({ "content": "旧正文".repeat(30), "wordCount": 90 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let clear_id = create_location(
        &app,
        json!({
            "name": "清空正文地点",
            "chapters": [c3],
            "relations": [{
                "targetId": target,
                "targetKind": "location",
                "type": "nearby",
                "chapterId": c3
            }]
        }),
    )
    .await;
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
        json!({ "content": "", "wordCount": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let (chapters, relations): (String, String) =
        sqlx::query_as("SELECT chapters, relations FROM locations WHERE id = ?")
            .bind(&clear_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&chapters).unwrap(), json!([]));
    assert_eq!(
        serde_json::from_str::<Value>(&relations).unwrap()[0]["chapterId"],
        c3
    );
}

#[tokio::test]
async fn assign_coords_v2_assigns_all_missing_groups_and_is_idempotent() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter_fixture(&app).await;
    let c2 = create_chapter_fixture(&app).await;

    let a = create_location(&app, json!({ "name": "A", "world": "玄界" })).await;
    let b = create_location(&app, json!({ "name": "B", "world": "玄界" })).await;
    let f = create_location(
        &app,
        json!({ "name": "F", "world": "玄界", "latitude": 12.5 }),
    )
    .await;
    let c = create_location(&app, json!({ "name": "C", "chapters": [c1] })).await;
    let g = create_location(&app, json!({ "name": "G", "chapters": [c1] })).await;
    let d = create_location(&app, json!({ "name": "D" })).await;
    let e = create_location(
        &app,
        json!({
            "name": "E",
            "world": "玄界",
            "latitude": 1.25,
            "longitude": -3.5,
            "relations": [{
                "targetId": "x",
                "targetKind": "location",
                "type": "nearby",
                "chapterId": c2
            }]
        }),
    )
    .await;

    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 6, "body={body}");
    for id in [&a, &b, &c, &d, &f, &g] {
        let value = location(&body, id);
        assert!(value["latitude"].is_number(), "missing latitude: {value}");
        assert!(value["longitude"].is_number(), "missing longitude: {value}");
        assert_eq!(value["mapZoom"], 8);
    }
    assert!(location(&body, &d)["latitude"].is_number());
    assert!(location(&body, &d)["longitude"].is_number());
    assert!(
        location(&body, &f)["latitude"].as_f64() != Some(12.5),
        "部分坐标应整体重算: {body}"
    );
    let e_value = location(&body, &e);
    assert_eq!(e_value["latitude"], 1.25);
    assert_eq!(e_value["longitude"], -3.5);
    assert_eq!(e_value["relations"][0]["chapter"], 2);

    let first = [&a, &b, &f]
        .iter()
        .map(|id| {
            let value = location(&body, id);
            (
                value["latitude"].as_f64().unwrap(),
                value["longitude"].as_f64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    for left in 0..first.len() {
        for right in (left + 1)..first.len() {
            let distance = ((first[left].0 - first[right].0).powi(2)
                + (first[left].1 - first[right].1).powi(2))
            .sqrt();
            assert!(distance >= 2.0, "同组坐标过近: {first:?}");
        }
    }
    let no_world_points = [&c, &g, &d]
        .iter()
        .map(|id| {
            let value = location(&body, id);
            (
                value["latitude"].as_f64().unwrap(),
                value["longitude"].as_f64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    for left in 0..no_world_points.len() {
        for right in (left + 1)..no_world_points.len() {
            let distance = ((no_world_points[left].0 - no_world_points[right].0).powi(2)
                + (no_world_points[left].1 - no_world_points[right].1).powi(2))
            .sqrt();
            assert!(
                distance >= 2.0,
                "未分世界地点坐标过近: {no_world_points:?}"
            );
        }
    }

    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 0, "body={body}");
    for (index, id) in [&a, &b, &f].iter().enumerate() {
        let value = location(&body, id);
        assert_eq!(value["latitude"].as_f64(), Some(first[index].0));
        assert_eq!(value["longitude"].as_f64(), Some(first[index].1));
    }
}

#[tokio::test]
async fn assign_coords_avoids_existing_points_in_each_world() {
    let app = setup().await;
    let project = app.project_id.clone();
    let anchor = create_location(
        &app,
        json!({
            "name": "中心",
            "world": "玄界",
            "latitude": 0,
            "longitude": 0
        }),
    )
    .await;
    let missing = create_location(&app, json!({ "name": "新地点", "world": "玄界" })).await;
    let lost_anchor = create_location(
        &app,
        json!({ "name": "未分世界中心", "latitude": 0, "longitude": 0 }),
    )
    .await;
    let lost_missing = create_location(&app, json!({ "name": "未分世界新地点" })).await;

    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 2, "body={body}");

    for id in [&anchor, &lost_anchor] {
        let value = location(&body, id);
        assert_eq!(value["latitude"], 0.0, "已有坐标不得覆盖: {value}");
        assert_eq!(value["longitude"], 0.0, "已有坐标不得覆盖: {value}");
    }
    for (id, origin) in [(&missing, &anchor), (&lost_missing, &lost_anchor)] {
        let value = location(&body, id);
        let origin = location(&body, origin);
        let latitude = value["latitude"].as_f64().expect("缺少 latitude");
        let longitude = value["longitude"].as_f64().expect("缺少 longitude");
        let distance = ((latitude - origin["latitude"].as_f64().unwrap()).powi(2)
            + (longitude - origin["longitude"].as_f64().unwrap()).powi(2))
        .sqrt();
        assert!(distance >= 2.0, "新坐标落在已有坐标 2° 内: {value}");
    }

    let missing_before = location(&body, &missing).clone();
    let lost_before = location(&body, &lost_missing).clone();
    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 0, "body={body}");
    assert_eq!(location(&body, &missing), &missing_before);
    assert_eq!(location(&body, &lost_missing), &lost_before);
}

#[tokio::test]
async fn chapter_delete_matches_integral_float_orders_in_location_refs() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter = create_chapter_fixture(&app).await;
    let pool = app.db.project_pool(&project).await.expect("项目库");
    let order: i64 = sqlx::query_scalar("SELECT \"order\" FROM chapters WHERE id = ?")
        .bind(&chapter)
        .fetch_one(&pool)
        .await
        .expect("读取章节 order");
    let order_float = order as f64;
    sqlx::query(
        "INSERT INTO locations (id, project_id, name, chapters, relations, created_at, updated_at) \
         VALUES ('loc-float-order', ?, '旧浮点章序地点', ?, ?, 1, 1)",
    )
    .bind(&project)
    .bind(json!([order_float]).to_string())
    .bind(
        json!([{
            "targetId": "char-a",
            "targetKind": "character",
            "type": "located_in",
            "chapter": order_float
        }])
        .to_string(),
    )
    .execute(&pool)
    .await
    .expect("插入旧浮点章序地点");

    let (status, body) = delete(&app, &format!("/api/chapters/{chapter}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    let (chapters, relations): (String, String) = sqlx::query_as(
        "SELECT chapters, relations FROM locations WHERE id = 'loc-float-order'",
    )
    .fetch_one(&pool)
    .await
    .expect("读取清理后的地点");
    assert_eq!(serde_json::from_str::<Value>(&chapters).unwrap(), json!([]));
    let relations = serde_json::from_str::<Value>(&relations).unwrap();
    assert_eq!(relations.as_array().map(Vec::len), Some(1), "关系本身应保留");
    assert_eq!(relations[0]["type"], "located_in");
    assert!(relations[0].get("chapter").is_none());
    assert!(relations[0].get("chapterId").is_none());
}

//! 角色合并（`merge-similar` / 手动合并）与地点坐标自动分配。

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

async fn create_character(app: &TestApp, project: &str, body: Value) -> String {
    let mut payload = body;
    payload["projectId"] = json!(project);
    let (status, body) = post(app, "/api/characters", Some(project), payload).await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    created_id(&body)
}

#[tokio::test]
async fn merge_similar_characters_combines_fields_and_items() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter1 = create_chapter_fixture(&app).await;
    let chapter2 = create_chapter_fixture(&app).await;
    let chapter3 = create_chapter_fixture(&app).await;
    let bob_id = create_character(&app, &project, json!({ "name": "Robert" })).await;
    let carol_id = create_character(&app, &project, json!({ "name": "Zephyr" })).await;

    // 名字相似（common char ratio = 1）但字段互补的两个角色。
    let alice_id = create_character(
        &app,
        &project,
        json!({
            "name": "Alice",
            "aliases": ["Al"],
            "states": [{ "chapter": 1, "field": "age", "newValue": "10" }],
            "relations": [{
                "targetId": bob_id,
                "type": "friend",
                "direction": "mutual",
                "description": "old"
            }],
            "chapters": [chapter1, chapter3],
            "tags": ["hero"],
            "backstory": "A-story",
        }),
    )
    .await;

    let alicia_id = create_character(
        &app,
        &project,
        json!({
            "name": "Alicia",
            "aliases": ["Ali"],
            "states": [
                { "chapter": 2, "field": "age", "newValue": "11" },
                { "chapter": 3, "field": "status", "newValue": "queen" }
            ],
            "relations": [
                {
                    "targetId": bob_id,
                    "type": "friend",
                    "direction": "mutual",
                    "description": "new"
                },
                { "targetId": carol_id, "type": "rival", "direction": "from" }
            ],
            "chapters": [chapter2],
            "tags": ["lead"],
            "backstory": "B-story",
        }),
    )
    .await;
    assert_ne!(alice_id, alicia_id);

    // 物品持有者应随被合并角色改挂到主角色（名字更长者 Alicia）。
    let (status, item_body) = post(
        &app,
        "/api/items",
        Some(&project),
        json!({
            "projectId": project,
            "name": "Sword",
            "holders": [{ "characterId": alice_id, "chapter": 1, "action": "gained" }],
            "currentHolders": [alice_id],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={item_body}");
    let item_id = created_id(&item_body);

    let (status, body) = post(
        &app,
        "/api/characters/merge-similar",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    assert_eq!(body["data"]["mergeCount"], 1);
    assert_eq!(
        body["data"]["mergeLog"],
        json!([{ "from": "Alice", "into": "Alicia" }])
    );

    let merged = body["data"]["mergedCharacters"]
        .as_array()
        .expect("mergedCharacters 不是数组");
    assert_eq!(merged.len(), 3, "body={body}");
    let character = merged
        .iter()
        .find(|character| character["id"].as_str() == Some(alicia_id.as_str()))
        .expect("缺少主角色 Alicia");
    assert_eq!(character["id"], alicia_id);
    assert_eq!(character["name"], "Alicia");
    assert_eq!(character["aliases"], json!(["Ali", "Al", "Alice"]));
    assert_eq!(
        character["chapters"],
        json!([chapter2, chapter1, chapter3])
    );
    assert_eq!(character["tags"], json!(["lead", "hero"]));
    assert_eq!(character["backstory"], "B-story\n\nA-story");

    let states = character["states"].as_array().unwrap();
    assert_eq!(states.len(), 2, "states={states:?}");
    assert_eq!(states[0]["field"], "age");
    assert_eq!(states[0]["newValue"], "11");
    assert_eq!(states[1]["field"], "status");

    let relations = character["relations"].as_array().unwrap();
    assert_eq!(relations.len(), 2, "relations={relations:?}");
    let bob = relations
        .iter()
        .find(|relation| relation["targetId"].as_str() == Some(bob_id.as_str()))
        .expect("缺少 bob 关系");
    assert_eq!(bob["description"], "new；old");

    let merged_items = body["data"]["mergedItems"].as_array().unwrap();
    let item = merged_items
        .iter()
        .find(|item| item["id"] == item_id)
        .expect("缺少被合并物品");
    assert_eq!(item["holders"][0]["characterId"], alicia_id);
    assert_eq!(item["currentHolders"], json!([alicia_id]));

    // 被合并角色已删除，主角色字段已落库。
    let (status, body) = get(
        &app,
        &format!("/api/characters/{alice_id}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(
        &app,
        &format!("/api/characters/{alicia_id}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["aliases"], json!(["Ali", "Al", "Alice"]));
    assert_eq!(
        body["data"]["chapters"],
        json!([chapter2, chapter1, chapter3])
    );
    assert_eq!(body["data"]["backstory"], "B-story\n\nA-story");

    let (_, list) = get(
        &app,
        &format!("/api/characters/projects/{project}"),
        None,
    )
    .await;
    assert_eq!(list["data"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn manual_merge_deletes_secondary_and_keeps_primary_fields() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter1 = create_chapter_fixture(&app).await;
    let chapter2 = create_chapter_fixture(&app).await;

    let bobby_id = create_character(
        &app,
        &project,
        json!({
            "name": "Bobby",
            "aliases": ["B"],
            "states": [{ "chapter": 1, "field": "mood", "newValue": "calm" }],
            "chapters": [chapter1],
            "tags": ["x"],
            "backstory": "bob-story",
        }),
    )
    .await;
    let alexander_id = create_character(
        &app,
        &project,
        json!({
            "name": "Alexander",
            "aliases": ["A"],
            "states": [
                { "chapter": 2, "field": "mood", "newValue": "angry" },
                { "chapter": 2, "field": "title", "newValue": "king" }
            ],
            "chapters": [chapter2],
            "tags": ["y"],
            "backstory": "alex-story",
        }),
    )
    .await;

    // 不存在的目标角色 → 404。
    let (status, body) = post(
        &app,
        &format!("/api/characters/{bobby_id}/merge/missing-character"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_error_code(&body, "NOT_FOUND");

    // 按名字长度选择主角色：Alexander（9）> Bobby（5），Bobby 被删除。
    let (status, body) = post(
        &app,
        &format!("/api/characters/{bobby_id}/merge/{alexander_id}"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["primaryId"], alexander_id);
    assert_eq!(body["data"]["deletedId"], bobby_id);

    let character = &body["data"]["character"];
    assert_eq!(character["id"], alexander_id);
    assert_eq!(character["name"], "Alexander");
    assert_eq!(character["aliases"], json!(["A", "B", "Bobby"]));
    assert_eq!(character["chapters"], json!([chapter2, chapter1]));
    assert_eq!(character["tags"], json!(["y", "x"]));
    assert_eq!(character["backstory"], "alex-story\n\nbob-story");

    let states = character["states"].as_array().unwrap();
    assert_eq!(states.len(), 2, "states={states:?}");
    assert_eq!(states[0]["field"], "mood");
    assert_eq!(states[0]["newValue"], "angry");
    assert_eq!(states[1]["field"], "title");

    let (status, body) = get(
        &app,
        &format!("/api/characters/{bobby_id}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    let (status, body) = get(
        &app,
        &format!("/api/characters/{alexander_id}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["aliases"], json!(["A", "B", "Bobby"]));
    assert_eq!(body["data"]["chapters"], json!([chapter2, chapter1]));
}

fn find_location<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["data"]["locations"]
        .as_array()
        .expect("locations 不是数组")
        .iter()
        .find(|location| location["id"] == id)
        .unwrap_or_else(|| panic!("找不到地点 {id}"))
}

#[tokio::test]
async fn assign_coords_handles_missing_partial_and_complete_coordinates() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter1 = create_chapter_fixture(&app).await;
    let chapter2 = create_chapter_fixture(&app).await;
    let chapter3 = create_chapter_fixture(&app).await;

    let forest_id = created_id(
        &post(
            &app,
            "/api/locations",
            Some(&project),
            json!({
                "projectId": project,
                "name": "Forest",
                "chapters": [chapter1]
            }),
        )
        .await
        .1,
    );
    let hill_id = created_id(
        &post(
            &app,
            "/api/locations",
            Some(&project),
            json!({
                "projectId": project,
                "name": "Hill",
                "chapters": [chapter2]
            }),
        )
        .await
        .1,
    );
    // v2：没有 world、没有章节的地点也要分配坐标。
    let no_chapters_id = created_id(
        &post(
            &app,
            "/api/locations",
            Some(&project),
            json!({ "projectId": project, "name": "Void" }),
        )
        .await
        .1,
    );

    // 1) 缺坐标：所有地点都被分配；无 world 的 Forest/Hill/Void
    //    共用「未分世界」地图，不能再从同一原点重叠铺开。
    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 3, "body={body}");

    let forest = find_location(&body, &forest_id);
    let hill = find_location(&body, &hill_id);
    let void = find_location(&body, &no_chapters_id);
    assert!(forest["latitude"].is_number(), "forest={forest}");
    assert!(forest["longitude"].is_number(), "forest={forest}");
    assert_eq!(forest["mapZoom"], 8);
    assert!(hill["latitude"].is_number(), "hill={hill}");
    assert!(hill["longitude"].is_number(), "hill={hill}");
    assert!(void["latitude"].is_number(), "void={void}");
    assert!(void["longitude"].is_number(), "void={void}");
    let mut points = Vec::new();
    for value in [forest, hill, void] {
        points.push((
            value["latitude"].as_f64().unwrap(),
            value["longitude"].as_f64().unwrap(),
        ));
    }
    for left in 0..points.len() {
        for right in (left + 1)..points.len() {
            let distance = ((points[left].0 - points[right].0).powi(2)
                + (points[left].1 - points[right].1).powi(2))
            .sqrt();
            assert!(
                distance >= 2.0,
                "无 world 地点不得重叠: {points:?}"
            );
        }
    }

    // 直接查库确认已持久化。
    let pool = app.db.project_pool(&project).await.expect("项目库");
    let (lat, lng, zoom): (Option<f64>, Option<f64>, Option<i64>) =
        sqlx::query_as("SELECT latitude, longitude, map_zoom FROM locations WHERE id = ?")
            .bind(&forest_id)
            .fetch_one(&pool)
            .await
            .expect("查询地点失败");
    assert_close(lat, forest["latitude"].as_f64());
    assert_close(lng, forest["longitude"].as_f64());
    assert_eq!(zoom, Some(8));

    let forest_lat = forest["latitude"].as_f64().unwrap();
    let forest_lng = forest["longitude"].as_f64().unwrap();

    // 2) 全部（可分配的）地点已有坐标：不再分配，坐标保持不变。
    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 0, "body={body}");
    let forest = find_location(&body, &forest_id);
    assert_close(forest["latitude"].as_f64(), Some(forest_lat));
    assert_close(forest["longitude"].as_f64(), Some(forest_lng));

    // 3) 部分坐标（只有 latitude）：补全 longitude，并重算 latitude/mapZoom。
    let valley_id = created_id(
        &post(
            &app,
            "/api/locations",
            Some(&project),
            json!({
                "projectId": project,
                "name": "Valley",
                "latitude": 12.5,
                "chapters": [chapter3],
            }),
        )
        .await
        .1,
    );

    let (status, body) = post(
        &app,
        "/api/locations/assign-coords",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["assignedCount"], 1, "body={body}");
    let valley = find_location(&body, &valley_id);
    assert!(valley["longitude"].is_number(), "valley={valley}");
    assert_eq!(valley["mapZoom"], 8);
    // 已有 latitude 会被重新计算覆盖（TS 对部分坐标同样整体赋值）。
    assert!(
        valley["latitude"].as_f64() != Some(12.5),
        "valley={valley}"
    );
    // 其他已分配地点不受影响。
    let forest = find_location(&body, &forest_id);
    assert_close(forest["latitude"].as_f64(), Some(forest_lat));
    assert_close(forest["longitude"].as_f64(), Some(forest_lng));
}

/// serde_json 默认浮点解析可能有 1 ULP 误差，坐标比较用近似相等。
fn assert_close(left: Option<f64>, right: Option<f64>) {
    let left = left.expect("左侧缺少坐标");
    let right = right.expect("右侧缺少坐标");
    assert!(
        (left - right).abs() < 1e-9,
        "坐标不一致: {left} vs {right}"
    );
}

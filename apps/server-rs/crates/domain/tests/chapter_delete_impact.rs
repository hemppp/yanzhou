//! 章节删除影响：清空正文安全范围、旧回收站无日志、章节锚点规范化与分页截断。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

async fn create_chapter_with_words(app: &TestApp, title: &str, words: i64) -> String {
    let (status, body) = post(
        app,
        "/api/chapters",
        Some(&app.project_id),
        json!({
            "projectId": app.project_id,
            "title": title,
            "content": "正文",
            "wordCount": words,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建章节失败: {body}");
    body["data"]["id"].as_str().expect("章节 id 缺失").to_string()
}

fn section<'a>(impact: &'a Value, key: &str) -> Option<&'a Value> {
    impact["sections"]
        .as_array()?
        .iter()
        .find(|section| section["key"] == key)
}

#[tokio::test]
async fn content_clear_only_cleans_existing_cascade_scope() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter_with_words(&app, "第一章", 100).await;
    let c2 = create_chapter_with_words(&app, "第二章", 100).await;
    let pool = app.db.project_pool(&project).await.expect("项目库");
    let t = 1_000_i64;

    for (id, name, chapters, states, relations) in [
        (
            "ch-a",
            "沈砚",
            json!([c1]),
            json!([{
                "chapterId": c1,
                "field": "境界",
                "oldValue": "炼气",
                "newValue": "筑基"
            }]),
            json!([{
                "targetId": "ch-b",
                "type": "friend",
                "direction": "to",
                "chapterId": c1
            }]),
        ),
        (
            "ch-b",
            "林疏",
            json!([c2]),
            json!([]),
            json!([]),
        ),
    ] {
        sqlx::query(
            "INSERT INTO characters \
             (id, project_id, name, chapters, states, relations, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&project)
        .bind(name)
        .bind(chapters.to_string())
        .bind(states.to_string())
        .bind(relations.to_string())
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入角色失败");
    }

    sqlx::query(
        "INSERT INTO items \
         (id, project_id, name, chapters, holders, current_holders, states, created_at, updated_at) \
         VALUES ('item-a', ?, '玉佩', ?, ?, ?, ?, ?, ?)",
    )
    .bind(&project)
    .bind(json!([c1]).to_string())
    .bind(json!([{
        "characterId": "ch-a",
        "chapterId": c1,
        "action": "gained"
    }]).to_string())
    .bind(json!(["ch-a"]).to_string())
    .bind(json!([{
        "chapterId": c1,
        "field": "状态",
        "oldValue": "完好",
        "newValue": "裂纹"
    }]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入物品失败");

    for (id, type_, amount) in [
        ("cr-gain", "gain", 50.0),
        ("cr-spend", "spend", 20.0),
        ("cr-gift", "gift", 0.0),
    ] {
        sqlx::query(
            "INSERT INTO credit_transactions \
             (id, project_id, character_id, chapter, chapter_id, type, amount, created_at, updated_at) \
             VALUES (?, ?, 'ch-a', 1, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&project)
        .bind(&c1)
        .bind(type_)
        .bind(amount)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入积分失败");
    }

    sqlx::query(
        "INSERT INTO timeline_events \
         (id, project_id, title, chapter, \"order\", type, created_at, updated_at) \
         VALUES ('tl-1', ?, '雨夜', 1, 1, 'event', ?, ?)",
    )
    .bind(&project)
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入时间线失败");
    sqlx::query(
        "INSERT INTO story_events (id, project_id, title, chapter, created_at, updated_at) \
         VALUES ('se-1', ?, '拜师', 1, ?, ?)",
    )
    .bind(&project)
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入故事事件失败");
    for (id, seed, payoff) in [("fs-seed", 1_i64, None::<i64>), ("fs-payoff", 2, Some(1))] {
        sqlx::query(
            "INSERT INTO foreshadows \
             (id, project_id, description, type, seed_chapter, payoff_chapter, created_at, updated_at) \
             VALUES (?, ?, ?, 'plot', ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&project)
        .bind(id)
        .bind(seed)
        .bind(payoff)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入伏笔失败");
    }
    sqlx::query(
        "INSERT INTO locations (id, project_id, name, chapters, created_at, updated_at) \
         VALUES ('loc-1', ?, '山神庙', ?, ?, ?)",
    )
    .bind(&project)
    .bind(json!([1, 2]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入地点失败");

    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c1}"),
        Some(&project),
        json!({ "content": "", "wordCount": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "清空正文失败: {body}");
    let impact = body["impact"].clone();
    assert_eq!(impact["summary"]["creditsDeleted"], 0, "impact={impact}");
    assert!(section(&impact, "credits").is_none(), "impact={impact}");
    let notes = impact["notes"].as_array().expect("notes 缺失");
    assert_eq!(notes.len(), 3);
    assert!(notes[0].as_str().unwrap().contains("不删除积分流水"));

    let credit_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM credit_transactions WHERE project_id = ?")
            .bind(&project)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(credit_count, 3, "清空正文不得删除积分流水");

    let (character_chapters, states, relations): (String, String, String) =
        sqlx::query_as("SELECT chapters, states, relations FROM characters WHERE id = 'ch-a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&character_chapters).unwrap(),
        json!([])
    );
    let states = serde_json::from_str::<Value>(&states).unwrap();
    assert_eq!(states.as_array().unwrap().len(), 1, "states={states}");
    let relations = serde_json::from_str::<Value>(&relations).unwrap();
    assert_eq!(
        relations[0]["chapterId"], c1,
        "关系锚点不得被清空: {relations}"
    );

    let (item_chapters, holders, current, item_states): (String, String, String, String) =
        sqlx::query_as(
            "SELECT chapters, holders, current_holders, states FROM items WHERE id = 'item-a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&item_chapters).unwrap(), json!([]));
    assert_eq!(serde_json::from_str::<Value>(&holders).unwrap(), json!([]));
    assert_eq!(serde_json::from_str::<Value>(&current).unwrap(), json!([]));
    assert_eq!(
        serde_json::from_str::<Value>(&item_states)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1,
        "物品状态不得被清空"
    );

    let timeline: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM timeline_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    let story: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM story_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((timeline, story), (0, 0));
    let foreshadows: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT id, payoff_chapter FROM foreshadows ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        foreshadows,
        vec![("fs-payoff".to_string(), None)],
        "seed 命中删除、payoff 命中置空"
    );
    let location_chapters: String =
        sqlx::query_scalar("SELECT chapters FROM locations WHERE id = 'loc-1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&location_chapters).unwrap(),
        json!([2])
    );

    let (deleted_at, word_count): (Option<i64>, i64) =
        sqlx::query_as("SELECT deleted_at, word_count FROM chapters WHERE id = ?")
            .bind(&c1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(deleted_at.is_none(), "清空正文不得软删章节");
    assert_eq!(word_count, 0);

    let (status, log) = get(
        &app,
        &format!("/api/chapters/{c1}/delete-log"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "log={log}");
    assert_eq!(log["data"]["reason"], "content_cleared");
    assert_eq!(log["data"]["impact"], impact);
}

#[tokio::test]
async fn legacy_trashed_chapter_without_log_reports_computed() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter = create_chapter_with_words(&app, "旧回收站", 50).await;
    let pool = app.db.project_pool(&project).await.expect("项目库");
    sqlx::query("UPDATE chapters SET deleted_at = 1234, updated_at = 1234 WHERE id = ?")
        .bind(&chapter)
        .execute(&pool)
        .await
        .unwrap();

    let (status, preview) = get(
        &app,
        &format!("/api/chapters/{chapter}/delete-impact"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview={preview}");
    assert_eq!(preview["data"]["alreadyDeleted"], json!(true));
    assert!(preview["data"]["logId"].is_null());
    assert_eq!(preview["data"]["reportSource"], "computed");

    let (status, soft) = delete(&app, &format!("/api/chapters/{chapter}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "soft={soft}");
    assert_eq!(soft["data"]["alreadyDeleted"], json!(true));
    assert!(soft["data"]["logId"].is_null());
    assert_eq!(soft["data"]["reportSource"], "computed");
    assert_eq!(soft["data"]["impact"], preview["data"]["impact"]);

    let (status, log) = get(
        &app,
        &format!("/api/chapters/{chapter}/delete-log"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "log={log}");

    let (status, hard) = delete(
        &app,
        &format!("/api/chapters/{chapter}?hard=true"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "hard={hard}");
    assert_eq!(hard["data"]["hard"], json!(true));
    assert!(hard["data"]["logId"].is_null());
    assert_eq!(hard["data"]["reportSource"], "computed");
    assert_eq!(hard["data"]["impact"], preview["data"]["impact"]);

    let (status, _) = get(
        &app,
        &format!("/api/chapters/{chapter}/delete-impact"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get(
        &app,
        &format!("/api/chapters/{chapter}/delete-log"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn credits_and_items_store_chapter_ids_and_project_active_orders() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter_with_words(&app, "第一章", 100).await;
    let c2 = create_chapter_with_words(&app, "第二章", 100).await;
    let c3 = create_chapter_with_words(&app, "第三章", 100).await;

    let (status, item) = post(
        &app,
        "/api/items",
        Some(&project),
        json!({
            "projectId": project,
            "name": "玉佩",
            "chapters": [2],
            "holders": [{ "characterId": "c1", "chapter": 2, "action": "gained" }],
            "states": [{ "chapter": 2, "field": "状态", "oldValue": "完好", "newValue": "裂纹" }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "item={item}");
    let item_id = item["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(item["data"]["chapters"], json!([c2]));
    assert_eq!(item["data"]["holders"][0]["chapterId"], c2);
    assert_eq!(item["data"]["holders"][0]["chapter"], 2);
    assert_eq!(item["data"]["states"][0]["chapterId"], c2);
    assert_eq!(item["data"]["currentHolders"], json!(["c1"]));

    let (status, invalid_item) = post(
        &app,
        "/api/items",
        Some(&project),
        json!({
            "projectId": project,
            "name": "残次品",
            "chapters": ["missing", c2, 2, 99],
            "holders": [
                { "characterId": "c1", "chapterId": "missing", "action": "gained" },
                { "characterId": "c3", "chapterId": "missing", "chapter": 2, "action": "gained" },
                { "characterId": "c2", "chapterId": c3, "action": "gained" }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "invalid_item={invalid_item}");
    assert_eq!(invalid_item["data"]["chapters"], json!([c2]));
    assert_eq!(
        invalid_item["data"]["holders"].as_array().unwrap().len(),
        1,
        "{invalid_item}"
    );
    assert_eq!(invalid_item["data"]["holders"][0]["chapterId"], c3);
    assert_eq!(invalid_item["data"]["currentHolders"], json!(["c2"]));

    let (status, credit) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapterId": c2,
            "type": "gain",
            "amount": 10
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "credit={credit}");
    let credit_id = credit["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(credit["data"]["chapterId"], c2);
    assert_eq!(credit["data"]["chapter"], 2);

    let (status, numeric) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 3,
            "type": "spend",
            "amount": 5
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "numeric={numeric}");
    assert_eq!(numeric["data"]["chapterId"], c3);
    assert_eq!(numeric["data"]["chapter"], 3);

    let (status, unmapped) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapter": 99,
            "type": "gain",
            "amount": 1
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "unmapped={unmapped}");
    assert!(unmapped["data"]["chapterId"].is_null());
    assert_eq!(unmapped["data"]["chapter"], 99);

    let (status, missing) = post(
        &app,
        "/api/credits",
        Some(&project),
        json!({
            "projectId": project,
            "characterId": "c1",
            "chapterId": "missing",
            "chapter": 2,
            "type": "gain",
            "amount": 1
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing={missing}");
    assert_error_code(&missing, "BAD_REQUEST");

    // 模拟重排：id 不变，活跃 order 变化，响应必须投影新 order。
    let pool = app.db.project_pool(&project).await.expect("项目库");
    for (id, order) in [(&c1, 30_i64), (&c2, 10), (&c3, 20)] {
        sqlx::query("UPDATE chapters SET \"order\" = ? WHERE id = ?")
            .bind(order)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }

    let (status, item) = get(&app, &format!("/api/items/{item_id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "item={item}");
    assert_eq!(item["data"]["holders"][0]["chapter"], 10);
    assert_eq!(item["data"]["states"][0]["chapter"], 10);

    let (status, credit) = get(
        &app,
        &format!("/api/credits/{credit_id}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "credit={credit}");
    assert_eq!(credit["data"]["chapterId"], c2);
    assert_eq!(credit["data"]["chapter"], 10);

    let (status, updated_item) = put(
        &app,
        &format!("/api/items/{item_id}"),
        Some(&project),
        json!({
            "holders": [{ "characterId": "c2", "chapterId": c3, "action": "gained" }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "updated_item={updated_item}");
    assert_eq!(updated_item["data"]["holders"][0]["chapter"], 20);
    assert_eq!(updated_item["data"]["currentHolders"], json!(["c2"]));

    let (status, updated_credit) = put(
        &app,
        &format!("/api/credits/{credit_id}"),
        Some(&project),
        json!({ "chapterId": c1 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "updated_credit={updated_credit}");
    assert_eq!(updated_credit["data"]["chapterId"], c1);
    assert_eq!(updated_credit["data"]["chapter"], 30);

    let (status, numeric_update) = put(
        &app,
        &format!("/api/credits/{credit_id}"),
        Some(&project),
        json!({ "chapter": 10 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "numeric_update={numeric_update}");
    assert_eq!(numeric_update["data"]["chapterId"], c2);
    assert_eq!(numeric_update["data"]["chapter"], 10);

    let (status, bad_update) = put(
        &app,
        &format!("/api/credits/{credit_id}"),
        Some(&project),
        json!({ "chapterId": "missing" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad_update={bad_update}");
    assert_error_code(&bad_update, "BAD_REQUEST");
}

#[tokio::test]
async fn impact_entries_are_truncated_but_summary_uses_full_data() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter = create_chapter_with_words(&app, "事件很多", 100).await;
    let pool = app.db.project_pool(&project).await.expect("项目库");
    for index in 0..105 {
        sqlx::query(
            "INSERT INTO timeline_events \
             (id, project_id, title, chapter, \"order\", type, created_at, updated_at) \
             VALUES (?, ?, ?, 1, 1, 'event', 1, 1)",
        )
        .bind(format!("tl-{index:03}"))
        .bind(&project)
        .bind(format!("事件 {index}"))
        .execute(&pool)
        .await
        .unwrap();
    }

    let (status, preview) = get(
        &app,
        &format!("/api/chapters/{chapter}/delete-impact"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview={preview}");
    let impact = preview["data"]["impact"].clone();
    let events = section(&impact, "events").expect("events section");
    assert_eq!(events["count"], 105);
    assert_eq!(events["entries"].as_array().unwrap().len(), 100);
    assert_eq!(events["truncated"], json!(true));
    assert_eq!(impact["summary"]["records"], 105);
    assert_eq!(impact["summary"]["entitiesAffected"], 105);

    let (status, deleted) = delete(&app, &format!("/api/chapters/{chapter}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "deleted={deleted}");
    assert_eq!(deleted["data"]["impact"], impact);
}

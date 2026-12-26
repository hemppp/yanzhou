//! QA 章节删除验收：预览=实际、积分余额、物品保留、还原/硬删生命周期。
//!
//! 本文件由 QA 维护；夹具与期望见 `docs/design/chapter-deletion-acceptance.md`。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

async fn create_chapter(app: &TestApp, title: &str, word_count: i64) -> String {
    let (status, body) = post(
        app,
        "/api/chapters",
        Some(&app.project_id),
        json!({
            "projectId": app.project_id,
            "title": title,
            "content": "正文",
            "wordCount": word_count,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建章节失败: {body}");
    body["data"]["id"].as_str().expect("章节 id 缺失").to_string()
}

async fn seed_fixture(
    app: &TestApp,
    c1: &str,
    c2: &str,
    c3: &str,
    c4: &str,
) {
    let project = app.project_id.as_str();
    let pool = app.db.project_pool(project).await.expect("项目库");
    let t = 1_000_i64;

    for (id, name, chapters, states, relations) in [
        (
            "ch-a",
            "沈砚",
            json!([c1, c3]),
            json!([
                { "chapterId": c3, "field": "境界", "oldValue": "炼气三层", "newValue": "筑基初期" },
                { "chapterId": c1, "field": "所在地", "oldValue": "青石镇", "newValue": "山神庙" }
            ]),
            json!([
                { "targetId": "ch-b", "type": "师徒", "direction": "from", "chapterId": c3, "description": "雨夜收徒" },
                { "targetId": "ch-b", "type": "宿敌", "direction": "mutual", "chapterId": c2 }
            ]),
        ),
        (
            "ch-b",
            "林疏",
            json!([c2, c3]),
            json!([
                { "chapterId": c3, "field": "伤势", "oldValue": "无", "newValue": "重伤" },
                { "chapterId": c2, "field": "所在地", "oldValue": "渡口", "newValue": "山神庙" }
            ]),
            json!([
                { "targetId": "ch-a", "type": "师徒", "direction": "to", "chapterId": c3 },
                { "targetId": "ch-c", "type": "同门", "direction": "mutual", "chapterId": c1 }
            ]),
        ),
        (
            "ch-c",
            "顾青",
            json!([c2]),
            json!([]),
            json!([]),
        ),
    ] {
        sqlx::query(
            "INSERT INTO characters (id, project_id, name, chapters, states, relations, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(project)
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
        "INSERT INTO items (id, project_id, name, chapters, holders, current_holders, states, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind("item-a")
    .bind(project)
    .bind("玉佩")
    .bind(json!([c3]).to_string())
    .bind(json!([{ "characterId": "ch-a", "chapterId": c3, "action": "gained" }]).to_string())
    .bind(json!(["ch-a"]).to_string())
    .bind(json!([{ "chapterId": c3, "field": "状态", "oldValue": "完好", "newValue": "裂纹" }]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入玉佩失败");

    sqlx::query(
        "INSERT INTO items (id, project_id, name, chapters, holders, current_holders, states, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind("item-b")
    .bind(project)
    .bind("青锋剑")
    .bind(json!([c2, c3]).to_string())
    .bind(json!([
        { "characterId": "ch-b", "chapterId": c2, "action": "gained" },
        { "characterId": "ch-b", "chapterId": c3, "action": "lost" }
    ]).to_string())
    .bind(json!([]).to_string())
    .bind(json!([
        { "chapterId": c2, "field": "状态", "oldValue": "完好", "newValue": "完好" },
        { "chapterId": c3, "field": "状态", "oldValue": "完好", "newValue": "缺口" }
    ]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入青锋剑失败");

    sqlx::query(
        "INSERT INTO items (id, project_id, name, chapters, holders, current_holders, states, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind("item-c")
    .bind(project)
    .bind("铜镜")
    .bind(json!([c4]).to_string())
    .bind(json!([]).to_string())
    .bind(json!([]).to_string())
    .bind(json!([]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入铜镜失败");

    for (id, character_id, chapter, chapter_id, type_, amount) in [
        ("cr-a1", Some("ch-a"), 3_i64, Some(c3), "gain", 50.0),
        ("cr-a2", Some("ch-a"), 3_i64, Some(c3), "spend", 20.0),
        ("cr-a3", Some("ch-a"), 3_i64, Some(c3), "gift", 5.0),
        ("cr-a4", Some("ch-a"), 1_i64, Some(c1), "gain", 30.0),
        ("cr-b1", Some("ch-b"), 3_i64, Some(c3), "spend", 10.0),
        ("cr-b2", Some("ch-b"), 2_i64, Some(c2), "gain", 100.0),
        ("cr-u1", None, 3_i64, Some(c3), "gain", 7.0),
        ("cr-l1", Some("ch-a"), 3_i64, None, "gain", 11.0),
    ] {
        sqlx::query(
            "INSERT INTO credit_transactions \
             (id, project_id, character_id, chapter, chapter_id, type, amount, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(project)
        .bind(character_id)
        .bind(chapter)
        .bind(chapter_id)
        .bind(type_)
        .bind(amount)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入积分失败");
    }

    for (id, title, chapter) in [
        ("tl-1", "雨夜突围", 3_i64),
        ("tl-2", "山神庙对峙", 3_i64),
        ("tl-3", "渡口离别", 4_i64),
    ] {
        sqlx::query(
            "INSERT INTO timeline_events \
             (id, project_id, title, chapter, \"order\", type, created_at, updated_at) \
             VALUES (?, ?, ?, ?, 1, 'event', ?, ?)",
        )
        .bind(id)
        .bind(project)
        .bind(title)
        .bind(chapter)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入时间线失败");
    }
    for (id, title, chapter) in [
        ("se-1", "沈砚拜师", 3_i64),
        ("se-2", "青锋剑易主", 4_i64),
    ] {
        sqlx::query(
            "INSERT INTO story_events (id, project_id, title, chapter, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(project)
        .bind(title)
        .bind(chapter)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入故事事件失败");
    }

    for (id, description, seed, payoff) in [
        ("fs-1", "玉佩上的裂纹", 3_i64, Some(5_i64)),
        ("fs-2", "旧信的去向", 1, Some(3)),
        ("fs-3", "青锋剑的来历", 2, Some(4)),
    ] {
        sqlx::query(
            "INSERT INTO foreshadows \
             (id, project_id, description, type, seed_chapter, payoff_chapter, created_at, updated_at) \
             VALUES (?, ?, ?, 'plot', ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(project)
        .bind(description)
        .bind(seed)
        .bind(payoff)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入伏笔失败");
    }

    for (id, name, chapters) in [
        ("loc-1", "山神庙", json!([3, 4])),
        ("loc-2", "渡口", json!([3])),
        ("loc-3", "青石镇", json!([1, 2])),
    ] {
        sqlx::query(
            "INSERT INTO locations (id, project_id, name, chapters, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(project)
        .bind(name)
        .bind(chapters.to_string())
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入地点失败");
    }
}

fn section<'a>(impact: &'a Value, key: &str) -> &'a Value {
    impact["sections"]
        .as_array()
        .expect("sections 不是数组")
        .iter()
        .find(|section| section["key"] == key)
        .unwrap_or_else(|| panic!("缺少 section={key}: {impact}"))
}

fn entry<'a>(impact: &'a Value, section_key: &str, name: &str) -> &'a Value {
    section(impact, section_key)["entries"]
        .as_array()
        .expect("entries 不是数组")
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("缺少 {section_key} entry={name}: {impact}"))
}

async fn scalar_i64(app: &TestApp, sql: &str, id: &str) -> i64 {
    let pool = app.db.project_pool(&app.project_id).await.expect("项目库");
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("查询失败")
}

#[tokio::test]
async fn preview_equals_delete_and_fixture_is_cleaned() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter(&app, "第一章", 1000).await;
    let c2 = create_chapter(&app, "第二章", 1100).await;
    let c3 = create_chapter(&app, "第三章 雨夜", 1200).await;
    let c4 = create_chapter(&app, "第四章", 1300).await;
    let _c5 = create_chapter(&app, "第五章", 1400).await;
    seed_fixture(&app, &c1, &c2, &c3, &c4).await;

    let (status, preview_body) = get(
        &app,
        &format!("/api/chapters/{c3}/delete-impact"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview={preview_body}");
    assert_eq!(preview_body["data"]["alreadyDeleted"], json!(false));
    assert!(preview_body["data"]["logId"].is_null());
    assert_eq!(preview_body["data"]["reportSource"], "computed");
    let preview = preview_body["data"]["impact"].clone();

    assert_eq!(preview["chapter"]["id"], c3);
    assert_eq!(preview["chapter"]["wordCount"], 1200);
    assert_eq!(preview["wordCountDelta"], -1200);
    assert_eq!(preview["notes"].as_array().map(Vec::len), Some(4));

    let keys: Vec<&str> = preview["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        vec!["credits", "events", "foreshadows", "characters", "items", "locations"]
    );
    assert_eq!(preview["summary"]["sections"], 6);
    assert_eq!(preview["summary"]["records"], 17);
    assert_eq!(preview["summary"]["creditsDeleted"], 6);
    assert_eq!(preview["summary"]["itemsKept"], 2);
    // 空 id 的「未指定角色」不算实体；若契约裁定计入则改为 12。
    assert_eq!(preview["summary"]["entitiesAffected"], 11);

    let shen = entry(&preview, "credits", "沈砚");
    assert_eq!(shen["deletedCount"], 4);
    assert_eq!(shen["gainAmount"], 61);
    assert_eq!(shen["spendAmount"], 20);
    assert_eq!(shen["giftCount"], 1);
    assert_eq!(shen["balanceBefore"], 71);
    assert_eq!(shen["balanceAfter"], 30);
    assert_eq!(shen["delta"], -41);
    let lin = entry(&preview, "credits", "林疏");
    assert_eq!(lin["balanceBefore"], 90);
    assert_eq!(lin["balanceAfter"], 100);
    assert_eq!(lin["delta"], 10);
    let unnamed = entry(&preview, "credits", "未指定角色");
    assert_eq!(unnamed["balanceBefore"], 7);
    assert_eq!(unnamed["balanceAfter"], 0);
    assert_eq!(unnamed["delta"], -7);

    assert!(entry(&preview, "characters", "沈砚")["detail"]
        .as_str()
        .unwrap()
        .contains("关系锚点 -1"));
    assert!(entry(&preview, "items", "玉佩")["detail"]
        .as_str()
        .unwrap()
        .contains("保留物品"));
    assert_eq!(section(&preview, "events")["count"], 3);
    assert_eq!(section(&preview, "foreshadows")["count"], 2);
    assert_eq!(section(&preview, "locations")["count"], 2);

    let (status, delete_body) = delete(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete={delete_body}");
    assert_eq!(delete_body["data"]["alreadyDeleted"], json!(false));
    assert_eq!(delete_body["data"]["hard"], json!(false));
    assert_eq!(delete_body["data"]["reportSource"], "computed");
    assert_eq!(delete_body["data"]["impact"], preview, "预览与实际必须一致");
    let log_id = delete_body["data"]["logId"].as_str().unwrap().to_string();

    let pool = app.db.project_pool(&project).await.expect("项目库");
    let item_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM items ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(
        item_ids,
        vec!["item-a".to_string(), "item-b".to_string(), "item-c".to_string()],
        "物品必须保留"
    );
    let (item_a_chapters, item_a_holders, item_a_states, item_a_current): (
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT chapters, holders, states, current_holders FROM items WHERE id = 'item-a'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&item_a_chapters).unwrap(), json!([]));
    assert_eq!(serde_json::from_str::<Value>(&item_a_holders).unwrap(), json!([]));
    assert_eq!(serde_json::from_str::<Value>(&item_a_states).unwrap(), json!([]));
    assert_eq!(serde_json::from_str::<Value>(&item_a_current).unwrap(), json!([]));
    let (item_b_chapters, item_b_holders, item_b_current): (String, String, String) =
        sqlx::query_as("SELECT chapters, holders, current_holders FROM items WHERE id = 'item-b'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&item_b_chapters).unwrap(), json!([c2]));
    assert_eq!(
        serde_json::from_str::<Value>(&item_b_holders)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        serde_json::from_str::<Value>(&item_b_current).unwrap(),
        json!(["ch-b"])
    );

    let credit_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM credit_transactions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        credit_ids,
        vec!["cr-a4".to_string(), "cr-b2".to_string()],
        "本章积分流水应全部删除"
    );

    let character_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM characters ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(character_ids.len(), 3, "角色实体必须保留");
    let (chapters, states, relations): (String, String, String) =
        sqlx::query_as("SELECT chapters, states, relations FROM characters WHERE id = 'ch-a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&chapters).unwrap(), json!([c1]));
    assert_eq!(
        serde_json::from_str::<Value>(&states).unwrap().as_array().unwrap().len(),
        1
    );
    let relations_value = serde_json::from_str::<Value>(&relations).unwrap();
    assert_eq!(relations_value.as_array().unwrap().len(), 2, "关系必须保留");
    let shitu = relations_value
        .as_array()
        .unwrap()
        .iter()
        .find(|relation| relation["type"] == "师徒")
        .unwrap();
    assert!(shitu.get("chapterId").is_none(), "关系锚点必须清空: {shitu}");

    let timeline: Vec<String> =
        sqlx::query_scalar("SELECT id FROM timeline_events ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(timeline, vec!["tl-3".to_string()]);
    let story: Vec<String> = sqlx::query_scalar("SELECT id FROM story_events ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(story, vec!["se-2".to_string()]);
    let foreshadows: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT id, payoff_chapter FROM foreshadows ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        foreshadows,
        vec![
            ("fs-2".to_string(), None),
            ("fs-3".to_string(), Some(4))
        ]
    );

    let log_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapter_delete_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(log_count, 1);
    let (status, log_body) = get(
        &app,
        &format!("/api/chapters/{c3}/delete-log"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "log={log_body}");
    assert_eq!(log_body["data"]["logId"], log_id);
    assert_eq!(log_body["data"]["impact"], preview);
    assert_eq!(log_body["data"]["reportSource"], "saved");
    assert_eq!(log_body["data"]["alreadyDeleted"], json!(true));

    // 重复软删幂等：同一日志、同一 impact，不重复清理。
    let (status, again) = delete(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "again={again}");
    assert_eq!(again["data"]["alreadyDeleted"], json!(true));
    assert_eq!(again["data"]["reportSource"], "saved");
    assert_eq!(again["data"]["logId"], log_id.as_str());
    assert_eq!(again["data"]["impact"], preview);
    assert_eq!(log_count, 1);

    // 还原：只恢复章节，不恢复关联；再次删除生成新日志。
    let (status, restore_body) = post(
        &app,
        &format!("/api/chapters/{c3}/restore"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "restore={restore_body}");
    assert_eq!(restore_body["data"]["cascadeRestored"], json!(false));
    assert_eq!(restore_body["data"]["deleteLogId"], log_id.as_str());
    let states_len: i64 = sqlx::query_scalar(
        "SELECT json_array_length(states) FROM characters WHERE id = 'ch-a'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(states_len, 1, "还原不应恢复本章状态");

    let (status, after_restore_preview) = get(
        &app,
        &format!("/api/chapters/{c3}/delete-impact"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview2={after_restore_preview}");
    assert_eq!(after_restore_preview["data"]["alreadyDeleted"], json!(false));
    assert_eq!(
        after_restore_preview["data"]["impact"]["sections"],
        json!([]),
        "还原后本章关联已清空，预览应为空"
    );

    let (status, second_delete) = delete(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "second={second_delete}");
    let second_log = second_delete["data"]["logId"].as_str().unwrap().to_string();
    assert_ne!(second_log, log_id, "再次删除应生成新日志");
    let log_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapter_delete_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(log_count, 2);

    // 硬删：不重复级联，返回最近报告；章节行消失，日志仍可读。
    let (status, hard) = delete(
        &app,
        &format!("/api/chapters/{c3}?hard=true"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "hard={hard}");
    assert_eq!(hard["data"]["hard"], json!(true));
    assert_eq!(hard["data"]["alreadyDeleted"], json!(true));
    assert_eq!(hard["data"]["logId"], second_log.as_str());
    let (status, missing) = get(
        &app,
        &format!("/api/chapters/{c3}/delete-impact"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "hard delete impact={missing}");
    let (status, log_after_hard) = get(
        &app,
        &format!("/api/chapters/{c3}/delete-log"),
        Some(&project),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "log_after_hard={log_after_hard}");
    assert_eq!(log_after_hard["data"]["alreadyDeleted"], json!(true));

    // 防止未使用变量：用一次查询确认 c1 仍存在。
    assert_eq!(scalar_i64(&app, "SELECT COUNT(*) FROM chapters WHERE id = ?", &c1).await, 1);
}

#[tokio::test]
async fn clearing_content_keeps_credits_states_and_relations() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter(&app, "第一章", 1000).await;
    let c2 = create_chapter(&app, "第二章", 1100).await;
    let c3 = create_chapter(&app, "第三章 雨夜", 1200).await;
    let c4 = create_chapter(&app, "第四章", 1300).await;
    seed_fixture(&app, &c1, &c2, &c3, &c4).await;

    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
        json!({ "content": "", "wordCount": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "清空正文失败: {body}");

    let impact = &body["impact"];
    let keys: Vec<&str> = impact["sections"]
        .as_array()
        .expect("impact.sections 缺失")
        .iter()
        .map(|section| section["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        vec!["events", "foreshadows", "characters", "items", "locations"],
        "清空正文不得出现 credits section"
    );
    assert_eq!(impact["summary"]["creditsDeleted"], 0);

    let pool = app.db.project_pool(&project).await.expect("项目库");
    let credit_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM credit_transactions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(credit_count, 8, "清空正文不得删除积分流水");

    let (states, relations): (String, String) =
        sqlx::query_as("SELECT states, relations FROM characters WHERE id = 'ch-a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&states).unwrap().as_array().unwrap().len(),
        2,
        "清空正文不得删除角色状态"
    );
    let relations = serde_json::from_str::<Value>(&relations).unwrap();
    assert_eq!(relations.as_array().unwrap().len(), 2, "关系必须保留");
    assert!(
        relations
            .as_array()
            .unwrap()
            .iter()
            .any(|relation| relation["chapterId"] == c3),
        "清空正文不得清空关系锚点"
    );

    let item_states: String =
        sqlx::query_scalar("SELECT states FROM items WHERE id = 'item-a'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&item_states).unwrap().as_array().unwrap().len(),
        1,
        "清空正文不得删除物品状态"
    );

    let (deleted_at, content): (Option<i64>, String) =
        sqlx::query_as("SELECT deleted_at, content FROM chapters WHERE id = ?")
            .bind(&c3)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(deleted_at.is_none(), "清空正文不是删章");
    assert_eq!(content, "");

    let reasons: Vec<String> = sqlx::query_scalar("SELECT reason FROM chapter_delete_logs")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(reasons, vec!["content_cleared".to_string()]);
}

#[tokio::test]
async fn clearing_content_without_word_count_syncs_counts_and_logs_once() {
    let app = setup().await;
    let project = app.project_id.clone();
    let c1 = create_chapter(&app, "第一章", 1000).await;
    let c2 = create_chapter(&app, "第二章", 1100).await;
    let c3 = create_chapter(&app, "第三章 雨夜", 1200).await;
    let c4 = create_chapter(&app, "第四章", 1300).await;
    let _c5 = create_chapter(&app, "第五章", 1400).await;
    seed_fixture(&app, &c1, &c2, &c3, &c4).await;

    // 只传 content、不传 wordCount：必须按正文推导（"短" = 1 字），
    // 并同步章节字数与项目总字数。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
        json!({ "content": "短" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "清空正文失败: {body}");
    assert!(body.get("impact").is_some(), "触发清理时必须返回 impact");

    let pool = app.db.project_pool(&project).await.expect("项目库");
    let (word_count, content): (i64, String) =
        sqlx::query_as("SELECT word_count, content FROM chapters WHERE id = ?")
            .bind(&c3)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(content, "短");
    assert_eq!(word_count, 1, "章节字数必须按正文推导并落库");

    let project_words: i64 =
        sqlx::query_scalar("SELECT current_word_count FROM projects WHERE id = ?")
            .bind(&project)
            .fetch_one(app.db.main_pool())
            .await
            .unwrap();
    assert_eq!(
        project_words,
        1000 + 1100 + 1 + 1300 + 1400,
        "项目总字数必须同步正文推导值"
    );

    let log_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapter_delete_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(log_count, 1);

    // 同一请求再来一次：正文已为空，不应重复清理/写日志。
    let (status, again) = put(
        &app,
        &format!("/api/chapters/{c3}"),
        Some(&project),
        json!({ "content": "短" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "重复清空失败: {again}");
    assert!(again.get("impact").is_none(), "已是空正文不应再次清理");
    let log_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapter_delete_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(log_count, 1, "重复请求不得重复写清理日志");
    let project_words: i64 =
        sqlx::query_scalar("SELECT current_word_count FROM projects WHERE id = ?")
            .bind(&project)
            .fetch_one(app.db.main_pool())
            .await
            .unwrap();
    assert_eq!(project_words, 4801);
}

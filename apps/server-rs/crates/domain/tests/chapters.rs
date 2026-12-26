//! chapters 模块：创建、列表、详情、更新、软删除（回收站）与项目作用域。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

#[tokio::test]
async fn chapters_crud_trash_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    // 创建：201 + 默认字段。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project),
        json!({
            "projectId": project,
            "title": "Chapter One",
            "content": "intro",
            "summary": "s",
            "label": "main",
            // TS createChapterSchema 不含 storyTime（zod 剥离），Rust 必须忽略。
            "storyTime": "1999",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let chapter = body["data"].clone();
    let id = chapter["id"].as_str().expect("缺少 id").to_string();
    assert!(chapter.get("storyTime").is_none(), "storyTime 不应写入：{chapter}");
    assert_eq!(chapter["projectId"], project);
    assert_eq!(chapter["title"], "Chapter One");
    assert_eq!(chapter["content"], "intro");
    assert_eq!(chapter["status"], "draft");
    assert_eq!(chapter["wordCount"], 0);
    assert_eq!(chapter["order"], 1);

    // 第二个章节自动 order=2。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project),
        json!({ "projectId": project, "title": "Chapter Two" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["order"], 2);

    // 空标题 400（TS zod 为 min(1)：空串拒绝，纯空白接受）。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project),
        json!({ "projectId": project, "title": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 列表 / 计数。
    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let list = body["data"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}/count"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["count"], 2);

    // 详情需要 X-Project-Id。
    let (status, body) = get(&app, &format!("/api/chapters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["id"], id);
    assert!(body["data"]["storyTime"].is_null(), "storyTime 应保持 null：{body}");

    let (status, body) = get(&app, &format!("/api/chapters/{id}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_error_code(&body, "BAD_REQUEST");

    // 更新。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{id}"),
        Some(&project),
        json!({ "title": "Chapter One Revised", "content": "new intro" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["title"], "Chapter One Revised");
    assert_eq!(body["data"]["content"], "new intro");

    // 更新时缺少 projectId（header 与 body 都没有）→ 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{id}"),
        None,
        json!({ "content": "no scope" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 软删除：列表排除、回收站包含、计数减少。
    let (status, body) = delete(&app, &format!("/api/chapters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], json!(true));
    assert_eq!(body["data"]["hard"], json!(false));

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["id"] != id));

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}/trash"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == id));

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}/count"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["count"], 1);

    // 项目作用域：缺 projectId → 400；未知项目 → 404。
    let (status, body) = post(
        &app,
        "/api/chapters",
        None,
        json!({ "projectId": "", "title": "No Scope" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    let missing = app.missing_project_id();
    let (status, body) = get(&app, &format!("/api/chapters/projects/{missing}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_error_code(&body, "NOT_FOUND");
}

#[tokio::test]
async fn chapter_order_is_server_computed_and_default_title_regenerated() {
    let app = setup().await;
    let project = app.project_id.clone();

    // 客户端传 order 会被忽略；默认「第X章」标题按实际 order 重新生成。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project),
        json!({ "projectId": project, "title": "第一章", "order": 99 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["order"], 1);
    assert_eq!(body["data"]["title"], "第一章");

    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project),
        json!({ "projectId": project, "title": "第 42 章" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["order"], 2);
    assert_eq!(body["data"]["title"], "第二章");

    // 纯空白标题 TS 接受（zod min(1)），这里同样允许。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project),
        json!({ "projectId": project, "title": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["title"], "   ");
}

#[tokio::test]
async fn chapter_restore_and_empty_trash() {
    let app = setup().await;
    let project = app.project_id.clone();

    let first = create_chapter_fixture(&app).await;
    let second = create_chapter_fixture(&app).await;

    // 未在回收站中还原 → 400（TS restoreChapter 返回 null）。
    let (status, body) = post(
        &app,
        &format!("/api/chapters/{first}/restore"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_error_code(&body, "BAD_REQUEST");
    assert_eq!(body["error"]["message"], "章节不在回收站中");

    // 不存在的章节还原 → 同样 400。
    let (status, body) = post(
        &app,
        "/api/chapters/missing/restore",
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 软删除后还原成功：deletedAt 清空、列表重新可见。
    let (status, body) = delete(&app, &format!("/api/chapters/{first}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["hard"], json!(false));

    let (status, body) = post(
        &app,
        &format!("/api/chapters/{first}/restore"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["id"], first);
    assert!(body["data"]["deletedAt"].is_null(), "body={body}");

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|chapter| chapter["id"] == first));

    // 清空回收站：两章都软删后一次硬删。
    let (status, _) = delete(&app, &format!("/api/chapters/{first}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = delete(&app, &format!("/api/chapters/{second}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = delete(
        &app,
        &format!("/api/chapters/projects/{project}/trash"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], json!(true));
    assert_eq!(body["data"]["removed"], json!(2));

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}/trash"), None).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn chapter_reorder_validates_and_persists() {
    let app = setup().await;
    let project = app.project_id.clone();

    let a = create_chapter_fixture(&app).await; // order 1
    let b = create_chapter_fixture(&app).await; // order 2
    let c = create_chapter_fixture(&app).await; // order 3

    // 缺少 orderedIds → 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 起始章节不存在 → 404。
    let (status, body) = put(
        &app,
        "/api/chapters/missing/reorder",
        Some(&project),
        json!({ "orderedIds": [a] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "章节不存在");

    // 越权 id：该章节存在于同一项目库文件，但 project_id 不属于当前项目。
    let pool = app.db.project_pool(&project).await.expect("项目库");
    sqlx::query(
        "INSERT INTO chapters (id, project_id, title, content, \"order\", word_count, status, \
         created_at, updated_at) VALUES (?, 'other-project', 'Foreign', '', 1, 0, 'draft', 1, 1)",
    )
    .bind("foreign-chapter")
    .execute(&pool)
    .await
    .expect("插入越权章节失败");

    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [c, "foreign-chapter", a] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "章节不存在");

    // 成功重排为 c, a, b。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [c, a, b] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], json!(true));

    // 顺序已按数组下标落库（i + 1）。
    let rows = sqlx::query_as::<_, (String, i64)>(
        "SELECT id, \"order\" FROM chapters WHERE project_id = ? ORDER BY \"order\"",
    )
    .bind(&project)
    .fetch_all(&pool)
    .await
    .expect("查询章节顺序失败");
    assert_eq!(rows, vec![(c, 1), (a, 2), (b, 3)]);
}

#[tokio::test]
async fn chapter_hard_delete_requires_soft_delete() {
    let app = setup().await;
    let project = app.project_id.clone();
    let id = create_chapter_fixture(&app).await;

    // 不存在的章节 → 404（软删与硬删都一样）。
    let (status, body) = delete(&app, "/api/chapters/missing", Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    let (status, body) = delete(&app, "/api/chapters/missing?hard=true", Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");

    // 未软删直接硬删 → 400「请先移入回收站」。
    let (status, body) = delete(&app, &format!("/api/chapters/{id}?hard=true"), Some(&project)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_error_code(&body, "BAD_REQUEST");
    assert_eq!(body["error"]["message"], "请先移入回收站");

    // 软删 → hard=false。
    let (status, body) = delete(&app, &format!("/api/chapters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], json!(true));
    assert_eq!(body["data"]["hard"], json!(false));

    // 回收站中的章节硬删 → hard=true，记录物理消失。
    let (status, body) = delete(&app, &format!("/api/chapters/{id}?hard=true"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["success"], json!(true));
    assert_eq!(body["data"]["hard"], json!(true));

    let (status, body) = get(&app, &format!("/api/chapters/{id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn chapter_soft_delete_cascades_relations() {
    let app = setup().await;
    let project = app.project_id.clone();
    let chapter = create_chapter_fixture(&app).await; // order = 1
    let chapter2 = create_chapter_fixture(&app).await; // order = 2
    let pool = app.db.project_pool(&project).await.expect("项目库");
    let t = 1_000_i64;

    // 角色按章节 id 引用：keep 引用 [chapter, chapter2] → [chapter2]；
    // orphan 仅引用 chapter → 空数组，但角色本身保留。
    sqlx::query(
        "INSERT INTO characters (id, project_id, name, chapters, created_at, updated_at) \
         VALUES (?, ?, 'keep', ?, ?, ?)",
    )
    .bind("char-keep")
    .bind(&project)
    .bind(json!([chapter, chapter2]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入角色 keep 失败");
    sqlx::query(
        "INSERT INTO characters (id, project_id, name, chapters, created_at, updated_at) \
         VALUES (?, ?, 'orphan', ?, ?, ?)",
    )
    .bind("char-orphan")
    .bind(&project)
    .bind(json!([chapter]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入角色 orphan 失败");

    // 地点：仅引用 [1] → 移除引用后保留。
    sqlx::query(
        "INSERT INTO locations (id, project_id, name, chapters, created_at, updated_at) \
         VALUES (?, ?, 'orphan-loc', ?, ?, ?)",
    )
    .bind("loc-orphan")
    .bind(&project)
    .bind(json!([1]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入地点失败");

    // 物品 1：chapters [1]、holders 命中 chapter 1 → 清理后两数组为空 → 删除。
    sqlx::query(
        "INSERT INTO items (id, project_id, name, chapters, holders, current_holders, \
         created_at, updated_at) VALUES (?, ?, 'orphan-item', ?, ?, '[]', ?, ?)",
    )
    .bind("item-orphan")
    .bind(&project)
    .bind(json!([1]).to_string())
    .bind(json!([{ "characterId": "c1", "chapter": 1, "action": "gained" }]).to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入孤儿物品失败");

    // 物品 2：保留 chapters [2,3]，holders 移除 chapter 1 并重算 current_holders。
    sqlx::query(
        "INSERT INTO items (id, project_id, name, chapters, holders, current_holders, \
         created_at, updated_at) VALUES (?, ?, 'keep-item', ?, ?, '[]', ?, ?)",
    )
    .bind("item-keep")
    .bind(&project)
    .bind(json!([1, 2, 3]).to_string())
    .bind(
        json!([
            { "characterId": "c1", "chapter": 1, "action": "gained" },
            { "characterId": "c2", "chapter": 2, "action": "gained" },
            { "characterId": "c1", "chapter": 3, "action": "lost" }
        ])
        .to_string(),
    )
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入保留物品失败");

    // 事件：chapter 1 删除，chapter 2 保留。
    for (id, chapter_no) in [("tl-1", 1_i64), ("tl-2", 2_i64)] {
        sqlx::query(
            "INSERT INTO timeline_events (id, project_id, title, chapter, \"order\", type, \
             created_at, updated_at) VALUES (?, ?, ?, ?, 1, 'event', ?, ?)",
        )
        .bind(id)
        .bind(&project)
        .bind(id)
        .bind(chapter_no)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入时间线事件失败");
    }
    for (id, chapter_no) in [("se-1", 1_i64), ("se-2", 2_i64)] {
        sqlx::query(
            "INSERT INTO story_events (id, project_id, title, chapter, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&project)
        .bind(id)
        .bind(chapter_no)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .expect("插入故事事件失败");
    }

    // 伏笔：seed=1 删除；seed=2/payoff=1 置空 payoff；seed=2/payoff=3 保留。
    for (id, seed, payoff) in [
        ("fs-seed", 1_i64, None::<i64>),
        ("fs-payoff", 2, Some(1)),
        ("fs-other", 2, Some(3)),
    ] {
        sqlx::query(
            "INSERT INTO foreshadows (id, project_id, description, type, seed_chapter, \
             payoff_chapter, created_at, updated_at) VALUES (?, ?, ?, 'plot', ?, ?, ?, ?)",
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

    // 软删除触发级联清理。
    let (status, body) = delete(&app, &format!("/api/chapters/{chapter}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // characters：两个角色都保留；被删章节 id 从引用中移除。
    let character_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM characters ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("查询角色失败");
    assert_eq!(
        character_ids,
        vec!["char-keep".to_string(), "char-orphan".to_string()]
    );
    let kept_chapters: String =
        sqlx::query_scalar("SELECT chapters FROM characters WHERE id = 'char-keep'")
            .fetch_one(&pool)
            .await
            .expect("查询角色 chapters 失败");
    assert_eq!(
        serde_json::from_str::<Value>(&kept_chapters).unwrap(),
        json!([chapter2]),
        "角色 chapters 应只剩第二章节 id"
    );
    let orphan_chapters: String =
        sqlx::query_scalar("SELECT chapters FROM characters WHERE id = 'char-orphan'")
            .fetch_one(&pool)
            .await
            .expect("查询孤儿角色 chapters 失败");
    assert_eq!(
        serde_json::from_str::<Value>(&orphan_chapters).unwrap(),
        json!([]),
        "引用清空后角色不应被删除"
    );

    // locations：地点保留；被删章节引用移除后为空数组。
    let location_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM locations ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("查询地点失败");
    assert_eq!(location_ids, vec!["loc-orphan".to_string()]);
    let orphan_location_chapters: String =
        sqlx::query_scalar("SELECT chapters FROM locations WHERE id = 'loc-orphan'")
            .fetch_one(&pool)
            .await
            .expect("查询地点 chapters 失败");
    assert_eq!(
        serde_json::from_str::<Value>(&orphan_location_chapters).unwrap(),
        json!([]),
        "引用清空后地点不应被删除"
    );

    // items：孤儿物品保留（只清引用），保留物品 chapters/holders/current_holders 清理并重算。
    let item_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM items ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("查询物品失败");
    assert_eq!(
        item_ids,
        vec!["item-keep".to_string(), "item-orphan".to_string()]
    );

    let (orphan_item_chapters, orphan_holders, orphan_current): (String, String, String) =
        sqlx::query_as(
            "SELECT chapters, holders, current_holders FROM items WHERE id = 'item-orphan'",
        )
        .fetch_one(&pool)
        .await
        .expect("查询孤儿物品失败");
    assert_eq!(
        serde_json::from_str::<Value>(&orphan_item_chapters).unwrap(),
        json!([])
    );
    assert_eq!(
        serde_json::from_str::<Value>(&orphan_holders).unwrap(),
        json!([])
    );
    assert_eq!(
        serde_json::from_str::<Value>(&orphan_current).unwrap(),
        json!([])
    );

    let (kept_item_chapters, kept_holders, kept_current): (String, String, String) =
        sqlx::query_as("SELECT chapters, holders, current_holders FROM items WHERE id = 'item-keep'")
            .fetch_one(&pool)
            .await
            .expect("查询保留物品失败");
    assert_eq!(
        serde_json::from_str::<Value>(&kept_item_chapters).unwrap(),
        json!([2, 3])
    );
    assert_eq!(
        serde_json::from_str::<Value>(&kept_holders)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2,
        "holders 应移除 chapter 1 的记录"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&kept_current).unwrap(),
        json!(["c2"]),
        "current_holders 应按顺序重算"
    );

    // events：只删 chapter 1。
    let timeline_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM timeline_events ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("查询时间线失败");
    assert_eq!(timeline_ids, vec!["tl-2".to_string()]);
    let story_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM story_events ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("查询故事事件失败");
    assert_eq!(story_ids, vec!["se-2".to_string()]);

    // foreshadows：seed 命中删除，payoff 命中置空，其余保留。
    let foreshadow_rows: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT id, payoff_chapter FROM foreshadows ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("查询伏笔失败");
    assert_eq!(
        foreshadow_rows,
        vec![
            ("fs-other".to_string(), Some(3)),
            ("fs-payoff".to_string(), None),
        ]
    );
}

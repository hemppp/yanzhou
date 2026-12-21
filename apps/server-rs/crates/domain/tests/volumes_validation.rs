//! 分卷 / 章节更新接口的校验与隔离回归：
//! - `PUT /api/chapters/{id}` 忽略 `order`；
//! - 卷名 trim / 空名 / 控制字符 / 超长校验；
//! - reorder 完整排列校验失败时不改动任何顺序；
//! - 跨项目真实 id 隔离；
//! - 创建章节响应始终带 `volumeId`（未分卷时为 null）。

mod support;

use axum::http::StatusCode;
use novel_db::now_sec;
use serde_json::{json, Value};
use support::*;

async fn create_chapter(app: &TestApp, title: &str, volume_id: Option<&str>) -> Value {
    let mut body = json!({
        "projectId": app.project_id,
        "title": title,
    });
    if let Some(volume_id) = volume_id {
        body["volumeId"] = json!(volume_id);
    }
    let (status, response) = post(app, "/api/chapters", Some(&app.project_id), body).await;
    assert_eq!(status, StatusCode::CREATED, "创建章节失败: {response}");
    response["data"].clone()
}

async fn create_volume(app: &TestApp, title: &str) -> Value {
    let (status, body) = post(
        app,
        "/api/volumes",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "title": title }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建卷失败: {body}");
    body["data"].clone()
}

async fn list_chapters(app: &TestApp) -> Vec<Value> {
    let (status, body) = get(
        app,
        &format!("/api/chapters/projects/{}", app.project_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "章节列表失败: {body}");
    body["data"].as_array().cloned().unwrap_or_default()
}

async fn list_volumes(app: &TestApp) -> Vec<Value> {
    let (status, body) = get(
        app,
        &format!("/api/volumes/projects/{}", app.project_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "卷列表失败: {body}");
    body["data"].as_array().cloned().unwrap_or_default()
}

fn chapter_orders(list: &[Value]) -> Vec<i64> {
    list.iter()
        .map(|chapter| chapter["order"].as_i64().unwrap_or_default())
        .collect()
}

fn volume_orders(list: &[Value]) -> Vec<i64> {
    list.iter()
        .map(|volume| volume["order"].as_i64().unwrap_or_default())
        .collect()
}

/// 在主库里再插入一个项目，用于跨项目隔离回归。
async fn insert_project(app: &TestApp, project_id: &str) {
    let now = now_sec();
    sqlx::query(
        "INSERT INTO projects (id, user_id, name, description, current_word_count, created_at, \
         updated_at) VALUES (?, (SELECT id FROM users LIMIT 1), 'Other Project', '', 0, ?, ?)",
    )
    .bind(project_id)
    .bind(now)
    .bind(now)
    .execute(app.db.main_pool())
    .await
    .expect("插入第二个测试项目失败");
}

#[tokio::test]
async fn update_chapter_ignores_order_field() {
    let app = setup().await;
    let volume = create_volume(&app, "").await;
    let volume_id = volume["id"].as_str().unwrap().to_string();

    let first = create_chapter(&app, "第一章", Some(&volume_id)).await;
    let second = create_chapter(&app, "第二章", Some(&volume_id)).await;
    let _third = create_chapter(&app, "第三章", Some(&volume_id)).await;
    let second_id = second["id"].as_str().unwrap();
    assert_eq!(chapter_orders(&list_chapters(&app).await), vec![1, 2, 3]);

    // 正文/标题更新即使携带任意 order，也必须被忽略。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{second_id}"),
        Some(&app.project_id),
        json!({ "title": "第二章（改）", "order": 99 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "更新章节失败: {body}");
    assert_eq!(body["data"]["order"], json!(2), "order 不应被 PUT 改写: {body}");
    assert_eq!(body["data"]["title"], json!("第二章（改）"));

    let chapters = list_chapters(&app).await;
    assert_eq!(chapter_orders(&chapters), vec![1, 2, 3]);
    assert_eq!(chapters[0]["id"], first["id"]);
    assert_eq!(chapters[1]["id"], json!(second_id));
}

#[tokio::test]
async fn create_chapter_response_always_contains_volume_id() {
    let app = setup().await;
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "title": "未分卷章节" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建章节失败: {body}");
    let data = body["data"].as_object().expect("data 应为对象");
    assert!(
        data.contains_key("volumeId"),
        "创建响应应显式包含 volumeId（未分卷为 null）: {body}"
    );
    assert!(data["volumeId"].is_null(), "未分卷章节 volumeId 应为 null: {body}");

    // PUT upsert 路径同样返回 volumeId: null。
    let (status, body) = put(
        &app,
        "/api/chapters/upserted-chapter",
        Some(&app.project_id),
        json!({ "title": "upsert 章节" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "upsert 创建章节失败: {body}");
    let data = body["data"].as_object().expect("data 应为对象");
    assert!(data.contains_key("volumeId"), "upsert 响应应包含 volumeId: {body}");
    assert!(data["volumeId"].is_null(), "upsert 章节 volumeId 应为 null: {body}");
}

#[tokio::test]
async fn volume_title_is_trimmed_on_create_and_update() {
    let app = setup().await;
    let volume = create_volume(&app, "  山雨欲来  ").await;
    assert_eq!(volume["title"], json!("山雨欲来"), "创建卷名应 trim: {volume}");
    let id = volume["id"].as_str().unwrap();

    let (status, body) = put(
        &app,
        &format!("/api/volumes/{id}"),
        Some(&app.project_id),
        json!({ "title": "\t夜雨篇  " }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "重命名卷失败: {body}");
    assert_eq!(body["data"]["title"], json!("夜雨篇"), "更新卷名应 trim: {body}");
    assert_eq!(list_volumes(&app).await[0]["title"], json!("夜雨篇"));
}

#[tokio::test]
async fn volume_title_rejects_blank_control_and_overlong_inputs() {
    let app = setup().await;

    // 创建：纯空白 / 控制字符 / 超长 → 400，且不会落库。
    for bad_title in [
        "   ".to_string(),
        "第一\n卷".to_string(),
        "卷\u{0007}".to_string(),
        "卷".repeat(101),
    ] {
        let (status, body) = post(
            &app,
            "/api/volumes",
            Some(&app.project_id),
            json!({ "projectId": app.project_id, "title": bad_title }),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "非法卷名应拒绝: {bad_title:?} → {body}"
        );
        assert_error_code(&body, "BAD_REQUEST");
    }
    assert!(list_volumes(&app).await.is_empty(), "非法卷名不应创建卷");

    // 边界：100 个字符恰好允许。
    let max_title = "卷".repeat(100);
    let volume = create_volume(&app, &max_title).await;
    assert_eq!(volume["title"], json!(max_title));
    let id = volume["id"].as_str().unwrap();

    // 更新：空串 / 纯空白 / 控制字符 / 超长 → 400，原名保持不变。
    for bad_title in [
        String::new(),
        "   ".to_string(),
        "新\u{0000}名".to_string(),
        "卷".repeat(101),
    ] {
        let (status, body) = put(
            &app,
            &format!("/api/volumes/{id}"),
            Some(&app.project_id),
            json!({ "title": bad_title }),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "非法卷名更新应拒绝: {bad_title:?} → {body}"
        );
    }
    assert_eq!(list_volumes(&app).await[0]["title"], json!(max_title));

    // 空串更新沿用「卷名不能为空」文案。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{id}"),
        Some(&app.project_id),
        json!({ "title": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("卷名不能为空")),
        "空卷名错误文案不符合预期: {body}"
    );
}

#[tokio::test]
async fn invalid_volume_reorder_leaves_orders_untouched() {
    let app = setup().await;
    let vol1 = create_volume(&app, "").await;
    let _a = create_chapter(&app, "甲", Some(vol1["id"].as_str().unwrap())).await;
    let vol2 = create_volume(&app, "").await;
    let _b = create_chapter(&app, "乙", Some(vol2["id"].as_str().unwrap())).await;
    let vol3 = create_volume(&app, "").await;
    let _c = create_chapter(&app, "丙", Some(vol3["id"].as_str().unwrap())).await;

    let id1 = vol1["id"].as_str().unwrap();
    let id2 = vol2["id"].as_str().unwrap();
    let chapters_before = list_chapters(&app).await;

    // 缺项 → 400。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{id1}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [id2, id1] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "缺项应 400: {body}");

    // 重复 → 400。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{id1}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [id1, id2, id2] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "重复应 400: {body}");

    // 不存在的卷 → 404。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{id1}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [id1, id2, "missing-volume"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "未知卷应 404: {body}");

    assert_eq!(volume_orders(&list_volumes(&app).await), vec![1, 2, 3]);
    assert_eq!(chapter_orders(&list_chapters(&app).await), vec![1, 2, 3]);
    assert_eq!(
        list_chapters(&app).await[0]["id"],
        chapters_before[0]["id"],
        "失败的卷重排不应改动章节"
    );

    // 合法完整排列生效：卷序反转，章节 order 跟随卷序重排。
    let id3 = vol3["id"].as_str().unwrap();
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{id1}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [id3, id2, id1] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "合法卷重排失败: {body}");
    let chapters = list_chapters(&app).await;
    let titles: Vec<&str> = chapters
        .iter()
        .map(|chapter| chapter["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["丙", "乙", "甲"]);
    assert_eq!(chapter_orders(&chapters), vec![1, 2, 3]);
}

#[tokio::test]
async fn invalid_chapter_reorder_leaves_orders_untouched() {
    let app = setup().await;
    let a = create_chapter(&app, "甲", None).await;
    let b = create_chapter(&app, "乙", None).await;
    let _c = create_chapter(&app, "丙", None).await;
    let ida = a["id"].as_str().unwrap();
    let idb = b["id"].as_str().unwrap();

    // 缺项 → 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{ida}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [idb, ida] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "缺项应 400: {body}");

    // 重复 → 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{ida}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [ida, ida, ida] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "重复应 400: {body}");

    // 不存在 / 不属于本项目 → 404。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{ida}/reorder"),
        Some(&app.project_id),
        json!({ "orderedIds": [ida, idb, "missing-chapter"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "未知章节应 404: {body}");

    let chapters = list_chapters(&app).await;
    assert_eq!(chapter_orders(&chapters), vec![1, 2, 3]);
    assert_eq!(chapters[0]["id"], json!(ida));
    assert_eq!(chapters[1]["id"], json!(idb));
}

#[tokio::test]
async fn volume_and_chapter_ids_are_scoped_to_current_project() {
    let app = setup().await;
    insert_project(&app, "project-b").await;

    // 项目 A 的卷与章节。
    let vol_a = create_volume(&app, "A 卷").await;
    let vol_a_id = vol_a["id"].as_str().unwrap().to_string();
    let ch_a = create_chapter(&app, "A 章", Some(&vol_a_id)).await;
    let ch_a_id = ch_a["id"].as_str().unwrap().to_string();

    // 用项目 B 的请求头操作项目 A 的真实卷 / 章节 id → 全部 404。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol_a_id}"),
        Some("project-b"),
        json!({ "title": "越权改名" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨项目改名应 404: {body}");

    let (status, body) = delete(
        &app,
        &format!("/api/volumes/{vol_a_id}"),
        Some("project-b"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨项目删卷应 404: {body}");

    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol_a_id}/reorder"),
        Some("project-b"),
        json!({ "orderedIds": [vol_a_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨项目卷重排应 404: {body}");

    let (status, body) = put(
        &app,
        &format!("/api/chapters/{ch_a_id}/move"),
        Some("project-b"),
        json!({ "volumeId": null }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨项目移章应 404: {body}");

    let (status, body) = put(
        &app,
        &format!("/api/chapters/{ch_a_id}/reorder"),
        Some("project-b"),
        json!({ "orderedIds": [ch_a_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨项目章重排应 404: {body}");

    // 项目 A 的数据未被改动。
    let volumes_a = list_volumes(&app).await;
    assert_eq!(volumes_a.len(), 1);
    assert_eq!(volumes_a[0]["title"], json!("A 卷"));
    let chapters_a = list_chapters(&app).await;
    assert_eq!(chapters_a.len(), 1);
    assert_eq!(chapters_a[0]["volumeId"], json!(vol_a_id));

    // 项目 B 可以正常创建自己的卷，但不能把章节挂到项目 A 的卷上。
    let (status, body) = post(
        &app,
        "/api/volumes",
        Some("project-b"),
        json!({ "projectId": "project-b", "title": "B 卷" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "项目 B 建卷失败: {body}");
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some("project-b"),
        json!({ "projectId": "project-b", "title": "B 章", "volumeId": vol_a_id }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨项目挂卷应 404: {body}");
}

#[tokio::test]
async fn create_chapter_into_deleted_volume_is_rejected_without_side_effects() {
    let app = setup().await;
    let volume = create_volume(&app, "将删卷").await;
    let volume_id = volume["id"].as_str().unwrap().to_string();
    let c1 = create_chapter(&app, "甲", Some(&volume_id)).await;

    let (status, body) = delete(
        &app,
        &format!("/api/volumes/{volume_id}"),
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "删卷失败: {body}");

    // 已删除的卷不能再用于新建章节：卷存在性在写入事务内校验。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "title": "乙", "volumeId": volume_id }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "向已删卷新建章节应 404: {body}");
    assert_eq!(body["error"]["message"], json!("卷不存在"));

    let chapters = list_chapters(&app).await;
    assert_eq!(chapters.len(), 1, "失败的创建不应留下章节: {chapters:?}");
    assert_eq!(chapters[0]["id"], c1["id"]);
    assert!(chapters[0]["volumeId"].is_null(), "删卷后原章节应回到未分卷");
    assert_eq!(chapter_orders(&chapters), vec![1]);
}

#[tokio::test]
async fn move_chapter_into_deleted_volume_is_rejected_without_side_effects() {
    let app = setup().await;
    let vol1 = create_volume(&app, "卷甲").await;
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let a = create_chapter(&app, "甲", Some(&vol1_id)).await;
    let vol2 = create_volume(&app, "卷乙").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();
    let b = create_chapter(&app, "乙", Some(&vol2_id)).await;

    let (status, body) = delete(
        &app,
        &format!("/api/volumes/{vol2_id}"),
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "删卷失败: {body}");
    let before = list_chapters(&app).await;

    // 把章节移到已删除的卷：事务内校验卷存在性 → 404，状态不变。
    for chapter in [&a, &b] {
        let chapter_id = chapter["id"].as_str().unwrap();
        let (status, body) = put(
            &app,
            &format!("/api/chapters/{chapter_id}/move"),
            Some(&app.project_id),
            json!({ "volumeId": vol2_id }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "移入已删卷应 404: {body}");
        assert_eq!(body["error"]["message"], json!("卷不存在"));
    }

    let after = list_chapters(&app).await;
    assert_eq!(chapter_orders(&after), chapter_orders(&before));
    assert_eq!(after[0]["id"], a["id"]);
    assert_eq!(after[0]["volumeId"], json!(vol1_id));
    assert_eq!(after[1]["id"], b["id"]);
    assert!(after[1]["volumeId"].is_null(), "乙应保持未分卷");
}

#[tokio::test]
async fn create_volume_ignores_client_order_and_delete_is_not_idempotent() {
    let app = setup().await;
    let (status, body) = post(
        &app,
        "/api/volumes",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "title": "外卷", "order": 99 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建卷失败: {body}");
    assert_eq!(body["data"]["order"], json!(1), "卷序由服务端计算: {body}");
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = post(
        &app,
        "/api/volumes",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "order": 42 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建卷失败: {body}");
    assert_eq!(body["data"]["order"], json!(2), "卷序由服务端计算: {body}");
    assert_eq!(body["data"]["title"], json!("第二卷"));

    let (status, _) = delete(
        &app,
        &format!("/api/volumes/{id}"),
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = delete(
        &app,
        &format!("/api/volumes/{id}"),
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "重复删卷应 404: {body}");
    assert_eq!(body["error"]["message"], json!("卷不存在"));
}

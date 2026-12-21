//! volumes 模块（章节管理的「卷」层）：
//! 卷 CRUD / 默认命名 / 首个卷收纳未分卷章节 / 卷内新建章节 / 跨卷移动 /
//! 卷排序 / 删除卷后的整表重排。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

async fn create_chapter_in(app: &TestApp, title: &str, volume_id: Option<&str>) -> Value {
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

async fn create_volume_in(app: &TestApp, title: &str) -> Value {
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

async fn list_chapters_ordered(app: &TestApp) -> Vec<Value> {
    let (status, body) = get(
        app,
        &format!("/api/chapters/projects/{}", app.project_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "章节列表失败: {body}");
    body["data"].as_array().cloned().unwrap_or_default()
}

async fn list_volumes_ordered(app: &TestApp) -> Vec<Value> {
    let (status, body) = get(
        app,
        &format!("/api/volumes/projects/{}", app.project_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "卷列表失败: {body}");
    body["data"].as_array().cloned().unwrap_or_default()
}

fn chapter_summary(list: &[Value]) -> Vec<(String, i64, Value)> {
    list.iter()
        .map(|chapter| {
            (
                chapter["title"].as_str().unwrap_or_default().to_string(),
                chapter["order"].as_i64().unwrap_or_default(),
                chapter["volumeId"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn volumes_crud_default_titles_and_scope() {
    let app = setup().await;
    let project = app.project_id.clone();

    // 初始：没有卷；章节列表里 volumeId 为 null。
    assert!(list_volumes_ordered(&app).await.is_empty());
    let _a = create_chapter_in(&app, "Alpha", None).await;
    let chapters = list_chapters_ordered(&app).await;
    assert!(chapters[0]["volumeId"].is_null(), "未分卷章节 volumeId 应为 null: {chapters:?}");

    // 空标题 → 按卷序自动命名「第一卷」。
    let vol1 = create_volume_in(&app, "").await;
    assert_eq!(vol1["title"], "第一卷");
    assert_eq!(vol1["order"], 1);
    assert_eq!(vol1["projectId"], project);
    let vol1_id = vol1["id"].as_str().unwrap().to_string();

    // 默认样式「第 9 卷」→ 按实际 order 重新生成为「第二卷」。
    let vol2 = create_volume_in(&app, "第 9 卷").await;
    assert_eq!(vol2["title"], "第二卷");
    assert_eq!(vol2["order"], 2);

    // 自定义卷名原样保留。
    let vol3 = create_volume_in(&app, "风起篇").await;
    assert_eq!(vol3["title"], "风起篇");
    assert_eq!(vol3["order"], 3);

    let volumes = list_volumes_ordered(&app).await;
    let ids: Vec<&str> = volumes.iter().map(|v| v["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        vec![
            vol1_id.as_str(),
            vol2["id"].as_str().unwrap(),
            vol3["id"].as_str().unwrap()
        ]
    );

    // 重命名。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}"),
        Some(&project),
        json!({ "title": "山雨卷" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["title"], "山雨卷");

    // 空串卷名 → 400；不存在的卷 → 404。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}"),
        Some(&project),
        json!({ "title": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    let (status, body) = put(
        &app,
        "/api/volumes/missing",
        Some(&project),
        json!({ "title": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    // 项目作用域：缺 projectId → 400；未知项目 → 404。
    let (status, body) = post(&app, "/api/volumes", None, json!({ "title": "x" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    let (status, body) = post(
        &app,
        "/api/volumes",
        None,
        json!({ "projectId": app.missing_project_id(), "title": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_error_code(&body, "NOT_FOUND");
    let (status, body) = get(&app, "/api/volumes/projects/missing-project", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn first_volume_adopts_ungrouped_chapters_and_new_chapters_insert_at_volume_end() {
    let app = setup().await;

    let a = create_chapter_in(&app, "A", None).await;
    let b = create_chapter_in(&app, "B", None).await;
    let c = create_chapter_in(&app, "C", None).await;
    assert_eq!((a["order"].as_i64(), b["order"].as_i64(), c["order"].as_i64()), (Some(1), Some(2), Some(3)));

    // 第一个卷：自动收纳现有未分卷章节。
    let vol1 = create_volume_in(&app, "").await;
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let chapters = list_chapters_ordered(&app).await;
    assert_eq!(
        chapter_summary(&chapters),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("B".to_string(), 2, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol1_id)),
        ]
    );

    // 第二个卷：不再收纳，保持空卷。
    let vol2 = create_volume_in(&app, "第二卷").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();

    // 在 vol1 内新建章节（默认样式标题「第一章」）→ 插到卷末尾（order 4），标题按新序号生成「第四章」。
    let d = create_chapter_in(&app, "第一章", Some(&vol1_id)).await;
    assert_eq!(d["order"], 4);
    assert_eq!(d["title"], "第四章");
    assert_eq!(d["volumeId"], json!(vol1_id));

    // 在空的 vol2 内新建 → 接在「前一个卷的最后一章」之后（order 5）。
    let e = create_chapter_in(&app, "E", Some(&vol2_id)).await;
    assert_eq!(e["order"], 5);
    assert_eq!(e["volumeId"], json!(vol2_id));

    // 未指定卷 → 追加到全书末尾（order 6，未分卷）。
    let f = create_chapter_in(&app, "F", None).await;
    assert_eq!(f["order"], 6);
    assert!(f["volumeId"].is_null(), "未分卷章节不应带 volumeId: {f}");

    // 第三个卷（排在最后）+ 在空卷内新建 → 接在 vol2 最后一章之后，未分卷章节顺延。
    let vol3 = create_volume_in(&app, "第三卷").await;
    let vol3_id = vol3["id"].as_str().unwrap().to_string();
    let g = create_chapter_in(&app, "G", Some(&vol3_id)).await;
    assert_eq!(g["order"], 6);
    assert_eq!(g["volumeId"], json!(vol3_id));

    let chapters = list_chapters_ordered(&app).await;
    assert_eq!(
        chapter_summary(&chapters),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("B".to_string(), 2, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol1_id)),
            ("第四章".to_string(), 4, json!(vol1_id)),
            ("E".to_string(), 5, json!(vol2_id)),
            ("G".to_string(), 6, json!(vol3_id)),
            ("F".to_string(), 7, json!(null)),
        ]
    );

    // 不存在的卷 → 404「卷不存在」。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&app.project_id),
        json!({ "projectId": app.project_id, "title": "X", "volumeId": "missing-volume" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");
}

#[tokio::test]
async fn move_chapter_between_volumes_and_ungrouped() {
    let app = setup().await;
    let project = app.project_id.clone();

    let a = create_chapter_in(&app, "A", None).await["id"].as_str().unwrap().to_string();
    create_chapter_in(&app, "B", None).await;
    let c = create_chapter_in(&app, "C", None).await["id"].as_str().unwrap().to_string();
    let vol1 = create_volume_in(&app, "").await;
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "第二卷").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();

    // C 移到 vol2（目标卷末尾）。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c}/move"),
        Some(&project),
        json!({ "volumeId": vol2_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["volumeId"], json!(vol2_id));
    assert_eq!(body["data"]["order"], 3);

    // A 也移到 vol2 → 排到 C 之后：B(vol1)=1, C=2, A=3。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/move"),
        Some(&project),
        json!({ "volumeId": vol2_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["order"], 3);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("B".to_string(), 1, json!(vol1_id)),
            ("C".to_string(), 2, json!(vol2_id)),
            ("A".to_string(), 3, json!(vol2_id)),
        ]
    );

    // C 移回未分卷（volumeId: null）→ 未分卷排在最后：B=1, A=2, C=3。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c}/move"),
        Some(&project),
        json!({ "volumeId": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]["volumeId"].is_null(), "body={body}");
    assert_eq!(body["data"]["order"], 3);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("B".to_string(), 1, json!(vol1_id)),
            ("A".to_string(), 2, json!(vol2_id)),
            ("C".to_string(), 3, json!(null)),
        ]
    );

    // 错误口径：不存在的卷 → 404「卷不存在」；不存在的章节 → 404「章节不存在」；缺作用域 → 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c}/move"),
        Some(&project),
        json!({ "volumeId": "missing-volume" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    let (status, body) = put(
        &app,
        "/api/chapters/missing/move",
        Some(&project),
        json!({ "volumeId": null }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "章节不存在");

    let (status, body) = put(&app, &format!("/api/chapters/{c}/move"), None, json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
}

#[tokio::test]
async fn reorder_and_delete_volumes_renumber_chapters() {
    let app = setup().await;
    let project = app.project_id.clone();

    create_chapter_in(&app, "A", None).await;
    create_chapter_in(&app, "B", None).await;
    let c = create_chapter_in(&app, "C", None).await["id"].as_str().unwrap().to_string();
    let d = create_chapter_in(&app, "D", None).await["id"].as_str().unwrap().to_string();
    let vol1 = create_volume_in(&app, "").await; // 收纳 A B C D
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "第二卷").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();

    // C、D 移到 vol2 → A(vol1)=1, B(vol1)=2, C(vol2)=3, D(vol2)=4。
    for id in [&c, &d] {
        let (status, body) = put(
            &app,
            &format!("/api/chapters/{id}/move"),
            Some(&project),
            json!({ "volumeId": vol2_id }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body={body}");
    }
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("B".to_string(), 2, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol2_id)),
            ("D".to_string(), 4, json!(vol2_id)),
        ]
    );

    // 卷排序：vol2 提到前面 → 卷序 [vol2(1), vol1(2)]；章节按新卷序重排：
    // C=1, D=2, A=3, B=4（卷内相对顺序不变）。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}/reorder"),
        Some(&project),
        json!({ "orderedIds": [vol2_id, vol1_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);

    let volumes = list_volumes_ordered(&app).await;
    assert_eq!(volumes[0]["id"], json!(vol2_id));
    assert_eq!(volumes[0]["order"], 1);
    assert_eq!(volumes[1]["id"], json!(vol1_id));
    assert_eq!(volumes[1]["order"], 2);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("C".to_string(), 1, json!(vol2_id)),
            ("D".to_string(), 2, json!(vol2_id)),
            ("A".to_string(), 3, json!(vol1_id)),
            ("B".to_string(), 4, json!(vol1_id)),
        ]
    );

    // 卷排序错误口径：缺 orderedIds → 400；未知卷 → 404「卷不存在」。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}/reorder"),
        Some(&project),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}/reorder"),
        Some(&project),
        json!({ "orderedIds": [vol1_id, "missing-volume"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    // 删除 vol2（含 C、D）：C、D 回到未分卷并排到最后 → A(vol1)=1, B(vol1)=2, C=3, D=4。
    let (status, body) = delete(&app, &format!("/api/volumes/{vol2_id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);
    assert_eq!(body["data"]["movedChapters"], 2);

    let volumes = list_volumes_ordered(&app).await;
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0]["id"], json!(vol1_id));
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("B".to_string(), 2, json!(vol1_id)),
            ("C".to_string(), 3, json!(null)),
            ("D".to_string(), 4, json!(null)),
        ]
    );

    // 删除不存在的卷 → 404。
    let (status, body) = delete(&app, &format!("/api/volumes/{vol2_id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
}

#[tokio::test]
async fn reorder_rejects_partial_or_duplicate_ids_and_delete_middle_volume_renumbers_orders() {
    let app = setup().await;
    let project = app.project_id.clone();

    let vol1 = create_volume_in(&app, "").await;
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();
    let vol3 = create_volume_in(&app, "").await;
    let vol3_id = vol3["id"].as_str().unwrap().to_string();
    assert_eq!(vol1["title"], "第一卷");
    assert_eq!(vol2["title"], "第二卷");
    assert_eq!(vol3["title"], "第三卷");

    // 只提交部分卷 → 400（否则未列出的卷会与其它卷 order 撞车）。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}/reorder"),
        Some(&project),
        json!({ "orderedIds": [vol3_id, vol1_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    assert_error_code(&body, "BAD_REQUEST");

    // 重复 id → 400。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{vol1_id}/reorder"),
        Some(&project),
        json!({ "orderedIds": [vol1_id, vol1_id, vol2_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 失败后卷序保持不变。
    let volumes = list_volumes_ordered(&app).await;
    let orders: Vec<i64> = volumes.iter().map(|v| v["order"].as_i64().unwrap()).collect();
    assert_eq!(orders, vec![1, 2, 3]);

    // 删除中间卷 vol2：剩余卷 order 压成 1..2，新建卷得到 order 3 / 「第三卷」。
    let (status, body) = delete(&app, &format!("/api/volumes/{vol2_id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let volumes = list_volumes_ordered(&app).await;
    let ids: Vec<&str> = volumes.iter().map(|v| v["id"].as_str().unwrap()).collect();
    let orders: Vec<i64> = volumes.iter().map(|v| v["order"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![vol1_id.as_str(), vol3_id.as_str()]);
    assert_eq!(orders, vec![1, 2]);

    let vol_new = create_volume_in(&app, "").await;
    assert_eq!(vol_new["order"], 3);
    assert_eq!(vol_new["title"], "第三卷");
}

#[tokio::test]
async fn restore_chapter_after_reorder_keeps_orders_unique_and_returns_to_its_volume() {
    let app = setup().await;
    let project = app.project_id.clone();

    let _a = create_chapter_in(&app, "A", None).await["id"].as_str().unwrap().to_string();
    let b = create_chapter_in(&app, "B", None).await["id"].as_str().unwrap().to_string();
    let c = create_chapter_in(&app, "C", None).await["id"].as_str().unwrap().to_string();
    let vol1 = create_volume_in(&app, "").await; // 收纳 A B C
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "第二卷").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();

    // 软删除 B（保留旧 order=2 与 volume_id=vol1）。
    let (status, body) = delete(&app, &format!("/api/chapters/{b}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // C 移到 vol2：活跃章节被压成 A=1、C=2（与回收站里 B 的旧 order=2 撞车）。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{c}/move"),
        Some(&project),
        json!({ "volumeId": vol2_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("C".to_string(), 2, json!(vol2_id)),
        ]
    );

    // 还原 B：回到原卷 vol1 的末尾，全书重排为 A=1, B=2, C=3。
    let (status, body) = post(&app, &format!("/api/chapters/{b}/restore"), Some(&project), json!({})).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["order"], 2);
    assert_eq!(body["data"]["volumeId"], json!(vol1_id));
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("B".to_string(), 2, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol2_id)),
        ]
    );
}

#[tokio::test]
async fn empty_volumes_insertion_points() {
    let app = setup().await;

    let vol1 = create_volume_in(&app, "").await;
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();
    let vol3 = create_volume_in(&app, "").await;
    let vol3_id = vol3["id"].as_str().unwrap().to_string();

    // 前序卷全空：在末尾的空卷 vol3 里新建 → 前面没有任何章节，插到最前（order 1）。
    let z = create_chapter_in(&app, "Z", Some(&vol3_id)).await;
    assert_eq!(z["order"], 1);

    // 在前面的空卷 vol1 里新建 → 插到最前（order 1），vol3 的章节顺延为 2。
    let x = create_chapter_in(&app, "X", Some(&vol1_id)).await;
    assert_eq!(x["order"], 1);

    // 中间空卷 vol2：在里面新建 → 接在 vol1 最后一章之后（order 2），vol3 的章节顺延为 3。
    let w = create_chapter_in(&app, "W", Some(&vol2_id)).await;
    assert_eq!(w["order"], 2);

    // vol2 已有章节：再新建 → 插到 vol2 末尾（order 3），vol3 的章节顺延为 4。
    let y = create_chapter_in(&app, "Y", Some(&vol2_id)).await;
    assert_eq!(y["order"], 3);

    // vol3 已有章节：再新建 → 插到 vol3 末尾（order 5）。
    let v = create_chapter_in(&app, "V", Some(&vol3_id)).await;
    assert_eq!(v["order"], 5);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("X".to_string(), 1, json!(vol1_id)),
            ("W".to_string(), 2, json!(vol2_id)),
            ("Y".to_string(), 3, json!(vol2_id)),
            ("Z".to_string(), 4, json!(vol3_id)),
            ("V".to_string(), 5, json!(vol3_id)),
        ]
    );
}

#[tokio::test]
async fn reorder_chapters_with_volumes_keeps_group_order_and_validates_permutation() {
    let app = setup().await;
    let project = app.project_id.clone();

    let a = create_chapter_in(&app, "A", None).await["id"].as_str().unwrap().to_string();
    let b = create_chapter_in(&app, "B", None).await["id"].as_str().unwrap().to_string();
    let c = create_chapter_in(&app, "C", None).await["id"].as_str().unwrap().to_string();
    let vol1 = create_volume_in(&app, "").await; // 收纳 A B C
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "第二卷").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();
    let d = create_chapter_in(&app, "D", Some(&vol2_id)).await["id"].as_str().unwrap().to_string();
    let e = create_chapter_in(&app, "E", Some(&vol2_id)).await["id"].as_str().unwrap().to_string();

    // 部分 / 重复的 orderedIds → 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [a, b] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [a, a, b, c, d, e] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // 卷内相对顺序生效：vol1 改成 C, A, B；vol2 改成 E, D。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [c, a, b, e, d] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("C".to_string(), 1, json!(vol1_id)),
            ("A".to_string(), 2, json!(vol1_id)),
            ("B".to_string(), 3, json!(vol1_id)),
            ("E".to_string(), 4, json!(vol2_id)),
            ("D".to_string(), 5, json!(vol2_id)),
        ]
    );

    // 旧客户端跨卷重排（把 vol2 的 D 排到最前）：卷内相对顺序保留，但分组顺序归一化，
    // order 仍等于展示顺序（卷序 → 卷内章序 → 未分卷）。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [d, a, b, c, e] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("B".to_string(), 2, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol1_id)),
            ("D".to_string(), 4, json!(vol2_id)),
            ("E".to_string(), 5, json!(vol2_id)),
        ]
    );
}

#[tokio::test]
async fn delete_volume_clears_trashed_chapter_volume_and_restore_lands_ungrouped() {
    let app = setup().await;
    let project = app.project_id.clone();

    create_chapter_in(&app, "A", None).await;
    let b = create_chapter_in(&app, "B", None).await["id"].as_str().unwrap().to_string();
    let vol1 = create_volume_in(&app, "").await; // 收纳 A B
    let vol1_id = vol1["id"].as_str().unwrap().to_string();
    let vol2 = create_volume_in(&app, "第二卷").await;
    let vol2_id = vol2["id"].as_str().unwrap().to_string();
    create_chapter_in(&app, "C", Some(&vol2_id)).await;

    // 软删除 vol1 内的 B：保留旧 order=2 与 volume_id=vol1。
    let (status, body) = delete(&app, &format!("/api/chapters/{b}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // 删除 vol1：movedChapters 只统计活跃章节（仅 A），回收站里的 B 不计入。
    let (status, body) = delete(&app, &format!("/api/volumes/{vol1_id}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_success(&body);
    assert_eq!(body["data"]["movedChapters"], 1, "回收站章节不应计入 movedChapters: {body}");

    // 回收站里的 B 同卷 volume_id 也应被置空。
    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}/trash"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let trash = body["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(trash.len(), 1, "回收站应只有 B: {trash:?}");
    assert_eq!(trash[0]["id"], json!(b));
    assert!(trash[0]["volumeId"].is_null(), "删卷后回收站章节 volumeId 应置空: {trash:?}");

    // 剩余卷压成 1..N；活跃章节重排：vol2 的 C 在前，未分卷的 A 排最后。
    let volumes = list_volumes_ordered(&app).await;
    assert_eq!(volumes.len(), 1, "volumes={volumes:?}");
    assert_eq!(volumes[0]["id"], json!(vol2_id));
    assert_eq!(volumes[0]["order"], 1);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("C".to_string(), 1, json!(vol2_id)),
            ("A".to_string(), 2, json!(null)),
        ]
    );

    // 还原 B：原卷 vol1 已不存在，应落到「未分卷」末尾，而不是指向已删卷。
    let (status, body) = post(&app, &format!("/api/chapters/{b}/restore"), Some(&project), json!({})).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert!(body["data"]["volumeId"].is_null(), "还原后 volumeId 应为 null: {body}");
    assert_eq!(body["data"]["order"], 3);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("C".to_string(), 1, json!(vol2_id)),
            ("A".to_string(), 2, json!(null)),
            ("B".to_string(), 3, json!(null)),
        ]
    );
}

#[tokio::test]
async fn trashed_chapter_cannot_be_moved_or_reordered() {
    let app = setup().await;
    let project = app.project_id.clone();

    let a = create_chapter_in(&app, "A", None).await["id"].as_str().unwrap().to_string();
    let b = create_chapter_in(&app, "B", None).await["id"].as_str().unwrap().to_string();
    let c = create_chapter_in(&app, "C", None).await["id"].as_str().unwrap().to_string();
    let vol1 = create_volume_in(&app, "").await; // 收纳 A B C
    let vol1_id = vol1["id"].as_str().unwrap().to_string();

    let (status, body) = delete(&app, &format!("/api/chapters/{b}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // 回收站章节不可移动（指定卷 / 未分卷都一样）。
    for target in [json!(vol1_id), json!(null)] {
        let (status, body) = put(
            &app,
            &format!("/api/chapters/{b}/move"),
            Some(&project),
            json!({ "volumeId": target }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
        assert_eq!(body["error"]["message"], "章节已在回收站");
    }

    // 重排的 orderedIds 必须恰好是全部活跃章节：混入回收站章节、缺项、重复都 400。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a}/reorder"),
        Some(&project),
        json!({ "orderedIds": [a, b, c] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "回收站章节不应能被重排: {body}");
    assert_error_code(&body, "BAD_REQUEST");

    for ordered in [vec![a.clone()], vec![a.clone(), a.clone(), c.clone()]] {
        let (status, body) = put(
            &app,
            &format!("/api/chapters/{a}/reorder"),
            Some(&project),
            json!({ "orderedIds": ordered }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");
    }

    // 失败操作无副作用：活跃章节保持 A(1)、C(3) 的既有软删空洞，回收站 B 仍归 vol1。
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol1_id)),
        ]
    );
    let (status, body) = get(&app, &format!("/api/chapters/projects/{project}/trash"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let trash = body["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(trash.len(), 1, "trash={trash:?}");
    assert_eq!(trash[0]["id"], json!(b));
    assert_eq!(trash[0]["volumeId"], json!(vol1_id));
}

#[tokio::test]
async fn cross_project_volume_and_chapter_ids_are_isolated() {
    let app = setup().await;
    let project_a = app.project_id.clone();

    // 真实第二个项目 B（落主库），有自己的卷与章节。
    let (status, body) = post(&app, "/api/projects", None, json!({ "name": "Project B" })).await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    let project_b = body["data"]["id"].as_str().unwrap().to_string();

    let b_chapter = create_chapter_in_for(&app, &project_b, "B1", None).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b_vol1 = create_volume_in_for(&app, &project_b, "").await; // 收纳 B1
    let b_vol1_id = b_vol1["id"].as_str().unwrap().to_string();
    let b_vol2 = create_volume_in_for(&app, &project_b, "第二卷").await;
    let b_vol2_id = b_vol2["id"].as_str().unwrap().to_string();

    // 项目 A 自己的数据。
    let a_chapter = create_chapter_in(&app, "A1", None).await["id"].as_str().unwrap().to_string();
    let a_vol1 = create_volume_in(&app, "").await; // 收纳 A1
    let a_vol1_id = a_vol1["id"].as_str().unwrap().to_string();
    let a_vol2 = create_volume_in(&app, "第二卷").await;
    let a_vol2_id = a_vol2["id"].as_str().unwrap().to_string();

    // 用项目 A 的 X-Project-Id 操作项目 B 的真实 id：一律 404，不能跨项目命中。
    let (status, body) = put(
        &app,
        &format!("/api/volumes/{b_vol1_id}"),
        Some(&project_a),
        json!({ "title": "hijack" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    let (status, body) = delete(&app, &format!("/api/volumes/{b_vol1_id}"), Some(&project_a)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    let (status, body) = put(
        &app,
        &format!("/api/volumes/{b_vol1_id}/reorder"),
        Some(&project_a),
        json!({ "orderedIds": [b_vol1_id, b_vol2_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    let (status, body) = put(
        &app,
        &format!("/api/volumes/{a_vol1_id}/reorder"),
        Some(&project_a),
        json!({ "orderedIds": [a_vol1_id, b_vol1_id] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    // A 的章节移入 B 的卷 → 卷不存在；B 的章节用 A 的作用域移动 → 章节不存在。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a_chapter}/move"),
        Some(&project_a),
        json!({ "volumeId": b_vol1_id }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    let (status, body) = put(
        &app,
        &format!("/api/chapters/{b_chapter}/move"),
        Some(&project_a),
        json!({ "volumeId": a_vol1_id }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "章节不存在");

    // A 的章节重排混入 B 的章节 id → 404。
    let (status, body) = put(
        &app,
        &format!("/api/chapters/{a_chapter}/reorder"),
        Some(&project_a),
        json!({ "orderedIds": [a_chapter, b_chapter] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "章节不存在");

    // 创建章节时挂到 B 的卷 → 卷不存在。
    let (status, body) = post(
        &app,
        "/api/chapters",
        Some(&project_a),
        json!({ "projectId": project_a, "title": "X", "volumeId": b_vol1_id }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body={body}");
    assert_eq!(body["error"]["message"], "卷不存在");

    // 两个项目的数据都未被越权请求改动。
    let (status, body) = get(&app, &format!("/api/volumes/projects/{project_b}"), Some(&project_b)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let b_volumes = body["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(b_volumes.len(), 2, "b_volumes={b_volumes:?}");
    assert_eq!(b_volumes[0]["id"], json!(b_vol1_id));
    assert_eq!(b_volumes[0]["title"], "第一卷");
    assert_eq!(b_volumes[1]["id"], json!(b_vol2_id));

    let (status, body) = get(&app, &format!("/api/chapters/projects/{project_b}"), Some(&project_b)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let b_chapters = body["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(b_chapters.len(), 1, "b_chapters={b_chapters:?}");
    assert_eq!(b_chapters[0]["id"], json!(b_chapter));
    assert_eq!(b_chapters[0]["volumeId"], json!(b_vol1_id));
    assert_eq!(b_chapters[0]["order"], 1);

    let (status, body) = get(&app, &format!("/api/volumes/projects/{project_a}"), Some(&project_a)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let a_volumes = body["data"].as_array().cloned().unwrap_or_default();
    assert_eq!(a_volumes.len(), 2, "a_volumes={a_volumes:?}");
    assert_eq!(a_volumes[0]["id"], json!(a_vol1_id));
    assert_eq!(a_volumes[1]["id"], json!(a_vol2_id));

    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![("A1".to_string(), 1, json!(a_vol1_id))]
    );
}

async fn create_chapter_in_for(app: &TestApp, project: &str, title: &str, volume_id: Option<&str>) -> Value {
    let mut body = json!({ "projectId": project, "title": title });
    if let Some(volume_id) = volume_id {
        body["volumeId"] = json!(volume_id);
    }
    let (status, response) = post(app, "/api/chapters", Some(project), body).await;
    assert_eq!(status, StatusCode::CREATED, "创建章节失败: {response}");
    response["data"].clone()
}

async fn create_volume_in_for(app: &TestApp, project: &str, title: &str) -> Value {
    let (status, body) = post(
        app,
        "/api/volumes",
        Some(project),
        json!({ "projectId": project, "title": title }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "创建卷失败: {body}");
    body["data"].clone()
}

#[tokio::test]
async fn default_volume_titles_at_ten_eleven_and_default_style_recognition() {
    let app = setup().await;

    for (index, expected) in [
        "第一卷", "第二卷", "第三卷", "第四卷", "第五卷", "第六卷", "第七卷", "第八卷", "第九卷",
        "第十卷", "第 11 卷",
    ]
    .into_iter()
    .enumerate()
    {
        let expected_order = index as i64 + 1;
        let volume = create_volume_in(&app, "").await;
        assert_eq!(volume["order"], expected_order, "volume={volume}");
        assert_eq!(volume["title"], expected, "第 {expected_order} 卷默认名不符合预期: {volume}");
    }

    // 形如「第X卷」的标题按实际 order 重新生成：11 之后不再用中文数字。
    let from_cn_ten = create_volume_in(&app, "第十卷").await;
    assert_eq!(from_cn_ten["order"], 12);
    assert_eq!(from_cn_ten["title"], "第 12 卷");

    let from_cn_eleven = create_volume_in(&app, "第十一卷").await;
    assert_eq!(from_cn_eleven["order"], 13);
    assert_eq!(from_cn_eleven["title"], "第 13 卷");

    let custom = create_volume_in(&app, "外传").await;
    assert_eq!(custom["order"], 14);
    assert_eq!(custom["title"], "外传");
}

#[tokio::test]
async fn soft_delete_keeps_order_hole_until_next_compacting_operation() {
    // 现行口径（已与设计稿对齐）：软删除只标记 deleted_at，不重排活跃章节，因此会保留
    // order 空洞；回收站章节保留旧 order 与 volume_id。新建章节、首卷收纳只是顺延或
    // 改写归属，不会压紧空洞；只有移动、卷排序、删卷、还原、章节重排才会把活跃章节
    // 整表压紧为连续的 1..N。
    let app = setup().await;
    let project = app.project_id.clone();

    create_chapter_in(&app, "A", None).await;
    let b = create_chapter_in(&app, "B", None).await["id"].as_str().unwrap().to_string();
    create_chapter_in(&app, "C", None).await;
    let vol1 = create_volume_in(&app, "").await; // 收纳 A B C
    let vol1_id = vol1["id"].as_str().unwrap().to_string();

    let (status, body) = delete(&app, &format!("/api/chapters/{b}"), Some(&project)).await;
    assert_eq!(status, StatusCode::OK, "body={body}");

    // 软删后活跃章节保留空洞：A=1、C=3（不会立刻压成 1、2）。
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol1_id)),
        ]
    );

    // 在卷内新建 D：接在当前卷内最大 order（3）之后 = 4，不触发重排也不撞号。
    let d = create_chapter_in(&app, "D", Some(&vol1_id)).await;
    assert_eq!(d["order"], 4);

    // 未分卷新建 E：追加到全书末尾 = 5。
    let e = create_chapter_in(&app, "E", None).await;
    assert_eq!(e["order"], 5);
    assert_eq!(
        chapter_summary(&list_chapters_ordered(&app).await),
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("C".to_string(), 3, json!(vol1_id)),
            ("D".to_string(), 4, json!(vol1_id)),
            ("E".to_string(), 5, json!(null)),
        ]
    );

    // 还原 B 才触发整表重排：B 回到原卷 vol1 末尾 → A=1、C=2、D=3、B=4、E=5。
    let (status, body) = post(&app, &format!("/api/chapters/{b}/restore"), Some(&project), json!({})).await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["order"], 4);
    assert_eq!(body["data"]["volumeId"], json!(vol1_id));
    let summary = chapter_summary(&list_chapters_ordered(&app).await);
    assert_eq!(
        summary,
        vec![
            ("A".to_string(), 1, json!(vol1_id)),
            ("C".to_string(), 2, json!(vol1_id)),
            ("D".to_string(), 3, json!(vol1_id)),
            ("B".to_string(), 4, json!(vol1_id)),
            ("E".to_string(), 5, json!(null)),
        ]
    );
    let orders: Vec<i64> = list_chapters_ordered(&app)
        .await
        .iter()
        .map(|chapter| chapter["order"].as_i64().unwrap())
        .collect();
    assert_eq!(orders, (1..=orders.len() as i64).collect::<Vec<_>>(), "还原后应为连续 1..N");
}

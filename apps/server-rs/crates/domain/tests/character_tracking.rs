//! 角色别名合并与当前章出场跟踪。

mod support;

use axum::http::StatusCode;
use serde_json::{json, Value};
use support::*;

async fn create_character(app: &TestApp, name: &str, aliases: Value) -> String {
    let (status, body) = post(
        app,
        "/api/characters",
        Some(&app.project_id),
        json!({
            "projectId": app.project_id,
            "name": name,
            "aliases": aliases,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    body["data"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("缺少 data.id: {body}"))
        .to_string()
}

async fn create_chapter(app: &TestApp, title: &str) -> String {
    let (status, body) = post(
        app,
        "/api/chapters",
        Some(&app.project_id),
        json!({
            "projectId": app.project_id,
            "title": title,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    body["data"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("缺少 data.id: {body}"))
        .to_string()
}

async fn character(app: &TestApp, id: &str) -> Value {
    let (status, body) = get(
        app,
        &format!("/api/characters/{id}"),
        Some(&app.project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    body["data"].clone()
}

fn string_values(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn names_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["name"].as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn merge_aliases_unions_by_id_and_name_without_removing() {
    let app = setup().await;
    let chen = create_character(&app, "陈默", json!(["默哥"])).await;
    let lin = create_character(&app, "林疏", json!([])).await;

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({
            "id": chen.clone(),
            "aliases": ["阿默", " 默哥 ", "陈默", "", "   "],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!(["阿默"]));
    let aliases = string_values(&body["data"]["character"]["aliases"]);
    assert!(aliases.contains(&"默哥".to_string()), "aliases={aliases:?}");
    assert!(aliases.contains(&"阿默".to_string()), "aliases={aliases:?}");
    assert!(!aliases.contains(&"陈默".to_string()), "aliases={aliases:?}");

    // 幂等：重复提交不再新增。
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone(), "aliases": ["默哥", "阿默"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!([]));

    // 按精确 name 查找。
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "name": "林疏", "aliases": ["疏姐"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!(["疏姐"]));
    assert_eq!(body["data"]["character"]["id"].as_str(), Some(lin.as_str()));

    // id 优先于 name：本次应更新陈默，不动林疏。
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone(), "name": "林疏", "aliases": ["默先生"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        body["data"]["character"]["id"].as_str(),
        Some(chen.as_str())
    );
    assert_eq!(body["data"]["added"], json!(["默先生"]));
    let lin_data = character(&app, &lin).await;
    assert!(!string_values(&lin_data["aliases"]).contains(&"默先生".to_string()));
}

#[tokio::test]
async fn merge_aliases_validates_requests_and_missing_targets() {
    let app = setup().await;
    let chen = create_character(&app, "陈默", json!([])).await;

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "aliases": ["阿默"] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "需要 id 或 name");

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone() }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "aliases 必须是数组");

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone(), "aliases": "阿默" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "aliases 必须是数组");

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone(), "aliases": ["阿默", 3] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "aliases 必须是字符串数组");

    let too_many: Vec<String> = (0..51).map(|index| format!("候选{index:02}")).collect();
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone(), "aliases": too_many }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "aliases 最多 50 个");

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": "missing-character", "aliases": ["阿默"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_code(&body, "NOT_FOUND");

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "name": "不存在的角色", "aliases": ["阿默"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_code(&body, "NOT_FOUND");
}

#[tokio::test]
async fn merge_aliases_filters_invalid_lengths_and_caps_total() {
    let app = setup().await;
    let existing: Vec<String> = (0..49).map(|index| format!("别{index:02}")).collect();
    let chen = create_character(&app, "陈默", json!(existing)).await;

    let long_alias = "这是一个超过二十个字符的别名测试文本真的很长";
    assert!(long_alias.chars().count() > 20);
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({
            "id": chen.clone(),
            "aliases": ["阿", long_alias, "新一", "新二"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!(["新一"]));
    let aliases = string_values(&body["data"]["character"]["aliases"]);
    assert_eq!(aliases.len(), 50, "aliases={aliases:?}");
    assert!(aliases.contains(&"新一".to_string()));
    assert!(!aliases.contains(&"新二".to_string()));
    assert!(!aliases.contains(&"阿".to_string()));
    assert!(!aliases.contains(&long_alias.to_string()));

    // 已满 50 个后继续提交：安全返回空并集。
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": chen.clone(), "aliases": ["再一"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!([]));
    assert_eq!(
        string_values(&body["data"]["character"]["aliases"]).len(),
        50
    );
}

#[tokio::test]
async fn merge_aliases_uses_person_key_for_dedupe_and_name_collision() {
    let app = setup().await;
    let chen = create_character(&app, "陈 默", json!(["默哥"])).await;

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({
            "id": chen.clone(),
            "aliases": ["默-哥", "默 哥", "陈默", "陈 默"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!([]));

    let lin = create_character(&app, "林疏", json!([])).await;
    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({ "id": lin, "aliases": ["疏-姐", "疏 姐"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!(["疏-姐"]));
}

#[tokio::test]
async fn merge_aliases_skips_control_html_and_zero_width_aliases() {
    let app = setup().await;
    let chen = create_character(&app, "陈默", json!([])).await;

    let (status, body) = post(
        &app,
        "/api/characters/merge-aliases",
        Some(&app.project_id),
        json!({
            "id": chen.clone(),
            "aliases": [
                "阿\n默",
                "阿\t默",
                "阿\u{0000}默",
                "阿<默",
                "阿>默",
                "阿\u{200B}默",
                "阿\u{200C}默",
                "阿\u{200D}默",
                "阿\u{FEFF}默",
                "好</b>",
                "阿-默",
                "正常"
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!(["阿-默", "正常"]));
    let aliases = string_values(&body["data"]["character"]["aliases"]);
    assert_eq!(aliases, vec!["阿-默".to_string(), "正常".to_string()]);
    assert!(!aliases.iter().any(|alias| alias.contains('<') || alias.contains('>')));
    assert!(!aliases.iter().any(|alias| alias.chars().any(char::is_control)));
    assert!(!aliases.iter().any(|alias| {
        alias.chars().any(|ch| {
            matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
        })
    }));
}

#[tokio::test]
async fn track_chapter_maintains_only_the_current_chapter() {
    let app = setup().await;
    let chapter_a = create_chapter(&app, "第一章").await;
    let chapter_b = create_chapter(&app, "第二章").await;
    let chen = create_character(&app, "陈默", json!(["默哥"])).await;
    let lin = create_character(&app, "林疏", json!(["疏姐"])).await;
    let wang = create_character(&app, "王五", json!([])).await;

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({
            "chapterId": chapter_a.clone(),
            "chapterContent": "陈默站在山门外。",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        body["data"]["added"],
        json!([{ "id": chen.clone(), "name": "陈默" }])
    );
    assert_eq!(body["data"]["removed"], json!([]));

    let chen_data = character(&app, &chen).await;
    assert_eq!(
        string_values(&chen_data["chapters"]),
        vec![chapter_a.clone()]
    );

    // 第二章加入林疏：陈默只保留第一章。
    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({
            "chapterId": chapter_b.clone(),
            "chapterContent": "林疏站在廊下。",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        body["data"]["added"],
        json!([{ "id": lin.clone(), "name": "林疏" }])
    );
    let chen_data = character(&app, &chen).await;
    assert_eq!(string_values(&chen_data["chapters"]), vec![chapter_a.clone()]);

    // 第二章改写成王五：新增王五，移除林疏。
    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({
            "chapterId": chapter_b.clone(),
            "chapterContent": "王五来了。",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        body["data"]["added"],
        json!([{ "id": wang.clone(), "name": "王五" }])
    );
    assert_eq!(
        body["data"]["removed"],
        json!([{ "id": lin.clone(), "name": "林疏" }])
    );
    let lin_data = character(&app, &lin).await;
    assert!(!string_values(&lin_data["chapters"]).contains(&chapter_b));
    let chen_data = character(&app, &chen).await;
    assert_eq!(string_values(&chen_data["chapters"]), vec![chapter_a.clone()]);

    // 同一章再次跟踪且无变化：空结果。
    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({
            "chapterId": chapter_b.clone(),
            "chapterContent": "王五又来了。",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["data"]["added"], json!([]));
    assert_eq!(body["data"]["removed"], json!([]));
}

#[tokio::test]
async fn track_chapter_normalizes_width_zero_width_and_whitespace() {
    let app = setup().await;
    let chapter = create_chapter(&app, "第一章").await;
    let _alice = create_character(&app, "Alice", json!([" Ally "])).await;
    let _zhao = create_character(&app, "赵六", json!(["六 哥"])).await;

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({
            "chapterId": chapter,
            "chapterContent": "Ａ\u{200B}ＬＩＣＥ 推门，六　哥跟在后面。",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let names = names_of(&body["data"]["added"]);
    assert!(names.contains(&"Alice".to_string()), "names={names:?}");
    assert!(names.contains(&"赵六".to_string()), "names={names:?}");
}

#[tokio::test]
async fn track_chapter_strips_html_and_decodes_entities() {
    let app = setup().await;
    let chapter = create_chapter(&app, "第一章").await;
    let chen = create_character(&app, "陈默", json!(["星儿"])).await;

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({
            "chapterId": chapter.clone(),
            "chapterContent": "<p>星儿&nbsp;来了</p>",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(
        body["data"]["added"],
        json!([{ "id": chen.clone(), "name": "陈默" }])
    );
    let chen_data = character(&app, &chen).await;
    assert_eq!(
        string_values(&chen_data["chapters"]),
        vec![chapter.clone()]
    );
}

#[tokio::test]
async fn track_chapter_validates_content_and_deleted_chapters() {
    let app = setup().await;
    let chapter = create_chapter(&app, "第一章").await;
    let chen = create_character(&app, "陈默", json!([])).await;

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({ "chapterId": chapter.clone() }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "chapterContent 必须是字符串");

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({ "chapterId": chapter.clone(), "chapterContent": 3 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["message"], "chapterContent 必须是字符串");

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({ "chapterId": "   ", "chapterContent": "陈默来了。" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_error_code(&body, "BAD_REQUEST");

    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({ "chapterId": "missing-chapter", "chapterContent": "陈默来了。" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_code(&body, "NOT_FOUND");

    // 先让陈默关联本章，再做空正文/零宽正文保护。
    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({ "chapterId": chapter.clone(), "chapterContent": "陈默来了。" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    let before = character(&app, &chen).await;
    assert_eq!(string_values(&before["chapters"]), vec![chapter.clone()]);

    for content in ["", "    ", "\u{200B}\u{200C}\u{200D}\u{FEFF}"] {
        let (status, body) = post(
            &app,
            "/api/characters/track-chapter",
            Some(&app.project_id),
            json!({ "chapterId": chapter.clone(), "chapterContent": content }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "content={content:?} body={body}");
        assert_eq!(body["data"]["added"], json!([]));
        assert_eq!(body["data"]["removed"], json!([]));
    }
    let after = character(&app, &chen).await;
    assert_eq!(before["chapters"], after["chapters"]);

    // 已软删除的章节按不存在处理。
    let deleted = create_chapter(&app, "已删除章节").await;
    let pool = app
        .db
        .project_pool(&app.project_id)
        .await
        .expect("打开项目库失败");
    sqlx::query("UPDATE chapters SET deleted_at = 1 WHERE id = ? AND project_id = ?")
        .bind(&deleted)
        .bind(&app.project_id)
        .execute(&pool)
        .await
        .expect("软删除章节失败");
    let (status, body) = post(
        &app,
        "/api/characters/track-chapter",
        Some(&app.project_id),
        json!({ "chapterId": deleted, "chapterContent": "陈默来了。" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_error_code(&body, "NOT_FOUND");
}

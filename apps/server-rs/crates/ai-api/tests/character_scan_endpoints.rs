//! `POST /api/ai/scan-characters` 端到端测试。
//!
//! 覆盖 `character-tracking-architecture.md` §8.1 A1–A7：算法正/反例、
//! 显式别名、已有角色别名归并、请求校验、上限、确定性与无 AI 配置运行。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use novel_ai::{AiClient, AiConfig};
use novel_ai_api::{router as ai_router, AiApiState};
use novel_core::Config;
use novel_db::Db;
use serde_json::{json, Value};

const PROJECT_ID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct AppFixture {
    base_url: String,
    db: Arc<Db>,
    root: PathBuf,
}

impl AppFixture {
    async fn cleanup(self) {
        self.db.close_all().await;
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 启动临时实例；`ai_provider_config` 传 `{}` 表示没有配置任何 AI。
async fn start_app(features: &str, ai_provider_config: &str) -> AppFixture {
    let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "novel-ai-api-character-scan-{}-{nanos}-{unique}",
        std::process::id()
    ));
    let projects_dir = root.join("projects");
    std::fs::create_dir_all(&projects_dir).unwrap();
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/db/drizzle");
    let db = Db::open(&root.join("main.db"), &projects_dir, &migrations)
        .await
        .unwrap();
    let user_id = db.ensure_local_user().await.unwrap();

    sqlx::query(
        "INSERT INTO projects (id, user_id, name, created_at, updated_at) VALUES (?, ?, '测试书', 1, 1)",
    )
    .bind(PROJECT_ID)
    .bind(&user_id)
    .execute(db.main_pool())
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO user_settings (user_id, ai_features, ai_provider_config, created_at, updated_at) \
         VALUES (?, ?, ?, 1, 1)",
    )
    .bind(&user_id)
    .bind(features)
    .bind(ai_provider_config)
    .execute(db.main_pool())
    .await
    .unwrap();

    let config = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        db_path: root.join("main.db"),
        projects_dir: projects_dir.clone(),
        migrations_dir: migrations.clone(),
        plugins_root: root.join("plugins"),
        plugin_host_url: None,
        host_mode: "all".to_string(),
        web_dist_path: None,
    };
    let state = AiApiState {
        db: db.clone(),
        ai: Arc::new(AiClient::new(AiConfig::from_env())),
        config: Arc::new(config),
    };
    let app = ai_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    AppFixture {
        base_url: format!("http://{addr}"),
        db,
        root,
    }
}

async fn post_scan(app: &AppFixture, body: Value) -> (StatusCode, String) {
    let response = reqwest::Client::new()
        .post(format!("{}/api/ai/scan-characters", app.base_url))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (status, text)
}

async fn scan(app: &AppFixture, body: Value) -> Value {
    let (status, text) = post_scan(app, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true, "{value}");
    assert!(value["data"]["entities"].is_array(), "{value}");
    assert!(value["data"]["aliasMatches"].is_array(), "{value}");
    value["data"].clone()
}

fn names(data: &Value) -> Vec<&str> {
    data["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entity| entity["name"].as_str().unwrap())
        .collect()
}

fn entity<'a>(data: &'a Value, name: &str) -> Option<&'a Value> {
    data["entities"]
        .as_array()?
        .iter()
        .find(|entity| entity["name"] == name)
}

fn aliases_of<'a>(data: &'a Value, name: &str) -> Vec<&'a str> {
    entity(data, name)
        .and_then(|entity| entity["aliases"].as_array())
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn alias_matches(data: &Value) -> &[Value] {
    data["aliasMatches"].as_array().unwrap()
}

#[tokio::test]
async fn scan_characters_positive_corpus_and_explicit_aliases() {
    let app = start_app("{}", "{}").await;

    // SC-P01 + 首次出现排序 + description 为首个证据句。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默走进青山村，在村口停下。陈默抬头看了看天色，继续向前走去。",
            "chapterOrder": 1
        }),
    )
    .await;
    assert_eq!(names(&data), vec!["陈默"], "{data}");
    assert_eq!(
        entity(&data, "陈默").unwrap()["description"],
        "陈默走进青山村，在村口停下。"
    );

    // SC-P02 两个角色不互并别名。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默看着陈星，陈星摇了摇头。陈默叹了口气，转身离开。",
            "chapterOrder": 1
        }),
    )
    .await;
    let found = names(&data);
    assert!(found.contains(&"陈默"), "{data}");
    assert!(found.contains(&"陈星"), "{data}");
    assert!(alias_matches(&data).iter().all(|item| {
        !(item["primaryName"] == "陈默" && item["aliases"].to_string().contains("陈星"))
            && !(item["primaryName"] == "陈星" && item["aliases"].to_string().contains("陈默"))
    }), "{data}");

    // SC-P03 人称别名；亲属称谓不并别名。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默，人称默哥，是青山村出了名的猎户。默哥背着弓走进山林，陈默的爷爷陈北山皱眉站在村口。",
            "chapterOrder": 2
        }),
    )
    .await;
    assert_eq!(aliases_of(&data, "陈默"), vec!["默哥"], "{data}");
    assert!(entity(&data, "陈北山").is_some(), "{data}");
    for forbidden in ["爷爷", "猎户", "青山村", "村口", "山林"] {
        assert!(!names(&data).contains(&forbidden), "{forbidden}: {data}");
    }

    // SC-P04a 字、号、绰号。
    let data = scan(
        &app,
        json!({
            "chapterContent": "诸葛亮走进草庐，诸葛亮字孔明，号卧龙。宋江走进酒楼，宋江绰号及时雨。",
            "chapterOrder": 3
        }),
    )
    .await;
    assert_eq!(aliases_of(&data, "诸葛亮"), vec!["孔明", "卧龙"], "{data}");
    assert_eq!(aliases_of(&data, "宋江"), vec!["及时雨"], "{data}");

    // SC-P04b 又名/外号/被称作/唤作。
    let data = scan(
        &app,
        json!({
            "chapterContent": "李四又名李老四。苏婉外号玉面狐狸。王小虎被称作虎子。赵敏唤作敏敏。",
            "chapterOrder": 4
        }),
    )
    .await;
    for (name, alias) in [
        ("李四", "李老四"),
        ("苏婉", "玉面狐狸"),
        ("王小虎", "虎子"),
        ("赵敏", "敏敏"),
    ] {
        assert!(aliases_of(&data, name).contains(&alias), "{name}: {data}");
    }

    // SC-P05 小名/简称。
    let data = scan(
        &app,
        json!({"chapterContent": "陈默，人称小陈。小陈笑了笑，没有说话。", "chapterOrder": 5}),
    )
    .await;
    assert_eq!(aliases_of(&data, "陈默"), vec!["小陈"], "{data}");

    // SC-P06 有姓名的亲属是角色，亲属称谓作动作主体时也是称谓候选，但不是别名。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默的爷爷陈北山皱眉走来，爷爷看了他一眼。陈北山低声道：“走吧。”",
            "chapterOrder": 6
        }),
    )
    .await;
    assert_eq!(names(&data), vec!["陈北山", "爷爷"], "{data}");
    assert!(aliases_of(&data, "陈北山").is_empty(), "{data}");

    // SC-P09 同一别名多次出现只保留一次。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默，人称默哥。默哥来了。默哥坐下。默哥又站起来。",
            "chapterOrder": 9
        }),
    )
    .await;
    assert_eq!(
        aliases_of(&data, "陈默")
            .iter()
            .filter(|alias| **alias == "默哥")
            .count(),
        1,
        "{data}"
    );
    assert!(alias_matches(&data).is_empty(), "{data}");

    // A1 额外：阿X/小X 称呼 + 动作/言语证据，按首次出现排序。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默说道：“来了。”阿九走进酒楼。小七皱眉。",
            "chapterOrder": 10
        }),
    )
    .await;
    assert_eq!(names(&data), vec!["陈默", "阿九", "小七"], "{data}");

    // A2 `人称陈默为默哥` 反向别名句式。
    let data = scan(
        &app,
        json!({"chapterContent": "人称陈默为默哥。默哥走进客栈。", "chapterOrder": 11}),
    )
    .await;
    assert_eq!(aliases_of(&data, "陈默"), vec!["默哥"], "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_alias_chain_has_no_marker_residue() {
    let app = start_app("{}", "{}").await;

    let data = scan(
        &app,
        json!({"chapterContent": "林疏，又名阿默，人称阿疏。", "chapterOrder": 1}),
    )
    .await;
    assert_eq!(names(&data), vec!["林疏"], "{data}");
    assert_eq!(aliases_of(&data, "林疏"), vec!["阿默", "阿疏"], "{data}");
    assert!(!names(&data).iter().any(|name| name.contains("名阿默")), "{data}");

    let data = scan(
        &app,
        json!({"chapterContent": "陈默，又名默哥，人称默爷。", "chapterOrder": 1}),
    )
    .await;
    assert_eq!(names(&data), vec!["陈默"], "{data}");
    assert_eq!(aliases_of(&data, "陈默"), vec!["默哥", "默爷"], "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_strips_html_and_keeps_existing_grounding() {
    let app = start_app("{}", "{}").await;
    let data = scan(
        &app,
        json!({
            "chapterContent": "<p><strong>陈默</strong>，人称默哥，走进青山村。</p><p>默哥停下脚步，回头看了一眼。</p>",
            "chapterOrder": 7
        }),
    )
    .await;
    assert_eq!(names(&data), vec!["陈默"], "{data}");
    assert_eq!(aliases_of(&data, "陈默"), vec!["默哥"], "{data}");
    for name in names(&data) {
        assert!(!name.contains('<') && !name.contains('>'), "{name}");
    }
    for alias in aliases_of(&data, "陈默") {
        assert!(!alias.contains('<') && !alias.contains('>'), "{alias}");
    }

    // 章节标题不参与正文接地：正文只说「村子」，不得脑补标题里的「青山村」。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默走进村子。",
            "chapterTitle": "青山村",
            "chapterOrder": 8
        }),
    )
    .await;
    assert!(!names(&data).contains(&"青山村"), "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_merge_existing_roles_and_aliases() {
    let app = start_app("{}", "{}").await;

    // SC-P08 已有角色的已知别名不再作为新候选。
    let data = scan(
        &app,
        json!({
            "chapterContent": "默哥走进客栈，四下看了看。",
            "chapterOrder": 8,
            "existingCharacters": [
                {"id": "11111111-1111-4111-8111-111111111111", "name": "陈默", "aliases": ["默哥"]}
            ]
        }),
    )
    .await;
    assert!(names(&data).is_empty(), "{data}");
    assert!(alias_matches(&data).is_empty(), "{data}");

    // SC-P10 已有角色的新别名进入 aliasMatches，不重复建实体。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默，人称默哥，走进客栈。",
            "chapterOrder": 10,
            "existingCharacters": [
                {"id": "11111111-1111-4111-8111-111111111111", "name": "陈默", "aliases": []}
            ]
        }),
    )
    .await;
    assert!(names(&data).is_empty(), "{data}");
    assert_eq!(alias_matches(&data).len(), 1, "{data}");
    assert_eq!(alias_matches(&data)[0]["primaryName"], "陈默");
    assert_eq!(alias_matches(&data)[0]["aliases"], json!(["默哥"]));

    // SC-P11 同一新别名多次出现只产生一条 aliasMatch。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默，人称默哥。默哥走进客栈。默哥坐下。",
            "chapterOrder": 11,
            "existingCharacters": [
                {"id": "11111111-1111-4111-8111-111111111111", "name": "陈默", "aliases": []}
            ]
        }),
    )
    .await;
    assert_eq!(alias_matches(&data).len(), 1, "{data}");
    assert_eq!(alias_matches(&data)[0]["aliases"], json!(["默哥"]));

    // 别名与另一个已有角色撞名时丢弃。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默，人称陈星。",
            "chapterOrder": 12,
            "existingCharacters": [
                {"name": "陈默", "aliases": []},
                {"name": "陈星", "aliases": []}
            ]
        }),
    )
    .await;
    assert!(alias_matches(&data).is_empty(), "{data}");

    // 已有角色用别名出现时，不返回「默哥」这个新角色。
    let data = scan(
        &app,
        json!({
            "chapterContent": "默哥走进客栈。",
            "chapterOrder": 13,
            "existingCharacters": [
                {"name": "陈默", "aliases": ["默哥"]}
            ]
        }),
    )
    .await;
    assert!(names(&data).is_empty(), "{data}");

    // existingCharacters 非法项/缺省项忽略，不阻断扫描。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默走进青山村。",
            "chapterOrder": 14,
            "existingCharacters": [null, 42, {"name": ""}, {"aliases": ["某人"]}]
        }),
    )
    .await;
    assert!(names(&data).contains(&"陈默"), "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_rejects_non_person_candidates() {
    let app = start_app("{}", "{}").await;
    let cases = [
        (
            "SC-N01",
            "少年站在山崖边，黑衣人从松林里走出。那人冷笑道：“守卫都撤了？”爷爷叹了口气，女朋友拉着他的衣袖。他抬头看向玄毒山脉，手里握着狗尾巴草。",
            vec!["少年", "黑衣人", "那人", "守卫", "女朋友", "他", "玄毒山脉", "狗尾巴草", "山崖", "松林"],
        ),
        (
            "SC-N02",
            "青山村外的玄毒山脉终年积雪，黑风寨的守卫在城门口巡逻，巨石旁长满狗尾巴草。",
            vec!["青山村", "玄毒山脉", "黑风寨", "守卫", "城门口", "巨石", "狗尾巴草"],
        ),
        (
            "SC-N04",
            "众人围了上来，少女和少年退到一旁，村长抬手示意大家安静。",
            vec!["众人", "少女", "少年", "村长", "大家"],
        ),
        (
            "SC-N05",
            "他看着她，她却看向别处。",
            vec!["他", "她"],
        ),
        (
            "A3-动作短语",
            "他站了很久。他推开城门。他下山去了。陈星没有回答，转身离开。",
            vec!["他站", "他推开城门", "他下山", "陈星没有"],
        ),
        (
            "A3-职业称谓",
            "将军抬手，掌柜低头，店小二退下。",
            vec!["将军", "掌柜", "店小二"],
        ),
    ];
    for (id, text, forbidden) in cases {
        let data = scan(&app, json!({"chapterContent": text, "chapterOrder": 1})).await;
        for name in forbidden {
            assert!(!names(&data).contains(&name), "{id}: {name}: {data}");
        }
    }

    // SC-N03 职业/亲属称谓不能替代真实姓名。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默是一名铁匠，他的师父李长风皱眉站在炉火旁。",
            "chapterOrder": 12
        }),
    )
    .await;
    assert!(names(&data).contains(&"李长风"), "{data}");
    for forbidden in ["铁匠", "师父", "炉火", "他"] {
        assert!(!names(&data).contains(&forbidden), "{data}");
    }

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_recognizes_round_twenty_two_appellations() {
    let app = start_app("{}", "{}").await;
    let data = scan(
        &app,
        json!({
            "chapterContent": "<p>玄毒山脉前一个小少年坐在一个巨石上，嘴里面叼着一根狗尾巴草，左手撑着下颚。</p><p>“不知道爷爷他们什么时候回来”</p><p>小少年囔囔的的自言自语看着日落的火烧云，因为往日这个时间他的爷爷早就回来了，他也是每天傍晚来到这块巨石上等待。</p>",
            "chapterOrder": 1
        }),
    )
    .await;
    assert_eq!(names(&data), vec!["小少年", "爷爷"], "{data}");
    for name in ["小少年", "爷爷"] {
        assert!(aliases_of(&data, name).is_empty(), "{name}: {data}");
    }
    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_validates_request() {
    let app = start_app("{}", "{}").await;
    let cases = [
        ("空正文", json!({"chapterContent": "", "chapterOrder": 1})),
        ("纯空白", json!({"chapterContent": "   \n\t  ", "chapterOrder": 1})),
        ("负章节号", json!({"chapterContent": "陈默走进客栈。", "chapterOrder": -1})),
        (
            "非法项目 ID",
            json!({"chapterContent": "陈默走进客栈。", "chapterOrder": 1, "projectId": "not-a-uuid"}),
        ),
        (
            "超长正文",
            json!({"chapterContent": "啊".repeat(500_001), "chapterOrder": 1}),
        ),
    ];
    for (id, body) in cases {
        let (status, text) = post_scan(&app, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{id}: {text}");
    }

    // 缺省 chapterOrder / projectId 可用。
    let data = scan(&app, json!({"chapterContent": "陈默走进客栈。"})).await;
    assert!(names(&data).contains(&"陈默"), "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_caps_entities_and_alias_matches() {
    let app = start_app("{}", "{}").await;

    // 20 个新角色上限。
    let given = [
        "元", "光", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸", "子", "丑", "寅",
        "卯", "辰", "巳", "午", "未", "申",
    ];
    let mut text = String::new();
    for character in given {
        text.push_str(&format!("陈{character}走进客栈。"));
    }
    let data = scan(&app, json!({"chapterContent": text, "chapterOrder": 1})).await;
    assert_eq!(data["entities"].as_array().unwrap().len(), 20, "{data}");
    assert_eq!(names(&data)[0], "陈元", "{data}");
    assert_eq!(names(&data)[19], "陈申", "{data}");

    // 50 条 aliasMatches 上限（55 个已有角色各获一个新别名）。
    let surnames = ["陈", "李", "张", "刘", "王", "赵", "吴", "周", "徐", "孙", "马"];
    let given = ["甲", "乙", "丙", "丁", "戊"];
    let mut text = String::new();
    let mut existing = Vec::new();
    for surname in surnames {
        for character in given {
            let name = format!("{surname}{character}");
            text.push_str(&format!("{name}，人称{name}哥。"));
            existing.push(json!({"name": name, "aliases": []}));
        }
    }
    let data = scan(
        &app,
        json!({
            "chapterContent": text,
            "chapterOrder": 1,
            "existingCharacters": existing
        }),
    )
    .await;
    assert_eq!(alias_matches(&data).len(), 50, "{data}");
    for item in alias_matches(&data) {
        assert_eq!(item["aliasType"], "alias_match");
        let primary = item["primaryName"].as_str().unwrap();
        assert!(primary.chars().count() <= 20, "{primary}");
        for alias in item["aliases"].as_array().unwrap() {
            let alias = alias.as_str().unwrap();
            assert!(alias.chars().count() >= 2 && alias.chars().count() <= 20, "{alias}");
        }
    }

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_is_deterministic_without_ai_config() {
    let app = start_app("{}", "{}").await;
    // 连 user_settings 里的 AI 配置都删掉，接口仍应可用（本地确定性算法）。
    sqlx::query("DELETE FROM user_settings")
        .execute(app.db.main_pool())
        .await
        .unwrap();

    let body = json!({
        "chapterContent": "陈默，人称默哥，走进青山村。陈北山皱眉走来。",
        "chapterOrder": 1
    });
    let (status, first) = post_scan(&app, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, second) = post_scan(&app, body).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(first, second, "同输入两次结果必须完全一致");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_accepts_project_header_only() {
    let app = start_app("{}", "{}").await;
    let response = reqwest::Client::new()
        .post(format!("{}/api/ai/scan-characters", app.base_url))
        .header("X-Project-Id", PROJECT_ID)
        .json(&json!({
            "chapterContent": "陈默走进客栈。",
            "chapterOrder": 1
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert!(value["data"]["entities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entity| entity["name"] == "陈默"), "{value}");

    // body projectId 与头不一致时拒绝。
    let response = reqwest::Client::new()
        .post(format!("{}/api/ai/scan-characters", app.base_url))
        .header("X-Project-Id", PROJECT_ID)
        .json(&json!({
            "chapterContent": "陈默走进客栈。",
            "chapterOrder": 1,
            "projectId": "11111111-1111-4111-8111-111111111111"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_feature_frozen_returns_skipped() {
    let app = start_app(r#"{"scanner":false}"#, "{}").await;
    let (status, text) = post_scan(
        &app,
        json!({"chapterContent": "陈默走进客栈。", "chapterOrder": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["skipped"], true, "{value}");
    assert_eq!(value["reason"], "功能已关闭", "{value}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_guards_prefix_nicknames_and_common_names() {
    let app = start_app("{}", "{}").await;

    // P1 反例：普通景物/动物 + 副词或方式动作，不得产出角色。
    let data = scan(
        &app,
        json!({"chapterContent": "村口的老树缓缓摇晃。小猫走了进来。", "chapterOrder": 1}),
    )
    .await;
    assert!(names(&data).is_empty(), "{data}");

    // 第四波 P2：阿/小/老 + 摇头/点头 等非言语动作不得放行（仅明确言语动词可作例外）。
    let data = scan(
        &app,
        json!({"chapterContent": "老树摇头。小猫点头。", "chapterOrder": 1}),
    )
    .await;
    assert!(names(&data).is_empty(), "{data}");

    // P1 正例：阿/小/老 + 常见名字用字（或姓氏）+ 动作/言语证据。
    let data = scan(
        &app,
        json!({"chapterContent": "老陈说道：“走。”小婉笑了。阿福点头。", "chapterOrder": 1}),
    )
    .await;
    for name in ["老陈", "小婉", "阿福"] {
        assert!(names(&data).contains(&name), "{name}: {data}");
    }

    // P2：单字后缀不再误伤常见姓名。
    let data = scan(
        &app,
        json!({"chapterContent": "李丹说道：“好。”张兵点头。", "chapterOrder": 1}),
    )
    .await;
    for name in ["李丹", "张兵"] {
        assert!(names(&data).contains(&name), "{name}: {data}");
    }

    // P2：多字词/整词仍然否决。
    let data = scan(
        &app,
        json!({
            "chapterContent": "士兵走了过来。老汉走了进来。丹药滚落在地，石头挡在路前。",
            "chapterOrder": 1
        }),
    )
    .await;
    for forbidden in ["士兵", "老汉", "丹药", "石头"] {
        assert!(!names(&data).contains(&forbidden), "{forbidden}: {data}");
    }

    // P2：纯 ASCII 姓名/别名可用。
    let data = scan(
        &app,
        json!({"chapterContent": "Bob说道：“走。”陈默，人称Boss。", "chapterOrder": 1}),
    )
    .await;
    assert!(names(&data).contains(&"Bob"), "{data}");
    assert!(aliases_of(&data, "陈默").contains(&"Boss"), "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_handles_adverbs_and_overlapping_actions() {
    let app = start_app("{}", "{}").await;

    // 第四波 P1：副词/方式词紧贴动作词前，不得把姓名截掉。
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默低声说：“走。”苏婉缓缓开口。林疏微微点头。阿福轻轻说：“好。”",
            "chapterOrder": 1
        }),
    )
    .await;
    for name in ["陈默", "苏婉", "林疏", "阿福"] {
        assert!(names(&data).contains(&name), "{name}: {data}");
    }

    // 第四波 P1：重叠动作命中（冷笑 + 笑道）只保留一个锚点，不产出「陈默冷」。
    let data = scan(
        &app,
        json!({"chapterContent": "陈默冷笑道：“好。”", "chapterOrder": 1}),
    )
    .await;
    assert!(names(&data).contains(&"陈默"), "{data}");
    assert!(!names(&data).contains(&"陈默冷"), "{data}");

    // 第五波 P2：叠字副词词形可作名字；姓名 + 副词状语仍取姓名。
    let data = scan(
        &app,
        json!({"chapterContent": "陈微微说：“走。”林默默说：“嗯。”王轻轻说：“好。”赵缓缓说：“来。”", "chapterOrder": 1}),
    )
    .await;
    for name in ["陈微微", "林默默", "王轻轻", "赵缓缓"] {
        assert!(names(&data).contains(&name), "{name}: {data}");
    }
    let data = scan(
        &app,
        json!({"chapterContent": "陈微微低声说：“走。”老陈低声说：“留。”", "chapterOrder": 1}),
    )
    .await;
    assert!(names(&data).contains(&"陈微微"), "{data}");
    assert!(names(&data).contains(&"老陈"), "{data}");
    assert!(
        !names(&data).contains(&"陈微微低声") && !names(&data).contains(&"老陈低声"),
        "{data}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_global_alias_ownership() {
    let app = start_app("{}", "{}").await;

    // 同一别名被两个新候选声明：先出现者获得，后者丢弃。
    let data = scan(
        &app,
        json!({"chapterContent": "陈默，又名阿默。林疏，又名阿默。", "chapterOrder": 1}),
    )
    .await;
    assert_eq!(aliases_of(&data, "陈默"), vec!["阿默"], "{data}");
    assert!(aliases_of(&data, "林疏").is_empty(), "{data}");

    // 别名撞已有角色名：丢弃。
    let data = scan(
        &app,
        json!({
            "chapterContent": "林疏，又名陈默。",
            "chapterOrder": 1,
            "existingCharacters": [{"name": "陈默", "aliases": []}]
        }),
    )
    .await;
    assert!(aliases_of(&data, "林疏").is_empty(), "{data}");
    assert!(alias_matches(&data).is_empty(), "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_bounds_existing_character_input() {
    let app = start_app("{}", "{}").await;
    let long_name = "长".repeat(500);
    let long_alias = "别".repeat(30);
    let data = scan(
        &app,
        json!({
            "chapterContent": "陈默，人称默哥，走进客栈。",
            "chapterOrder": 1,
            "existingCharacters": [
                {"name": long_name, "aliases": ["默哥"]},
                {"name": "陈默", "aliases": [long_alias]}
            ]
        }),
    )
    .await;
    let text = data.to_string();
    assert!(!text.contains(&long_name), "超长已有角色名不得回显: {text}");
    assert!(!text.contains(&long_alias), "超长已有别名不得回显: {text}");
    // 超长别名被忽略后，「默哥」视为已有角色 陈默 的新别名。
    assert_eq!(alias_matches(&data).len(), 1, "{data}");
    assert_eq!(alias_matches(&data)[0]["primaryName"], "陈默");
    assert_eq!(alias_matches(&data)[0]["aliases"], json!(["默哥"]));
    assert!(names(&data).is_empty(), "{data}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_characters_strips_entity_encoded_html() {
    let app = start_app("{}", "{}").await;
    let data = scan(
        &app,
        json!({
            "chapterContent": "<p>陈默&lt;img src=x onerror=alert(1)&gt;，人称默哥，走进青山村。</p>",
            "chapterOrder": 1
        }),
    )
    .await;
    let chen = entity(&data, "陈默").expect("陈默");
    assert_eq!(aliases_of(&data, "陈默"), vec!["默哥"], "{data}");
    let description = chen["description"].as_str().unwrap();
    assert!(
        !description.contains('<') && !description.contains('>'),
        "{description}"
    );
    assert!(
        !description.contains("img") && !description.contains("onerror"),
        "{description}"
    );
    let text = data.to_string();
    assert!(!text.contains("onerror") && !text.contains("<img"), "{text}");

    // 第四波 P3：解码后出现未闭合的 `<字母`，不得吞掉后续正文。
    let data = scan(
        &app,
        json!({
            "chapterContent": "若 x &lt;y 则继续，陈默说：“走。”",
            "chapterOrder": 1
        }),
    )
    .await;
    assert!(names(&data).contains(&"陈默"), "{data}");

    app.cleanup().await;
}

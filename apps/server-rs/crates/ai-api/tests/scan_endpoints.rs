//! `/api/ai/scan`、`/api/ai/scan-timeline-stream`、`/api/ai/extract-events-stream`
//! 的端到端测试。
//!
//! 用本地 axum mock 充当 OpenAI 兼容上游，覆盖：
//!   - `/scan` 结构化扫描结果组装；
//!   - `/scan-characters` 见 `character_scan_endpoints.rs`；
//!   - 两个 SSE 端点的帧顺序 / done / error / quote 校验；
//!   - projectId 与章节内容的校验；
//!   - feature 冻结时返回 JSON `{skipped:true}`。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use novel_ai::{AiClient, AiConfig};
use novel_ai_api::{router as ai_router, AiApiState};
use novel_core::Config;
use novel_db::Db;
use serde_json::{json, Value};

const PROJECT_ID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const CHAPTER: &str = "陈星推开藏经阁的木门，抽出泛黄的残卷。";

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

#[derive(Clone)]
struct MockState;

async fn mock_chat(State(_): State<MockState>, Json(body): Json<Value>) -> Response {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);

    if model == "error" {
        return (StatusCode::INTERNAL_SERVER_ERROR, "upstream exploded").into_response();
    }

    let content = match model.as_str() {
        "scan" => json!({
            "entities": [
                {"type":"character","name":"陈星","description":"少年","mentioned":true,"active":true},
                {"type":"event","name":"旧格式事件","description":"兜底事件"},
                {"type":"item","name":"残卷"}
            ],
            "events": [{
                "title":"陈星夜探藏经阁",
                "description":"陈星潜入藏经阁抽取残卷。",
                "type":"event",
                "characterNames":["陈星", 1],
                "chapterOrder": 99,
                "timestamp":"子时"
            }],
            "stateChanges": [{"entityType":"character","entityId":"陈星","attribute":"位置","oldValue":"外面","newValue":"藏经阁","context":"推门"}],
            "foreshadows": [],
            "consistencyIssues": [],
            "themes": ["探秘"],
            "tone": "紧张",
            "keyLines": ["陈星推开藏经阁的木门"]
        })
        .to_string(),
        "scan-character-aliases" => json!({
            "entities": [
                {
                    "type":"character",
                    "name":"陈默",
                    "description":"赶路的年轻人",
                    "aliases":["默哥","少年","陈星"],
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"character",
                    "name":"陈星",
                    "description":"同行的人",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"item",
                    "name":"玄铁匣",
                    "aliases":["默哥"],
                    "mentioned":true,
                    "active":true
                }
            ],
            "aliasMatches": [
                {
                    "aliasType":"alias_match",
                    "primaryName":"陈默",
                    "aliases":["默哥","少年","陈默"],
                    "context":"陈默，人称默哥"
                },
                {
                    "aliasType":"alias_match",
                    "primaryName":"陈默",
                    "aliases":["默哥"],
                    "context":"重复别名"
                },
                {
                    "aliasType":"alias_match",
                    "primaryName":"陈默",
                    "aliases":["陈星"],
                    "context":"陈星是另一个角色"
                },
                {
                    "aliasType":"alias_match",
                    "primaryName":"苏婉",
                    "aliases":["婉姐"],
                    "context":"原文没有苏婉"
                }
            ]
        })
        .to_string(),
        "scan-character-ownership" => json!({
            "entities": [
                {
                    "type":"character",
                    "name":"林疏",
                    "description":"新出现的角色",
                    "aliases":["陈默","阿默"],
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"character",
                    "name":"苏婉",
                    "description":"同行的角色",
                    "aliases":["阿默"],
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"character",
                    "name":"陈默",
                    "description":"已有角色",
                    "aliases":["默哥"],
                    "mentioned":true,
                    "active":true
                }
            ],
            "aliasMatches": [
                {
                    "aliasType":"alias_match",
                    "primaryName":"陈默",
                    "aliases":["阿默"],
                    "context":"陈默，又名阿默"
                }
            ]
        })
        .to_string(),
        "scan-location-filter" => json!({
            "entities": [
                {
                    "type":"character",
                    "name":"陈默",
                    "description":"赶路的少年",
                    "context":"陈默带着狗尾巴草和玄铁匣走进玄毒山脉",
                    "mentioned":true,
                    "active":true
                },
                {"type":"character","name":"爷爷","description":"同行老人","mentioned":true,"active":true},
                {
                    "type":"item",
                    "name":"玄铁匣",
                    "description":"随身的铁匣",
                    "context":"陈默带着狗尾巴草和玄铁匣",
                    "mentioned":true,
                    "active":true
                },
                {"type":"item","name":"狗尾巴草","description":"路边的草","mentioned":true,"active":true},
                {
                    "type":"location",
                    "name":"玄毒山脉",
                    "description":"少年进入的山脉",
                    "context":"陈默带着狗尾巴草和玄铁匣走进玄毒山脉",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"巨石",
                    "description":"山中的巨石",
                    "context":"巨石滚落",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"青山村",
                    "description":"章节标题所指的村庄",
                    "context":"青山村",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"远处",
                    "description":"远处的动静",
                    "context":"远处传来喊声",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"黑风寨",
                    "description":"山寨",
                    "context":"黑风寨的人赶来",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"陈默",
                    "description":"同响应角色名误识别为地点",
                    "context":"陈默带着狗尾巴草和玄铁匣走进玄毒山脉",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"玄铁匣",
                    "description":"同响应物品名误识别为地点",
                    "context":"陈默带着狗尾巴草和玄铁匣",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"爷爷",
                    "description":"亲属称谓误识别为地点",
                    "context":"爷爷站在远处喊他",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"老陈",
                    "description":"JSON 已有角色误识别为地点",
                    "context":"老陈捧着青瓷瓶站在山口",
                    "mentioned":true,
                    "active":true
                },
                {
                    "type":"location",
                    "name":"青瓷瓶",
                    "description":"JSON 已有物品误识别为地点",
                    "context":"老陈捧着青瓷瓶站在山口",
                    "mentioned":true,
                    "active":true
                }
            ],
            "events": [{
                "title":"少年进入玄毒山脉",
                "description":"陈默走进玄毒山脉，巨石滚落，黑风寨的人赶来。",
                "type":"event",
                "characterNames":["陈默"],
                "chapterOrder":1,
                "timestamp":""
            }],
            "stateChanges": [],
            "foreshadows": [],
            "consistencyIssues": [],
            "themes": ["冒险"],
            "tone": "紧张",
            "keyLines": ["陈默带着狗尾巴草和玄铁匣走进玄毒山脉"]
        })
        .to_string(),
        "scan-stream" => [
            r#"{"entityType":"character","name":"陈星","description":"少年","context":"陈星推开门"}"#,
            r#"{"aliasType":"alias_match","primaryName":"陈星","aliases":["星儿"],"context":"星儿唤他"}"#,
            r#"{"transferType":"item_transfer","itemName":"残卷","fromCharacter":"系统","toCharacter":"陈星","action":"gained","context":"系统发放残卷"}"#,
            r#"{"assertionType":"location_relation","subject":"藏经阁","object":"陈星","type":"位于","context":"陈星推开藏经阁的木门"}"#,
            r#"{"bindType":"system_bind","characterName":"陈星","systemName":"人生模拟器","action":"bind","context":"绑定成功"}"#,
            r#"{"creditType":"credit_transaction","action":"gain","characterName":"陈星","amount":100,"reason":"新手奖励"}"#,
            r#"{"title":"陈星夜探藏经阁","description":"陈星潜入藏经阁抽取残卷。","type":"event","characterNames":["陈星"],"quote":"陈星推开藏经阁的木门"}"#,
        ]
        .join("\n"),
        "extract" => [
            r#"{"title":"陈星夜探藏经阁","description":"陈星潜入藏经阁抽取残卷。","type":"event","characterNames":["陈星"],"quote":"陈星推开藏经阁的木门"}"#,
            r#"{"title":"编造事件","description":"编造。","type":"event","characterNames":["陈星"],"quote":"陈星偷走残卷"}"#,
        ]
        .join("\n"),
        _ => "{}".to_string(),
    };

    if stream {
        let chunk_size = (content.chars().count() / 4).max(7);
        let mut body = String::new();
        let chars: Vec<char> = content.chars().collect();
        for chunk in chars.chunks(chunk_size) {
            let text: String = chunk.iter().collect();
            body.push_str(&format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"content":text}}]})
            ));
        }
        body.push_str(&format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]})
        ));
        return sse(body);
    }

    Json(json!({
        "choices": [{
            "message": { "role": "assistant", "content": content },
            "finish_reason": "stop"
        }]
    }))
    .into_response()
}

fn sse(body: String) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn start_mock_upstream() -> String {
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_chat))
        .with_state(MockState);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

async fn start_app(model: &str, upstream_base: &str) -> AppFixture {
    start_app_with_features(model, upstream_base, "{}").await
}

async fn start_app_with_features(model: &str, upstream_base: &str, features: &str) -> AppFixture {
    let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "novel-ai-api-scan-{}-{nanos}-{unique}",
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

    let ai_provider_config = json!({
        "provider": "custom",
        "baseUrl": upstream_base,
        "apiKey": "test-key",
        "model": model,
    })
    .to_string();
    sqlx::query(
        "INSERT INTO user_settings (user_id, ai_features, ai_provider_config, created_at, updated_at) \
         VALUES (?, ?, ?, 1, 1)",
    )
    .bind(&user_id)
    .bind(features)
    .bind(&ai_provider_config)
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

async fn post_json(url: &str, body: Value) -> (StatusCode, HeaderMap, String) {
    let response = reqwest::Client::new()
        .post(url)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let text = response.text().await.unwrap();
    (status, headers, text)
}

fn parse_frames(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .collect()
}

fn scan_body(project_id: &str) -> Value {
    json!({
        "chapterContent": CHAPTER,
        "chapterTitle": "夜探藏经阁",
        "chapterOrder": 3,
        "projectName": "测试书",
        "projectId": project_id,
    })
}

fn extract_body(project_id: &str) -> Value {
    json!({
        "chapterContent": CHAPTER,
        "chapterTitle": "夜探藏经阁",
        "chapterOrder": 3,
        "keyword": "陈星",
        "keywordAliases": ["星儿"],
        "projectId": project_id,
    })
}

#[tokio::test]
async fn scan_success_shape() {
    let upstream = start_mock_upstream().await;
    let app = start_app("scan", &upstream).await;

    let (status, headers, text) =
        post_json(&format!("{}/api/ai/scan", app.base_url), scan_body(PROJECT_ID)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(headers.contains_key("x-ratelimit-limit"));
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    let data = &value["data"];

    // entities 排除 type=event，保留其余原样。
    let entities = data["entities"].as_array().unwrap();
    assert_eq!(entities.len(), 2);
    assert!(entities.iter().all(|entity| entity["type"] != "event"));
    assert_eq!(
        entities
            .iter()
            .find(|entity| entity["name"] == "陈星")
            .unwrap()["aliases"],
        json!([])
    );
    // 模型未返回 aliasMatches 时，响应也必须始终带空数组。
    assert_eq!(data["aliasMatches"], json!([]));

    // events 优先 events 数组，强制/保留数字章节号，再追加 entities 兜底去重。
    let events = data["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["title"], "陈星夜探藏经阁");
    assert_eq!(events[0]["characterNames"], json!(["陈星"]));
    assert_eq!(events[0]["chapterOrder"], 99);
    assert_eq!(events[0]["timestamp"], "子时");
    assert_eq!(events[1]["title"], "旧格式事件");
    assert_eq!(events[1]["type"], "event");
    assert_eq!(events[1]["chapterOrder"], 3);

    assert_eq!(data["themes"], json!(["探秘"]));
    assert_eq!(data["tone"], "紧张");
    assert_eq!(data["keyLines"], json!(["陈星推开藏经阁的木门"]));
    assert_eq!(data["foreshadows"], json!([]));

    app.cleanup().await;
}

#[tokio::test]
async fn scan_filters_location_candidates_deterministically() {
    let upstream = start_mock_upstream().await;
    let app = start_app("scan-location-filter", &upstream).await;
    let body = json!({
        "chapterContent": "陈默带着狗尾巴草和玄铁匣走进玄毒山脉，爷爷站在远处喊他，巨石滚落，黑风寨的人赶来，老陈捧着青瓷瓶站在山口。",
        "chapterTitle": "第一章 青山村",
        "chapterOrder": 1,
        "projectName": "测试书",
        "existingEntities": "{\"characters\":[{\"name\":\"老陈\"}],\"items\":[\"青瓷瓶\"],\"locations\":[\"玄毒山脉\"]}",
        "projectId": PROJECT_ID,
    });

    let (status, _, text) =
        post_json(&format!("{}/api/ai/scan", app.base_url), body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    let entities = value["data"]["entities"].as_array().unwrap();

    let locations: Vec<&Value> = entities
        .iter()
        .filter(|entity| entity["type"] == "location")
        .collect();
    let location_names: Vec<&str> = locations
        .iter()
        .map(|entity| entity["name"].as_str().unwrap())
        .collect();
    assert_eq!(location_names, vec!["玄毒山脉", "黑风寨"]);
    assert!(entities.iter().all(|entity| entity.get("context").is_none()));

    assert!(entities.contains(&json!({
        "type":"character",
        "name":"陈默",
        "description":"赶路的少年",
        "aliases":[],
        "mentioned":true,
        "active":true
    })));
    assert!(entities.contains(&json!({
        "type":"character",
        "name":"爷爷",
        "description":"同行老人",
        "aliases":[],
        "mentioned":true,
        "active":true
    })));
    assert!(entities.contains(&json!({
        "type":"item",
        "name":"玄铁匣",
        "description":"随身的铁匣",
        "mentioned":true,
        "active":true
    })));
    assert!(entities.contains(&json!({
        "type":"item",
        "name":"狗尾巴草",
        "description":"路边的草",
        "mentioned":true,
        "active":true
    })));
    assert_eq!(value["data"]["events"][0]["title"], json!("少年进入玄毒山脉"));
    assert_eq!(value["data"]["themes"], json!(["冒险"]));

    app.cleanup().await;
}

#[tokio::test]
async fn scan_filters_character_aliases_deterministically() {
    let upstream = start_mock_upstream().await;
    let app = start_app("scan-character-aliases", &upstream).await;
    let body = json!({
        "chapterContent": "陈默，人称默哥。陈星走来。少年站着。",
        "chapterTitle": "同行",
        "chapterOrder": 2,
        "projectName": "测试书",
        "projectId": PROJECT_ID,
    });

    let (status, _, text) = post_json(&format!("{}/api/ai/scan", app.base_url), body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    let entities = value["data"]["entities"].as_array().unwrap();
    assert_eq!(
        entities.iter().find(|entity| entity["name"] == "陈默").unwrap()["aliases"],
        json!(["默哥"])
    );
    assert_eq!(
        entities.iter().find(|entity| entity["name"] == "陈星").unwrap()["aliases"],
        json!([])
    );
    assert!(entities
        .iter()
        .find(|entity| entity["name"] == "玄铁匣")
        .unwrap()
        .get("aliases")
        .is_none());

    let aliases = value["data"]["aliasMatches"].as_array().unwrap();
    assert_eq!(aliases.len(), 1, "{aliases:?}");
    assert_eq!(aliases[0]["primaryName"], "陈默");
    assert_eq!(aliases[0]["aliases"], json!(["默哥"]));

    app.cleanup().await;
}

#[tokio::test]
async fn scan_filters_character_aliases_across_roles() {
    let upstream = start_mock_upstream().await;
    let app = start_app("scan-character-ownership", &upstream).await;
    let body = json!({
        "chapterContent": "林疏，又名阿默。苏婉来了。陈默，又名阿默。默哥来了。",
        "chapterTitle": "同行",
        "chapterOrder": 3,
        "projectName": "测试书",
        "projectId": PROJECT_ID,
        "existingEntities": "角色: 陈默(别名:默哥)",
    });

    let (status, _, text) = post_json(&format!("{}/api/ai/scan", app.base_url), body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    let entities = value["data"]["entities"].as_array().unwrap();
    // 林疏：别名「陈默」是已有角色名 → 过滤；「阿默」保留。
    assert_eq!(
        entities
            .iter()
            .find(|entity| entity["name"] == "林疏")
            .unwrap()["aliases"],
        json!(["阿默"]),
        "{text}"
    );
    // 苏婉：「阿默」已被林疏占用 → 过滤。
    assert_eq!(
        entities
            .iter()
            .find(|entity| entity["name"] == "苏婉")
            .unwrap()["aliases"],
        json!([]),
        "{text}"
    );
    // 陈默（已有角色）：自己的已有别名允许保留，别的角色已占用的「阿默」不可用。
    assert_eq!(
        entities
            .iter()
            .find(|entity| entity["name"] == "陈默")
            .unwrap()["aliases"],
        json!(["默哥"]),
        "{text}"
    );
    // 阿默已归林疏，陈默的 aliasMatches 行不得再拿它。
    assert_eq!(value["data"]["aliasMatches"], json!([]), "{text}");

    app.cleanup().await;
}

#[tokio::test]
async fn scan_locations_runs_without_calling_the_model() {
    let upstream = start_mock_upstream().await;
    let app = start_app("error", &upstream).await;
    let body = json!({
        "chapterContent": "玄毒山脉前的小少年看见巨石滚落，远处传来喊声，黑风寨的人赶来。"
    });

    let (status, headers, text) =
        post_json(&format!("{}/api/ai/scan-locations", app.base_url), body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!headers.contains_key("x-ratelimit-limit"));
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);

    let entities = value["data"]["entities"].as_array().unwrap();
    let names: Vec<&str> = entities
        .iter()
        .map(|entity| entity["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["玄毒山脉", "黑风寨"]);
    for entity in entities {
        assert_eq!(entity["type"], "location");
        assert_eq!(entity["mentioned"], true);
        assert_eq!(entity["active"], true);
        assert!(entity["description"]
            .as_str()
            .is_some_and(|description| description.contains(entity["name"].as_str().unwrap())));
        let mut keys: Vec<&str> = entity
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec!["active", "description", "mentioned", "name", "type"]
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn scan_locations_strips_html_chapter_content() {
    let upstream = start_mock_upstream().await;
    let app = start_app("error", &upstream).await;
    let body = json!({
        "chapterContent": "<p>玄毒山脉前一个小少年坐在一个巨石上。</p><p>远处传来喊声，黑风寨的人赶来。</p>",
        "chapterOrder": 1,
    });

    let (status, _, text) =
        post_json(&format!("{}/api/ai/scan-locations", app.base_url), body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    let entities = value["data"]["entities"].as_array().unwrap();
    let names: Vec<&str> = entities
        .iter()
        .map(|entity| entity["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["玄毒山脉", "黑风寨"]);
    for entity in entities {
        let name = entity["name"].as_str().unwrap();
        let description = entity["description"].as_str().unwrap();
        assert!(!name.contains('<') && !name.contains('>'), "{name}");
        assert!(
            !description.contains('<') && !description.contains('>'),
            "{description}"
        );
        assert!(description.contains(name), "{description}");
    }

    app.cleanup().await;
}

#[tokio::test]
async fn scan_stream_emits_all_record_kinds_then_done() {
    let upstream = start_mock_upstream().await;
    let app = start_app("scan-stream", &upstream).await;

    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan-timeline-stream", app.base_url),
        scan_body(PROJECT_ID),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);

    let entities: Vec<&Value> = frames.iter().filter(|f| f.get("entityType").is_some()).collect();
    assert_eq!(entities.len(), 1);
    assert_eq!(entities[0]["name"], "陈星");

    assert!(frames.iter().any(|f| f["aliasType"] == "alias_match"));
    assert!(frames.iter().any(|f| f["transferType"] == "item_transfer"));
    assert!(frames.iter().any(|f| f["assertionType"] == "location_relation"));
    assert!(frames.iter().any(|f| f["bindType"] == "system_bind"));
    assert!(frames.iter().any(|f| f["creditType"] == "credit_transaction"));
    let events: Vec<&Value> = frames.iter().filter(|f| f.get("title").is_some()).collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["quote"], "陈星推开藏经阁的木门");
    assert_eq!(events[0]["chapterOrder"], 3);

    assert_eq!(frames.last().unwrap()["done"], true);

    app.cleanup().await;
}

#[tokio::test]
async fn extract_stream_drops_fabricated_quote_then_done() {
    let upstream = start_mock_upstream().await;
    let app = start_app("extract", &upstream).await;

    let (status, _, text) = post_json(
        &format!("{}/api/ai/extract-events-stream", app.base_url),
        extract_body(PROJECT_ID),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    let events: Vec<&Value> = frames.iter().filter(|f| f.get("title").is_some()).collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["title"], "陈星夜探藏经阁");
    assert_eq!(frames.last().unwrap()["done"], true);

    app.cleanup().await;
}

#[tokio::test]
async fn stream_upstream_error_emits_error_frame() {
    let upstream = start_mock_upstream().await;

    let app = start_app("error", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan-timeline-stream", app.base_url),
        scan_body(PROJECT_ID),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert!(frames.iter().any(|frame| frame["error"] == true));
    assert!(frames.iter().any(|frame| frame["message"] == "流式扫描失败"));
    app.cleanup().await;

    let app = start_app("error", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/extract-events-stream", app.base_url),
        extract_body(PROJECT_ID),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert!(frames.iter().any(|frame| frame["error"] == true));
    assert!(frames.iter().any(|frame| frame["message"] == "提取失败"));
    app.cleanup().await;
}

#[tokio::test]
async fn validation_and_missing_project() {
    let upstream = start_mock_upstream().await;
    let app = start_app("scan", &upstream).await;

    // 流式端点 projectId 必填。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan-timeline-stream", app.base_url),
        json!({
            "chapterContent": CHAPTER,
            "chapterTitle": "夜探藏经阁",
            "chapterOrder": 3,
            "projectName": "测试书",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["error"]["code"],
        "BAD_REQUEST"
    );

    // 非 UUID projectId。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan", app.base_url),
        scan_body("p1"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");

    // 空章节内容。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan", app.base_url),
        json!({
            "chapterContent": "",
            "chapterTitle": "夜探藏经阁",
            "chapterOrder": 3,
            "projectName": "测试书",
            "projectId": PROJECT_ID,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");

    // 不存在的项目 → 404。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/extract-events-stream", app.base_url),
        extract_body("11111111-2222-3333-4444-555555555555"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");

    app.cleanup().await;
}

#[tokio::test]
async fn scanner_feature_frozen_returns_skipped_json() {
    let upstream = start_mock_upstream().await;
    let app = start_app_with_features("scan", &upstream, r#"{"scanner":false}"#).await;

    let (status, _, text) =
        post_json(&format!("{}/api/ai/scan", app.base_url), scan_body(PROJECT_ID)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["skipped"], true);
    assert_eq!(value["reason"], "功能已关闭");

    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan-locations", app.base_url),
        json!({ "chapterContent": "玄毒山脉前有一块巨石。" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["skipped"], true);
    assert_eq!(value["reason"], "功能已关闭");

    // SSE 端点同样返回 JSON 冻结响应（不是 SSE）。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/scan-timeline-stream", app.base_url),
        scan_body(PROJECT_ID),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["skipped"],
        true
    );

    app.cleanup().await;
}

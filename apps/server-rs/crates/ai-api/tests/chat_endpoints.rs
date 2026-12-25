//! `/api/ai/chat`、`/api/ai/chat-stream`、`/api/ai/ghost` 的端到端测试。
//!
//! 用本地 axum mock 充当 OpenAI 兼容上游，无需真实 API Key：
//!   - `model = "success"`   普通回复（非流式 / 流式）
//!   - `model = "structured"` 结构化 JSON 回复
//!   - `model = "tool"`      第一次返回 tool_call，第二次返回正文
//!   - `model = "ghost"`     ghost 原文
//!   - `model = "error"`     上游 500

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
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

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct AppFixture {
    base_url: String,
    db: Arc<Db>,
    root: PathBuf,
}

impl AppFixture {
    async fn cleanup(self) {
        self.db.close_all().await;
        let _ = std::fs::remove_dir_all(self.root);
    }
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

#[derive(Clone)]
struct MockState;

async fn mock_chat(
    State(_): State<MockState>,
    Json(body): Json<Value>,
) -> Response {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let has_tool_message = body
        .get("messages")
        .and_then(Value::as_array)
        .map(|messages| {
            messages
                .iter()
                .any(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
        })
        .unwrap_or(false);

    if model == "error" {
        return (StatusCode::INTERNAL_SERVER_ERROR, "upstream exploded").into_response();
    }
    if model == "ghost" {
        return Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": "“他停下脚步。”" },
                "finish_reason": "stop"
            }]
        }))
        .into_response();
    }
    if model == "structured" {
        let content = "```json\n{\"response\":\"答复\",\"questions\":[\"问\"],\"contextualAwareness\":{\"plotProgression\":\"推进\"}}\n```";
        return Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": content },
                "finish_reason": "stop"
            }]
        }))
        .into_response();
    }
    if model == "consistency" {
        let content = json!({
            "inconsistencies": [{
                "type": "character",
                "description": "性格前后矛盾",
                "affectedElements": [{ "type": "character", "id": "c1", "name": "林墨" }],
                "evidence": ["第一章"],
                "severity": "high",
                "suggestions": ["统一设定"],
            }],
            "overallConsistencyScore": 0.8,
            "recommendations": ["补充设定"],
        });
        return Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": content.to_string() },
                "finish_reason": "stop"
            }]
        }))
        .into_response();
    }
    if model == "style" {
        // 同时包含完整版与 simplified 版的字段，供两个分支复用。
        let content = json!({
            "style": {
                "sentenceStructure": { "averageLength": 18, "complexity": "high", "rhythm": "明快", "patterns": ["短句"] },
                "dialogue": { "naturalness": "high", "length": "short", "content": "对白", "tags": ["口语"] }
            },
            "styleSignature": "冷峻",
            "guidelines": ["多用短句"],
            "warnings": [],
            "sentenceLength": { "average": 17, "complexity": "medium", "rhythm": "紧凑" },
            "perspective": { "type": "第三人称有限", "person": "第三人称有限" },
            "dialogueStyle": { "frequency": "high", "avgLength": "short", "naturalness": "自然" },
            "paragraphLength": { "average": 80, "pattern": "mixed" },
        });
        return Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": content.to_string() },
                "finish_reason": "stop"
            }]
        }))
        .into_response();
    }
    if model == "timeline" {
        let content = json!({
            "nodes": [{ "id": "e1", "title": "开局", "type": "event", "x": 10, "y": 20 }],
            "edges": [{ "id": "r1", "source": "e1", "target": "e2", "type": "sequence" }],
            "summary": "因果清晰",
            "insights": ["伏笔呼应"],
        });
        return Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": content.to_string() },
                "finish_reason": "stop"
            }]
        }))
        .into_response();
    }
    if model == "quick-phrases" {
        return Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": "[\"林墨\", \"青云宗\"]" },
                "finish_reason": "stop"
            }]
        }))
        .into_response();
    }
    if model == "tool-read" && has_tool_message {
        return sse(format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":"读完了"}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
        ));
    }
    if model == "tool-read" && !has_tool_message {
        return sse(format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_r1","function":{"name":"read_chapter","arguments":"{\"chapter_title\":null,\"chapter_order\":1}"}}]}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
        ));
    }
    if model == "tool" && has_tool_message {
        return sse(format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":"工具已完成"}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
        ));
    }
    if model == "tool" && !has_tool_message {
        if stream {
            return sse(format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"list_chapters","arguments":"{}"}}]}}]}),
                json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
            ));
        }
        return Json(json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": { "name": "list_chapters", "arguments": "{}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        }))
        .into_response();
    }

    if stream {
        sse(format!(
            "data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"reasoning_content":"想"}}]}),
            json!({"choices":[{"delta":{"content":"你好"}}]}),
            json!({"choices":[{"delta":{"content":"，作者"},"finish_reason":"stop"}]}),
        ))
    } else {
        Json(json!({
            "choices": [{
                "message": { "role": "assistant", "content": "  你好，作者  " },
                "finish_reason": "stop"
            }]
        }))
        .into_response()
    }
}

fn sse(body: String) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn start_app(model: &str, upstream_base: &str) -> AppFixture {
    let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "novel-ai-api-endpoint-{}-{nanos}-{unique}",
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
        "INSERT INTO projects (id, user_id, name, created_at, updated_at) VALUES ('p1', ?, '测试书', 1, 1)",
    )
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
         VALUES (?, '{}', ?, 1, 1)",
    )
    .bind(&user_id)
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

async fn post_raw(url: &str, body: &str) -> (StatusCode, String) {
    let response = reqwest::Client::new()
        .post(url)
        .header("content-type", "application/json")
        .body(Bytes::from(body.to_string()))
        .send()
        .await
        .unwrap();
    (response.status(), response.text().await.unwrap())
}

fn parse_frames(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .collect()
}

#[tokio::test]
async fn chat_simple_structured_and_error_paths() {
    let upstream = start_mock_upstream().await;

    let app = start_app("success", &upstream).await;
    let (status, headers, text) =
        post_json(&format!("{}/api/ai/chat", app.base_url), json!({"simple": true, "userMessage": "你好"}))
            .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["response"], "你好，作者");
    assert!(headers.contains_key("x-ratelimit-limit"));
    app.cleanup().await;

    let app = start_app("structured", &upstream).await;
    let (status, _, text) =
        post_json(&format!("{}/api/ai/chat", app.base_url), json!({"userMessage": "聊聊"}))
            .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["data"]["response"], "答复");
    assert_eq!(value["data"]["questions"], json!(["问"]));
    assert_eq!(value["data"]["suggestions"], json!([]));
    assert_eq!(
        value["data"]["contextualAwareness"]["plotProgression"],
        "推进"
    );
    assert_eq!(
        value["data"]["contextualAwareness"]["themeExploration"],
        ""
    );
    app.cleanup().await;

    // 上游 500 → 与 TS 路由一致：500 INTERNAL_ERROR。
    let app = start_app("error", &upstream).await;
    let (status, _, text) =
        post_json(&format!("{}/api/ai/chat", app.base_url), json!({"simple": true, "userMessage": "你好"}))
            .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["error"]["code"], "INTERNAL_ERROR");
    assert!(value["error"]["message"].as_str().unwrap().contains("500"));

    // zod refine：未知 phase 且 userMessage 为空 → 400。
    let (status, text) = post_raw(
        &format!("{}/api/ai/chat", app.base_url),
        r#"{"phase":"未知"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    app.cleanup().await;
}

#[tokio::test]
async fn chat_stream_success_and_error_frames() {
    let upstream = start_mock_upstream().await;

    let app = start_app("success", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/chat-stream", app.base_url),
        json!({"userMessage": "你好"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert_eq!(frames[0]["agent"]["id"], "chat");
    assert_eq!(frames[0]["agent"]["mode"], "chat");
    let chunks = frames
        .iter()
        .filter_map(|frame| frame.get("chunk").and_then(Value::as_str))
        .collect::<String>();
    assert_eq!(chunks, "你好，作者");
    assert!(frames
        .iter()
        .any(|frame| frame.get("thinking").and_then(Value::as_str) == Some("想")));
    assert_eq!(frames.last().unwrap()["done"], true);
    app.cleanup().await;

    let app = start_app("error", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/chat-stream", app.base_url),
        json!({"userMessage": "你好"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert!(frames.iter().any(|frame| frame["error"] == true));
    assert!(frames
        .iter()
        .any(|frame| frame["message"] == "流式对话失败"));
    app.cleanup().await;
}

#[tokio::test]
async fn chat_stream_tool_loop_emits_call_and_result() {
    let upstream = start_mock_upstream().await;
    let app = start_app("tool", &upstream).await;

    let (status, _, text) = post_json(
        &format!("{}/api/ai/chat-stream", app.base_url),
        json!({
            "userMessage": "看看有哪些章节",
            "enableTools": true,
            "projectId": "p1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert_eq!(frames[0]["agent"]["mode"], "tools");

    let call = frames
        .iter()
        .find(|frame| frame.get("tool_call").is_some())
        .expect("tool_call frame");
    assert_eq!(call["tool_call"]["id"], "call_1");
    assert_eq!(call["tool_call"]["name"], "list_chapters");

    let result = frames
        .iter()
        .find(|frame| frame.get("tool_result").is_some())
        .expect("tool_result frame");
    assert_eq!(result["tool_result"]["id"], "call_1");
    assert_eq!(result["tool_result"]["success"], true);
    assert!(
        result["tool_result"]["result"]
            .as_str()
            .unwrap()
            .contains("暂无章节"),
        "{result}"
    );

    let chunks = frames
        .iter()
        .filter_map(|frame| frame.get("chunk").and_then(Value::as_str))
        .collect::<String>();
    assert_eq!(chunks, "工具已完成");
    assert_eq!(frames.last().unwrap()["done"], true);

    app.cleanup().await;
}

#[tokio::test]
async fn chat_stream_tool_and_agent_upstream_errors_emit_error_frame() {
    let upstream = start_mock_upstream().await;

    for (flag, expected_mode) in [("enableTools", "tools"), ("enableAgent", "agent")] {
        let app = start_app("error", &upstream).await;
        let mut body = json!({
            "userMessage": "你好",
            "projectId": "p1"
        });
        body[flag] = json!(true);

        let (status, _, text) = post_json(
            &format!("{}/api/ai/chat-stream", app.base_url),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let frames = parse_frames(&text);
        assert_eq!(frames[0]["agent"]["mode"], expected_mode, "{text}");
        assert!(
            frames.iter().any(|frame| frame["error"] == true),
            "mode={expected_mode} 应发送 error 帧: {text}"
        );
        assert!(
            frames.last().unwrap().get("done").is_none(),
            "mode={expected_mode} 失败时不应发送 done: {text}"
        );
        app.cleanup().await;
    }
}

#[tokio::test]
async fn chat_stream_agent_mode_takes_priority_and_runs_tools() {
    let upstream = start_mock_upstream().await;
    let app = start_app("tool", &upstream).await;

    // enableAgent 优先级高于 enableTools；首帧 mode 必须是 agent。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/chat-stream", app.base_url),
        json!({
            "userMessage": "看看有哪些章节",
            "enableAgent": true,
            "enableTools": true,
            "projectId": "p1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert_eq!(frames[0]["agent"]["mode"], "agent");

    let call = frames
        .iter()
        .find(|frame| frame.get("tool_call").is_some())
        .expect("tool_call frame");
    assert_eq!(call["tool_call"]["name"], "list_chapters");

    let result = frames
        .iter()
        .find(|frame| frame.get("tool_result").is_some())
        .expect("tool_result frame");
    assert_eq!(result["tool_result"]["success"], true);
    // Agent 的 list_chapters 使用 SDK 格式（不再区分“暂无章节”）。
    assert!(
        result["tool_result"]["result"]
            .as_str()
            .unwrap()
            .contains("共 0 章："),
        "{result}"
    );

    let chunks = frames
        .iter()
        .filter_map(|frame| frame.get("chunk").and_then(Value::as_str))
        .collect::<String>();
    assert_eq!(chunks, "工具已完成");
    assert_eq!(frames.last().unwrap()["done"], true);

    app.cleanup().await;
}

#[tokio::test]
async fn agent_mode_read_chapter_uses_sdk_format() {
    let upstream = start_mock_upstream().await;
    let app = start_app("tool-read", &upstream).await;

    let pool = app.db.project_pool("p1").await.unwrap();
    sqlx::query(
        "INSERT INTO chapters (id, project_id, title, content, \"order\", created_at, updated_at) \
         VALUES ('c1', 'p1', '第一章', '你好世界', 1, 1, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let (status, _, text) = post_json(
        &format!("{}/api/ai/chat-stream", app.base_url),
        json!({
            "userMessage": "读第一章",
            "enableAgent": true,
            "projectId": "p1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let frames = parse_frames(&text);
    assert_eq!(frames[0]["agent"]["mode"], "agent");

    let call = frames
        .iter()
        .find(|frame| frame.get("tool_call").is_some())
        .expect("tool_call frame");
    assert_eq!(call["tool_call"]["name"], "read_chapter");

    let result = frames
        .iter()
        .find(|frame| frame.get("tool_result").is_some())
        .expect("tool_result frame");
    let text = result["tool_result"]["result"].as_str().unwrap();
    assert!(text.contains("【第一章】（第1章，4字）"), "{text}");
    assert!(text.contains("你好世界"), "{text}");

    app.cleanup().await;
}

#[tokio::test]
async fn ghost_success_failure_and_rate_headers() {
    let upstream = start_mock_upstream().await;

    let app = start_app("ghost", &upstream).await;
    let (status, headers, text) =
        post_json(&format!("{}/api/ai/ghost", app.base_url), json!({"beforeText": "他推开门，", "maxChars": 12}))
            .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["ghost"], "他停下脚步。");
    assert!(headers.contains_key("x-ratelimit-limit"));
    app.cleanup().await;

    let app = start_app("error", &upstream).await;
    let (status, _, text) =
        post_json(&format!("{}/api/ai/ghost", app.base_url), json!({"beforeText": "他推开门，"}))
            .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["ghost"], "");
    app.cleanup().await;
}

#[tokio::test]
async fn analysis_endpoints_success_and_style_degrade() {
    let upstream = start_mock_upstream().await;

    // check-consistency
    let app = start_app("consistency", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/check-consistency", app.base_url),
        json!({ "projectName": "测试书" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["overallConsistencyScore"], 0.8);
    assert_eq!(value["data"]["inconsistencies"][0]["severity"], "high");
    app.cleanup().await;

    // analyze-style（完整版）：部分字段 + 其余默认值
    let app = start_app("style", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/analyze-style", app.base_url),
        json!({ "referenceText": "雪落无声。" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["style"]["sentenceStructure"]["averageLength"], 18);
    assert_eq!(value["data"]["style"]["vocabulary"]["formalityLevel"], "neutral");
    assert_eq!(value["data"]["styleSignature"], "冷峻");

    // analyze-style（simplified）
    let (status, _, text) = post_json(
        &format!("{}/api/ai/analyze-style", app.base_url),
        json!({ "referenceText": "雪落无声。", "simple": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["sentenceLength"]["average"], 17);
    assert_eq!(value["data"]["perspective"]["person"], "第三人称有限");
    app.cleanup().await;

    // 上游返回非 JSON → analyze-style 降级 200（而不是 500）
    let app = start_app("success", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/analyze-style", app.base_url),
        json!({ "referenceText": "雪落无声。" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], false);
    assert_eq!(value["degraded"], true);
    assert!(value["reason"].as_str().unwrap().contains("JSON"));

    // zod 等价校验：空参考文本 → 400
    let (status, text) = post_raw(
        &format!("{}/api/ai/analyze-style", app.base_url),
        r#"{"referenceText":""}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    app.cleanup().await;
}

#[tokio::test]
async fn timeline_and_gateway_quick_phrases() {
    let upstream = start_mock_upstream().await;

    let app = start_app("timeline", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/analyze-timeline", app.base_url),
        json!({
            "events": [{
                "id": "e1",
                "title": "开局",
                "type": "event",
                "order": 0,
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["data"]["summary"], "因果清晰");
    assert_eq!(value["data"]["nodes"][0]["title"], "开局");

    // zod 等价校验：负 order → 400
    let (status, text) = post_raw(
        &format!("{}/api/ai/analyze-timeline", app.base_url),
        r#"{"events":[{"id":"e","title":"t","type":"event","order":-1}]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    app.cleanup().await;

    // gateway: quick-phrases
    let app = start_app("quick-phrases", &upstream).await;
    let (status, _, text) = post_json(
        &format!("{}/api/ai/gateway", app.base_url),
        json!({
            "feature": "quick-phrases",
            "payload": { "content": "林墨走入青云宗。" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["data"]["suggestions"], json!(["林墨", "青云宗"]));
    app.cleanup().await;
}

#[tokio::test]
async fn gateway_frozen_and_check_outline_db_path() {
    let upstream = start_mock_upstream().await;
    let app = start_app("quick-phrases", &upstream).await;

    // feature 冻结（"quick-phrases": false）→ 200 skipped feature_frozen，且不调用上游。
    sqlx::query("UPDATE user_settings SET ai_features = ?")
        .bind(r#"{"quick-phrases":false}"#)
        .execute(app.db.main_pool())
        .await
        .unwrap();
    let (status, _, text) = post_json(
        &format!("{}/api/ai/gateway", app.base_url),
        json!({ "feature": "quick-phrases", "payload": { "content": "x" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["skipped"], true);
    assert_eq!(value["reason"], "feature_frozen");

    // check-outline：空大纲 → false；插入节点后 → true（纯 DB，无 AI / 无限流）。
    let (status, _, text) = post_json(
        &format!("{}/api/ai/check-outline", app.base_url),
        json!({ "projectId": "p1" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["data"]["hasOutline"], false);

    let project_pool = app.db.project_pool("p1").await.unwrap();
    sqlx::query(
        "INSERT INTO outline_nodes (id, project_id, type, title, \"order\", created_at, updated_at) \
         VALUES ('n1', 'p1', 'chapter', '第一章', 0, 1, 1)",
    )
    .execute(&project_pool)
    .await
    .unwrap();

    let (status, _, text) = post_json(
        &format!("{}/api/ai/check-outline", app.base_url),
        json!({ "projectId": "p1" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["data"]["hasOutline"], true);

    // 缺少 projectId → 400（required=true）。
    let (status, text) = post_raw(&format!("{}/api/ai/check-outline", app.base_url), "{}").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    app.cleanup().await;
}

#[allow(dead_code)]
async fn wait_ready(url: &str) {
    for _ in 0..100 {
        if reqwest::get(url).await.is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

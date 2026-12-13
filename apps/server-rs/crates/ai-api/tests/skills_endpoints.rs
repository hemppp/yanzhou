//! `/api/ai/skills` 与技能库种子（sidecar 桥接）的端到端测试。
//!
//! 覆盖：
//!   - sidecar 可用时 `GET /api/ai/skills` 原样透传 `listSkillMetas()`；
//!   - `ensureSeeded()` 按 TS 语义把 `getAllSkills()` 种入 `skill_library`
//!     （公共 / builtin / ownerAgent 回退 writer）；
//!   - 插件声明的智能体（`targets`）参与 `ownerAgentName` 与 `listTargets` 计数；
//!   - sidecar 未配置 / 返回 5xx 时回退空数组，不伪造技能。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use novel_ai::{AiClient, AiConfig};
use novel_ai_api::{router as ai_router, AiApiState};
use novel_core::Config;
use novel_db::Db;
use serde_json::{json, Value};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

// ------------------------------------------------------------
// mock sidecar
// ------------------------------------------------------------

#[derive(Clone)]
struct SidecarState {
    payload: Value,
    fail: bool,
}

async fn sidecar_skills(State(state): State<SidecarState>) -> Response {
    if state.fail {
        return (StatusCode::INTERNAL_SERVER_ERROR, "sidecar boom").into_response();
    }
    Json(state.payload).into_response()
}

/// 返回 (base_url, task handle)。
async fn start_sidecar(payload: Value, fail: bool) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/internal/ai/skills", get(sidecar_skills))
        .with_state(SidecarState { payload, fail });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

/// 与 TS `listSkillMetas()` + `getAllSkills()` + `listSkillTargets()` 形状一致。
fn sidecar_payload() -> Value {
    json!({
        "skills": [
            {
                "id": "chapter-opening",
                "name": "章节开篇",
                "description": "开篇设计",
                "color": "#111111",
                "contextKeys": ["outline"],
                "source": "plugin"
            },
            {
                "id": "worldbuilding-advisor",
                "name": "势力顾问",
                "description": "核对势力设定",
                "color": "#222222",
                "contextKeys": [],
                "source": "plugin"
            },
            {
                "id": "supervisor-only",
                "name": "章节巡检",
                "description": "质量巡检",
                "color": "#333333",
                "contextKeys": [],
                "source": "plugin"
            }
        ],
        "defs": [
            {
                "id": "chapter-opening",
                "name": "章节开篇",
                "description": "开篇设计",
                "color": "#111111",
                "systemPrompt": "open prompt",
                "ownerAgent": "writer",
                "contextKeys": ["outline"],
                "source": "plugin"
            },
            {
                "id": "worldbuilding-advisor",
                "name": "势力顾问",
                "description": "核对势力设定",
                "color": "#222222",
                "systemPrompt": "world prompt",
                "ownerAgent": "world-architect",
                "contextKeys": [],
                "source": "plugin"
            },
            {
                "id": "supervisor-only",
                "name": "章节巡检",
                "description": "质量巡检",
                "color": "#333333",
                "systemPrompt": "supervisor prompt",
                "ownerAgent": "supervisor",
                "contextKeys": [],
                "source": "plugin"
            },
            {
                // 未声明 ownerAgent → ensureSeeded 回落 'writer'
                "id": "no-owner",
                "systemPrompt": "default owner prompt",
                "contextKeys": [],
                "source": "plugin"
            }
        ],
        "targets": [
            {
                "id": "chat",
                "name": "对话智能体",
                "kind": "assistant",
                "short": "我",
                "color": "#5B7CFA",
                "description": "对话本体",
                "group": "对话",
                "source": "core"
            },
            {
                "id": "writer",
                "name": "写作官",
                "kind": "agent",
                "short": "写",
                "color": "#0F6E56",
                "description": "落笔成文",
                "group": "写作流水线",
                "source": "core"
            },
            {
                "id": "world-architect",
                "name": "策划官",
                "kind": "agent",
                "short": "策",
                "color": "#7A6BA8",
                "description": "世界观、势力",
                "group": "写作流水线",
                "source": "core"
            },
            {
                "id": "supervisor",
                "name": "巡检官",
                "kind": "agent",
                "short": "巡",
                "color": "#123456",
                "description": "逐章巡检",
                "group": "写作流水线",
                "source": "plugin"
            }
        ]
    })
}

// ------------------------------------------------------------
// app fixture
// ------------------------------------------------------------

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

async fn start_app(plugin_host_url: Option<String>) -> AppFixture {
    let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "novel-ai-api-skills-{}-{nanos}-{unique}",
        std::process::id()
    ));
    let projects_dir = root.join("projects");
    std::fs::create_dir_all(&projects_dir).unwrap();
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/db/drizzle");
    let db = Db::open(&root.join("main.db"), &projects_dir, &migrations)
        .await
        .unwrap();
    db.ensure_local_user().await.unwrap();

    let config = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        db_path: root.join("main.db"),
        projects_dir: projects_dir.clone(),
        migrations_dir: migrations.clone(),
        plugins_root: root.join("plugins"),
        plugin_host_url,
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

async fn get_json(url: &str) -> (StatusCode, Value) {
    let response = reqwest::Client::new().get(url).send().await.unwrap();
    let status = response.status();
    let body = response.json::<Value>().await.unwrap();
    (status, body)
}

// ------------------------------------------------------------
// tests
// ------------------------------------------------------------

#[tokio::test]
async fn skills_proxied_from_sidecar() {
    let (sidecar_url, sidecar) = start_sidecar(sidecar_payload(), false).await;
    let app = start_app(Some(sidecar_url)).await;

    let (status, body) = get_json(&format!("{}/api/ai/skills", app.base_url)).await;
    assert_eq!(status, StatusCode::OK);

    let skills = body["skills"].as_array().expect("skills 数组");
    assert_eq!(skills.len(), 3);
    assert_eq!(skills[0]["id"], "chapter-opening");
    assert_eq!(skills[0]["name"], "章节开篇");
    assert_eq!(skills[0]["description"], "开篇设计");
    assert_eq!(skills[0]["color"], "#111111");
    assert_eq!(skills[0]["contextKeys"], json!(["outline"]));
    assert_eq!(skills[0]["source"], "plugin");
    // listSkillMetas() 不下发正文；不能把 systemPrompt 泄漏到该端点。
    assert!(skills[0].get("systemPrompt").is_none());
    assert!(skills[0].get("ownerAgent").is_none());

    sidecar.abort();
    app.cleanup().await;
}

#[tokio::test]
async fn library_seeds_sidecar_defs_and_resolves_plugin_targets() {
    let (sidecar_url, sidecar) = start_sidecar(sidecar_payload(), false).await;
    let app = start_app(Some(sidecar_url)).await;

    let (status, body) = get_json(&format!("{}/api/ai/skill-library", app.base_url)).await;
    assert_eq!(status, StatusCode::OK);

    let skills = body["data"]["skills"].as_array().expect("skills 数组");
    assert_eq!(skills.len(), 4);

    let by_id = |id: &str| {
        skills
            .iter()
            .find(|skill| skill["id"] == id)
            .unwrap_or_else(|| panic!("缺少技能 {id}"))
    };

    let opening = by_id("chapter-opening");
    assert_eq!(opening["name"], "章节开篇");
    assert_eq!(opening["iconKey"], "chapter-opening");
    assert_eq!(opening["category"], "agent");
    assert_eq!(opening["ownerAgent"], "writer");
    assert_eq!(opening["ownerAgentName"], "写作官");
    assert_eq!(opening["systemPrompt"], "open prompt");
    assert_eq!(opening["contextKeys"], json!(["outline"]));
    assert_eq!(opening["source"], "builtin");
    assert_eq!(opening["visibility"], "public");
    assert!(opening["createdAt"].as_i64().unwrap() > 0);

    // 插件声明的智能体也必须解析出展示名（否则会误判 orphan / 显示 raw id）。
    let supervisor = by_id("supervisor-only");
    assert_eq!(supervisor["ownerAgent"], "supervisor");
    assert_eq!(supervisor["ownerAgentName"], "巡检官");

    // 未声明 ownerAgent 的 def 回落 writer；缺省 name/description/color 走默认值。
    let no_owner = by_id("no-owner");
    assert_eq!(no_owner["name"], "no-owner");
    assert_eq!(no_owner["description"], "插件注册技能");
    assert_eq!(no_owner["color"], "#94a3b8");
    assert_eq!(no_owner["ownerAgent"], "writer");

    // 所有种入项都是公共技能，且没有 orphan（supervisor 已由 sidecar 声明）。
    assert!(skills.iter().all(|skill| skill["visibility"] == "public"));
    assert_eq!(body["data"]["orphans"], json!([]));

    // 二次访问不应重复种入。
    let (_, again) = get_json(&format!("{}/api/ai/skill-library", app.base_url)).await;
    assert_eq!(again["data"]["skills"].as_array().unwrap().len(), 4);

    sidecar.abort();
    app.cleanup().await;
}

#[tokio::test]
async fn target_counts_match_seeded_library() {
    let (sidecar_url, sidecar) = start_sidecar(sidecar_payload(), false).await;
    let app = start_app(Some(sidecar_url)).await;

    let (status, body) = get_json(&format!("{}/api/ai/skill-targets", app.base_url)).await;
    assert_eq!(status, StatusCode::OK);

    let targets = body["data"]["targets"].as_array().expect("targets 数组");
    // sidecar 的清单顺序被原样采用（含插件声明的 supervisor）。
    let ids: Vec<&str> = targets
        .iter()
        .map(|target| target["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["chat", "writer", "world-architect", "supervisor"]);

    let total_of = |id: &str| {
        targets
            .iter()
            .find(|target| target["id"] == id)
            .unwrap_or_else(|| panic!("缺少智能体 {id}"))["total"]
            .as_u64()
            .unwrap()
    };
    // writer: chapter-opening + no-owner（回落 writer）
    assert_eq!(total_of("writer"), 2);
    assert_eq!(total_of("world-architect"), 1);
    assert_eq!(total_of("supervisor"), 1);
    assert_eq!(total_of("chat"), 0);

    // 详情端点同样能看到插件智能体名下的技能。
    let (status, detail) =
        get_json(&format!("{}/api/ai/skill-targets/supervisor", app.base_url)).await;
    assert_eq!(status, StatusCode::OK);
    let skills = detail["data"]["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0]["id"], "supervisor-only");
    assert_eq!(skills[0]["enabled"], false);
    assert_eq!(skills[0]["configured"], false);

    sidecar.abort();
    app.cleanup().await;
}

#[tokio::test]
async fn falls_back_to_empty_when_sidecar_not_configured() {
    let app = start_app(None).await;

    let (status, body) = get_json(&format!("{}/api/ai/skills", app.base_url)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "skills": [] }));

    let (_, library) = get_json(&format!("{}/api/ai/skill-library", app.base_url)).await;
    assert_eq!(library["data"]["skills"], json!([]));
    assert_eq!(library["data"]["orphans"], json!([]));

    // 回退到内置智能体清单（chat + 8 个 agent）。
    let (_, targets) = get_json(&format!("{}/api/ai/skill-targets", app.base_url)).await;
    assert_eq!(targets["data"]["targets"].as_array().unwrap().len(), 9);

    app.cleanup().await;
}

#[tokio::test]
async fn falls_back_to_empty_when_sidecar_errors() {
    let (sidecar_url, sidecar) = start_sidecar(json!({}), true).await;
    let app = start_app(Some(sidecar_url)).await;

    let (status, body) = get_json(&format!("{}/api/ai/skills", app.base_url)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "skills": [] }));

    let (_, library) = get_json(&format!("{}/api/ai/skill-library", app.base_url)).await;
    assert_eq!(library["data"]["skills"], json!([]));

    sidecar.abort();
    app.cleanup().await;
}

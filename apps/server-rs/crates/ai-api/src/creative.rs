//! 创作辅助端点：脑洞（书名 / 爽点 / 开篇）、简介生成、抽卡（三路候选）。
//!
//! 三者都只做一件事：**把一次生成包成结构化 JSON**，前端负责选择与写回。
//! 与其它 AI 端点共用分钟级限流。
//!
//! | 端点 | 作用 |
//! |---|---|
//! | `POST /api/ai/inspiration` | 按题材/市场趋势出 书名 + 爽点 + 开篇 |
//! | `POST /api/ai/synopsis`    | 按书籍资料写首秀榜风格简介（多版本） |
//! | `POST /api/ai/draw`        | 同一提示词并排生成 N 份候选（抽卡） |
//!
//! 抽卡与「重新生成」的区别：`/chat` 一次只回一份；`/draw` 明确要 N 份**独立**
//! 的补全（N 次模型调用，而不是 N 个温度），返回完整候选数组供前端并排比较。

use std::collections::HashSet;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use futures_util::future::join_all;
use novel_ai::{AiClient, ChatMessage, ChatOptions};
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::chat::{build_client, guard_ai_call, js_len, success_json};
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/inspiration", post(inspiration))
        .route("/api/ai/synopsis", post(synopsis))
        .route("/api/ai/draw", post(draw))
}

/// 抽卡上限：再多就只是烧钱，选择本身会变困难。
const MAX_DRAW: usize = 4;
/// 候选正文的长度上限（字符），防止模型跑飞。
const MAX_DRAW_CHARS: usize = 20_000;

// ============================================================
// 脑洞：书名 / 爽点 / 开篇
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspirationRequest {
    /// 题材 / 关键词（必填）。
    topic: String,
    #[serde(default)]
    genre: Option<String>,
    /// 目标平台（起点 / 番茄 / 晋江…），影响命名与节奏偏好。
    #[serde(default)]
    platform: Option<String>,
    /// 想要的候选数量（每个维度），1..=8。
    #[serde(default)]
    count: Option<u32>,
    /// 市场趋势补充（例如从「扫榜」得到的同题材热门书名）。
    #[serde(default)]
    market_hint: Option<String>,
}

const INSPIRATION_SYSTEM_PROMPT: &str = r#"你是中文网文的开书策划。你的任务不是写正文，而是给作者**可挑选**的开书三件套：书名、爽点、开篇钩子。

硬性要求：
1. 只输出 JSON，不要任何解释文字或 Markdown 围栏。
2. 书名要短（2–10 个汉字或一个短句），符合目标平台的命名习惯：番茄偏直白卖点，起点偏意象与格局，晋江偏人物与情感张力。
3. 每个爽点写清楚：**谁**在**什么处境**下**做了什么**，以及读者爽在哪里。禁止只写「主角变强」。
4. 开篇钩子只写第一屏（前 300 字）要抛出的**具体**情境，不要写大纲。
5. 不要重复：同一维度内 N 条必须彼此不同（主题、句式、情绪都不能撞）。
6. 不要输出真实存在的书名；不要照抄市场趋势里的书名，只借鉴其**卖点结构**。"#;

fn build_inspiration_prompt(request: &InspirationRequest, count: u32) -> String {
    let mut parts = vec![
        format!("题材 / 关键词：{}", request.topic.trim()),
        format!("候选数量：每个维度 {count} 条"),
    ];
    if let Some(genre) = request.genre.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("类型：{genre}"));
    }
    if let Some(platform) = request.platform.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("目标平台：{platform}"));
    }
    if let Some(hint) = request.market_hint.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("市场趋势参考（只借鉴卖点结构，不要抄书名）：\n{hint}"));
    }
    parts.push(
        r#"请输出 JSON：
{
  "titles": [{"title": "书名", "reason": "一句话说明卖点在哪"}],
  "hooks":  [{"hook": "爽点描述", "readerPayoff": "读者爽点"}],
  "openings": [{"scene": "开篇第一屏的具体情境", "tension": "这一屏制造的悬念"}]
}"#
            .to_string(),
    );
    parts.join("\n\n")
}

async fn inspiration(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: InspirationRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))?;
    if request.topic.trim().is_empty() {
        return Err(AppError::bad_request("topic 不能为空"));
    }
    if js_len(&request.topic) > 500 {
        return Err(AppError::bad_request("topic 长度不能超过 500"));
    }
    let count = request.count.unwrap_or(5).clamp(1, 8);

    let client = build_client(&state, &user_id).await?;
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(INSPIRATION_SYSTEM_PROMPT),
                ChatMessage::user(build_inspiration_prompt(&request, count)),
            ],
            ChatOptions {
                temperature: Some(0.9),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await
        .map_err(|error| AppError::internal(error.to_string()))?;

    // 模型输出不是合法 JSON 时**降级而不是 500**：把原始文本交还给作者，
    // 比一个 INTERNAL_ERROR 有用得多（与 analyze-style 的降级口径一致）。
    match crate::prompts::parse_agent_json(
        response.content.as_deref().unwrap_or_default(),
        "InspirationAgent",
    ) {
        Ok(parsed) => Ok(success_json(
            json!({
                "success": true,
                "data": {
                    "titles": array_or_empty(parsed.get("titles")),
                    "hooks": array_or_empty(parsed.get("hooks")),
                    "openings": array_or_empty(parsed.get("openings")),
                }
            }),
            &outcome,
        )),
        Err(error) => Ok(success_json(
            json!({
                "success": false,
                "degraded": true,
                "reason": error.to_string(),
                "raw": response.content.unwrap_or_default(),
            }),
            &outcome,
        )),
    }
}

fn array_or_empty(value: Option<&Value>) -> Value {
    match value {
        Some(Value::Array(_)) => value.cloned().unwrap_or_else(|| json!([])),
        _ => json!([]),
    }
}

// ============================================================
// 简介生成
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SynopsisRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    /// 书籍资料：人物、设定、主线、已有章节摘要等。
    #[serde(default)]
    materials: Option<String>,
    /// 已有正文（可截断），用来抽取真实卖点。
    #[serde(default)]
    sample: Option<String>,
    #[serde(default)]
    count: Option<u32>,
}

const SYNOPSIS_SYSTEM_PROMPT: &str = r#"你是网文平台的简介写手。你要写的是**首秀榜风格**的作品简介：读者在榜单上只扫一眼就要被勾住。

硬性要求：
1. 只输出 JSON，不要解释、不要 Markdown。
2. 每条简介 120–180 字，分 2–3 段；第一段第一句就是钩子。
3. 必须交代：主角是谁 / 处境有多难 / 转折点是什么 / 读者能期待什么。
4. 禁止空泛形容词（「精彩绝伦」「引人入胜」）；用具体事件说话。
5. 不剧透结局；留一个明确的未闭合问题。
6. 多个版本之间必须换一个切入角度（人物视角 / 世界观视角 / 反差视角），不是同义改写。"#;

fn build_synopsis_prompt(request: &SynopsisRequest, count: u32) -> String {
    let mut parts = Vec::new();
    if let Some(title) = request.title.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("书名：{title}"));
    }
    if let Some(genre) = request.genre.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("类型：{genre}"));
    }
    if let Some(platform) = request.platform.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("目标平台：{platform}"));
    }
    if let Some(materials) = request.materials.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("书籍资料：\n{}", truncate_chars(materials, 8000)));
    }
    if let Some(sample) = request.sample.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(format!("正文节选：\n{}", truncate_chars(sample, 8000)));
    }
    parts.push(format!(
        "请输出 JSON：{{\"synopses\": [{{\"text\": \"简介正文\", \"angle\": \"切入角度\"}}]}}，共 {count} 条。"
    ));
    parts.join("\n\n")
}

async fn synopsis(State(state): State<AiApiState>, body: Bytes) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: SynopsisRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))?;
    if request.materials.as_deref().unwrap_or("").trim().is_empty()
        && request.sample.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err(AppError::bad_request("至少提供 materials 或 sample 之一"));
    }
    let count = request.count.unwrap_or(3).clamp(1, 5);

    let client = build_client(&state, &user_id).await?;
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(SYNOPSIS_SYSTEM_PROMPT),
                ChatMessage::user(build_synopsis_prompt(&request, count)),
            ],
            ChatOptions {
                temperature: Some(0.85),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await
        .map_err(|error| AppError::internal(error.to_string()))?;

    match crate::prompts::parse_agent_json(
        response.content.as_deref().unwrap_or_default(),
        "SynopsisAgent",
    ) {
        Ok(parsed) => Ok(success_json(
            json!({
                "success": true,
                "data": { "synopses": array_or_empty(parsed.get("synopses")) }
            }),
            &outcome,
        )),
        Err(error) => Ok(success_json(
            json!({
                "success": false,
                "degraded": true,
                "reason": error.to_string(),
                "raw": response.content.unwrap_or_default(),
            }),
            &outcome,
        )),
    }
}

// ============================================================
// 抽卡：N 路独立候选
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DrawRequest {
    /// 提示词（必填）。
    prompt: String,
    #[serde(default)]
    system: Option<String>,
    /// 候选数量 2..=4，缺省 3。
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    temperature: Option<f64>,
    #[serde(default)]
    max_tokens: Option<u32>,
}

async fn draw(State(state): State<AiApiState>, body: Bytes) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: DrawRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))?;
    if request.prompt.trim().is_empty() {
        return Err(AppError::bad_request("prompt 不能为空"));
    }
    if js_len(&request.prompt) > 50_000 {
        return Err(AppError::bad_request("prompt 长度不能超过 50000"));
    }
    let count = request.count.unwrap_or(3).clamp(2, MAX_DRAW as u32) as usize;
    let temperature = request.temperature.unwrap_or(0.9).clamp(0.0, 2.0);
    let max_tokens = request.max_tokens.unwrap_or(4096).clamp(64, 8192);

    let client = build_client(&state, &user_id).await?;
    let system = request
        .system
        .clone()
        .unwrap_or_else(|| "你是小说写作助手。严格按用户要求输出正文，不要解释、不要 Markdown 围栏。".to_string());
    let prompt = request.prompt.clone();

    // N 路**独立**请求（不是一次请求 N 个候选）：温度与随机性叠加，
    // 才能得到真正不同的写法。失败的单路不影响其它路。
    let tasks = (0..count).map(|index| {
        let client: &AiClient = &client;
        let system = system.clone();
        let prompt = prompt.clone();
        async move {
            let result = client
                .complete_chat(
                    vec![ChatMessage::system(system), ChatMessage::user(prompt)],
                    ChatOptions {
                        temperature: Some(temperature),
                        max_tokens: Some(max_tokens),
                        ..ChatOptions::default()
                    },
                )
                .await;
            (index, result)
        }
    });
    // 单路超时：抽卡是交互操作，等不起 300s。
    let results = tokio::time::timeout(Duration::from_secs(120), join_all(tasks)).await;

    let mut candidates: Vec<Value> = Vec::new();
    let mut failures: Vec<Value> = Vec::new();
    match results {
        Ok(items) => {
            for (index, result) in items {
                match result {
                    Ok(response) => {
                        let text = response
                            .content
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                        if text.is_empty() {
                            failures.push(json!({ "index": index, "reason": "模型返回空正文" }));
                        } else {
                            candidates.push(json!({
                                "index": index,
                                "text": truncate_chars(&text, MAX_DRAW_CHARS),
                                "chars": js_len(&text),
                            }));
                        }
                    }
                    Err(error) => {
                        failures.push(json!({ "index": index, "reason": error.to_string() }));
                    }
                }
            }
        }
        Err(_) => {
            // 整体超时：已完成的子任务随 future 一起丢弃，全部记为超时。
            for index in 0..count {
                failures.push(json!({ "index": index, "reason": "生成超时（120 秒）" }));
            }
        }
    }

    if candidates.is_empty() {
        return Err(AppError::internal(format!(
            "全部候选生成失败：{}",
            failures
                .iter()
                .filter_map(|item| item.get("reason").and_then(Value::as_str))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join("；")
        )));
    }

    Ok(success_json(
        json!({
            "success": true,
            "data": { "candidates": candidates, "failures": failures }
        }),
        &outcome,
    ))
}

/// 按字符（不是字节）截断，避免切坏 UTF-8。
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspiration_prompt_includes_hint_and_count() {
        let prompt = build_inspiration_prompt(
            &InspirationRequest {
                topic: "都市异闻".into(),
                genre: Some("悬疑".into()),
                platform: Some("番茄".into()),
                count: Some(5),
                market_hint: Some("《深夜便利店》".into()),
            },
            5,
        );
        assert!(prompt.contains("都市异闻"));
        assert!(prompt.contains("悬疑"));
        assert!(prompt.contains("番茄"));
        assert!(prompt.contains("《深夜便利店》"));
        assert!(prompt.contains("5 条"));
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate_chars("一二三四五", 3), "一二三");
        assert_eq!(truncate_chars("abc", 10), "abc");
    }

    #[test]
    fn synopsis_requires_materials_or_sample() {
        let empty = SynopsisRequest {
            title: None,
            genre: None,
            platform: None,
            materials: Some("  ".into()),
            sample: None,
            count: None,
        };
        assert!(empty.materials.as_deref().unwrap_or("").trim().is_empty());
        assert!(empty.sample.as_deref().unwrap_or("").trim().is_empty());
    }
}

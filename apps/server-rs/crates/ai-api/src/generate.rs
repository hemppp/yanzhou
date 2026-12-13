//! 生成类端点：角色设定 / 情节建议。
//!
//! 逐字移植自 `apps/server/src/modules/ai.ts`：
//!   - `POST /api/ai/generate-character`
//!   - `POST /api/ai/generate-plot`
//!
//! 两者共用相同链路：功能冻结 `plot` → 固定 prompt → temperature 0.8 /
//! maxTokens 8192 → 去 Markdown 围栏 → `JSON.parse(cleaned || '{}')`；
//! 解析失败时返回 `{ raw: <原始响应> }`。

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use novel_ai::{AiClient, ChatMessage, ChatOptions};
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::chat::{build_client, feature_frozen, guard_ai_call, success_json};
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/generate-character", post(generate_character))
        .route("/api/ai/generate-plot", post(generate_plot))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerateCharacterRequest {
    description: String,
    // zod `nullish()`：客户端会把未设置题材时的 null 原样 POST 过来。
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    context: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeneratePlotRequest {
    description: String,
    #[serde(default)]
    project_name: Option<String>,
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    characters_json: Option<String>,
    #[serde(default)]
    foreshadows_json: Option<String>,
    #[serde(default)]
    current_summary: Option<String>,
}

const CHARACTER_SYSTEM_PROMPT: &str =
    "你是一个专业的小说角色设计师。请根据用户的需求，创建一个详细的角色设定。只输出 JSON，不要其他文字。";

const CHARACTER_OUTPUT_FORMAT: &str = r#"{
  "name": "角色名",
  "aliases": ["别名"],
  "gender": "性别",
  "age": "年龄",
  "appearance": "外貌描述",
  "personality": "性格描述",
  "backstory": "背景故事",
  "desire": "核心欲望",
  "fear": "核心恐惧",
  "belief": "核心信念",
  "weakness": "致命弱点",
  "speechStyle": "说话风格/口头禅",
  "relations": [{"target": "关联角色名", "type": "关系类型", "description": "关系描述"}]
}"#;

const PLOT_SYSTEM_PROMPT: &str =
    "你是一个专业的小说情节设计师。请根据用户提供的上下文，生成有创意且合理的情节发展。只输出 JSON，不要其他文字。";

const PLOT_OUTPUT_FORMAT: &str = r#"{
  "title": "情节标题",
  "summary": "情节摘要（200字以内）",
  "stages": [
    {
      "name": "阶段名（如起因/发展/高潮/结局）",
      "description": "阶段描述",
      "characters": ["涉及角色"],
      "keyEvents": ["关键事件"],
      "foreshadowHints": ["伏笔暗示"]
    }
  ],
  "themes": ["相关主题"],
  "tone": "情感基调",
  "plotTwists": ["可能的转折"],
  "alternativeEndings": ["备选结局"]
}"#;

/// JS truthiness：`Some("")` 视为未提供。
fn truthy(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn build_character_user_prompt(request: &GenerateCharacterRequest) -> String {
    let genre = truthy(&request.genre)
        .map(|value| format!("体裁：{value}"))
        .unwrap_or_default();
    let context = truthy(&request.context)
        .map(|value| format!("故事背景：{value}"))
        .unwrap_or_default();
    format!(
        "请为以下需求生成角色设定：\n需求描述：{}\n{}\n{}\n\n请按以下 JSON 格式输出（只输出 JSON）：\n{CHARACTER_OUTPUT_FORMAT}",
        request.description, genre, context
    )
}

fn build_plot_user_prompt(request: &GeneratePlotRequest) -> String {
    let project_name = truthy(&request.project_name)
        .map(|value| format!("项目：{value}"))
        .unwrap_or_default();
    let genre = truthy(&request.genre)
        .map(|value| format!("体裁：{value}"))
        .unwrap_or_default();
    let characters = truthy(&request.characters_json)
        .map(|value| format!("角色列表：{value}"))
        .unwrap_or_default();
    let foreshadows = truthy(&request.foreshadows_json)
        .map(|value| format!("已铺设伏笔：{value}"))
        .unwrap_or_default();
    let summary = truthy(&request.current_summary)
        .map(|value| format!("当前剧情摘要：{value}"))
        .unwrap_or_default();
    format!(
        "请为以下上下文生成情节建议：\n需求描述：{}\n{}\n{}\n{}\n{}\n{}\n\n请按以下 JSON 格式输出情节建议（只输出 JSON）：\n{PLOT_OUTPUT_FORMAT}",
        request.description, project_name, genre, characters, foreshadows, summary
    )
}

/// 对应 TS 的 `response.replace(/```json?\n?/g, '').replace(/```/g, '').trim()`。
fn clean_json_fence(text: &str) -> String {
    text.replace("```json\n", "")
        .replace("```json", "")
        .replace("```jso", "")
        .replace("```", "")
        .trim()
        .to_string()
}

/// `JSON.parse(cleaned || '{}')`，失败时 `{ raw: <原始响应> }`。
fn parse_generated(cleaned: &str, raw: &str) -> Value {
    if cleaned.is_empty() {
        return json!({});
    }
    serde_json::from_str(cleaned).unwrap_or_else(|_| json!({ "raw": raw }))
}

async fn complete_generation(
    client: &AiClient,
    system: &str,
    user: String,
) -> AppResult<String> {
    let response = client
        .complete_chat(
            vec![
                ChatMessage::system(system),
                ChatMessage::user(user),
            ],
            ChatOptions {
                temperature: Some(0.8),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    Ok(response.content.unwrap_or_default())
}

async fn generate_character(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: GenerateCharacterRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))?;

    if feature_frozen(&state, &user_id, "plot").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let client = build_client(&state, &user_id).await?;
    let response = complete_generation(
        &client,
        CHARACTER_SYSTEM_PROMPT,
        build_character_user_prompt(&request),
    )
    .await
    .map_err(|error| AppError::internal(error.to_string()))?;

    let cleaned = clean_json_fence(&response);
    let data = parse_generated(&cleaned, &response);
    Ok(success_json(
        json!({ "success": true, "data": data }),
        &outcome,
    ))
}

async fn generate_plot(State(state): State<AiApiState>, body: Bytes) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: GeneratePlotRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))?;

    if feature_frozen(&state, &user_id, "plot").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let client = build_client(&state, &user_id).await?;
    let response = complete_generation(
        &client,
        PLOT_SYSTEM_PROMPT,
        build_plot_user_prompt(&request),
    )
    .await
    .map_err(|error| AppError::internal(error.to_string()))?;

    let cleaned = clean_json_fence(&response);
    let data = parse_generated(&cleaned, &response);
    Ok(success_json(
        json!({ "success": true, "data": data }),
        &outcome,
    ))
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn character(description: &str) -> GenerateCharacterRequest {
        GenerateCharacterRequest {
            description: description.to_string(),
            genre: None,
            context: None,
        }
    }

    #[test]
    fn character_prompt_keeps_blank_optional_lines() {
        let prompt = build_character_user_prompt(&character("少年剑客"));
        assert!(prompt.starts_with(
            "请为以下需求生成角色设定：\n需求描述：少年剑客\n\n\n\n请按以下 JSON 格式输出（只输出 JSON）：\n{"
        ));
        assert!(!prompt.contains("体裁："));
        assert!(!prompt.contains("故事背景："));
    }

    #[test]
    fn character_prompt_includes_genre_and_context() {
        let prompt = build_character_user_prompt(&GenerateCharacterRequest {
            description: "少年剑客".to_string(),
            genre: Some("玄幻".to_string()),
            context: Some("宗门林立".to_string()),
        });
        assert!(prompt.contains("体裁：玄幻\n故事背景：宗门林立"));
    }

    #[test]
    fn character_empty_genre_is_treated_as_missing() {
        let prompt = build_character_user_prompt(&GenerateCharacterRequest {
            description: "x".to_string(),
            genre: Some(String::new()),
            context: None,
        });
        assert!(!prompt.contains("体裁："));
    }

    #[test]
    fn plot_prompt_includes_all_context_lines() {
        let prompt = build_plot_user_prompt(&GeneratePlotRequest {
            description: "冲突升级".to_string(),
            project_name: Some("项目A".to_string()),
            genre: Some("仙侠".to_string()),
            characters_json: Some("[{\"name\":\"甲\"}]".to_string()),
            foreshadows_json: Some("[]".to_string()),
            current_summary: Some("开局".to_string()),
        });
        assert!(prompt.contains("项目：项目A\n体裁：仙侠\n角色列表："));
        assert!(prompt.contains("已铺设伏笔：[]\n当前剧情摘要：开局"));
        assert!(prompt.contains("\"stages\": ["));
    }

    #[test]
    fn fence_cleaning_matches_ts() {
        assert_eq!(
            clean_json_fence("```json\n{\"a\":1}\n```"),
            "{\"a\":1}"
        );
        assert_eq!(clean_json_fence("```JSON\n{\"a\":1}```"), "JSON\n{\"a\":1}");
        assert_eq!(clean_json_fence("  ```json{\"a\":1}```  "), "{\"a\":1}");
    }

    #[test]
    fn parse_generated_falls_back_to_raw() {
        assert_eq!(parse_generated("", "原始"), json!({}));
        assert_eq!(parse_generated("not json", "原始"), json!({ "raw": "原始" }));
        assert_eq!(parse_generated("{\"a\":1}", "原始"), json!({ "a": 1 }));
    }

    #[test]
    fn requests_require_description_but_allow_null_genre() {
        assert!(serde_json::from_value::<GenerateCharacterRequest>(json!({})).is_err());
        let request: GenerateCharacterRequest = serde_json::from_value(json!({
            "description": "d",
            "genre": null,
            "context": null,
        }))
        .unwrap();
        assert!(request.genre.is_none());
        assert!(request.context.is_none());

        assert!(serde_json::from_value::<GeneratePlotRequest>(json!({})).is_err());
        assert!(serde_json::from_value::<GeneratePlotRequest>(json!({
            "description": "d"
        }))
        .is_ok());
    }
}

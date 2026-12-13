//! `POST /api/ai/gateway` —— 统一 AI 功能入口。
//!
//! 逐字移植自 `apps/server/src/modules/ai.ts`（1428–1492 行）：
//!   - `feature` 仅允许 `chat / extract / consistency / style / quick-phrases`；
//!   - 用户功能开关关闭时返回 200 `{skipped:true, reason:"feature_frozen"}`；
//!   - Abort → 200 `{skipped:true, reason:"aborted"}`；
//!   - 其它错误 → 500 `{error:{code:"AI_AGENT_ERROR", message}}`（脱敏提示）。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use novel_ai::ChatOptions;
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::chat::{
    build_client, chat_result_from_parsed, feature_frozen, guard_ai_call, success_json,
};
use crate::prompts::ChatInput;
use crate::prompts_analysis::{
    run_consistency_check, run_extract, run_quick_phrase_extract, run_style_analysis,
    ConsistencyInput, ExtractInput, QuickPhraseInput, StyleInput,
};
use crate::rate_limit::apply_headers;
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new().route("/api/ai/gateway", post(gateway))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum GatewayFeature {
    Chat,
    Extract,
    Consistency,
    Style,
    QuickPhrases,
}

impl GatewayFeature {
    fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Extract => "extract",
            Self::Consistency => "consistency",
            Self::Style => "style",
            Self::QuickPhrases => "quick-phrases",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GatewayRequest {
    feature: GatewayFeature,
    #[serde(default)]
    payload: Option<Map<String, Value>>,
}

fn parse_payload<T: for<'de> Deserialize<'de> + Default>(payload: Value) -> T {
    // payload 在 TS 侧没有字段级校验；这里同样宽松：形状不符时退回默认值。
    serde_json::from_value(payload).unwrap_or_default()
}

async fn run_chat_agent(client: &novel_ai::AiClient, payload: Value) -> AppResult<Value> {
    let input: ChatInput = parse_payload(payload);
    let messages = crate::prompts::build_structured_messages(&input);
    let response = client
        .complete_chat(
            messages,
            ChatOptions {
                temperature: Some(0.7),
                max_tokens: Some(8192),
                ..ChatOptions::default()
            },
        )
        .await?;
    let text = response.content.unwrap_or_default().trim().to_string();
    let parsed = crate::prompts::parse_agent_json(&text, "ChatAgent")?;
    Ok(chat_result_from_parsed(&parsed))
}

async fn dispatch(
    state: &AiApiState,
    user_id: &str,
    feature: GatewayFeature,
    payload: Value,
) -> AppResult<Value> {
    let client = build_client(state, user_id).await?;
    match feature {
        GatewayFeature::Chat => run_chat_agent(&client, payload).await,
        GatewayFeature::Extract => {
            let input: ExtractInput = parse_payload(payload);
            run_extract(&client, &input).await
        }
        GatewayFeature::Consistency => {
            let input: ConsistencyInput = parse_payload(payload);
            run_consistency_check(&client, &input).await
        }
        GatewayFeature::Style => {
            let input: StyleInput = parse_payload(payload);
            run_style_analysis(&client, &input).await
        }
        GatewayFeature::QuickPhrases => {
            let input: QuickPhraseInput = parse_payload(payload);
            run_quick_phrase_extract(&client, &input).await
        }
    }
}

/// 对应 TS `isAbortError`：不同来源的取消错误统一识别。
fn is_abort_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("abort")
        || lower.contains("cancelled")
        || lower.contains("canceled")
        || message.contains("取消")
}

fn agent_error_response(outcome: &crate::rate_limit::LimitOutcome) -> Response {
    let mut response = (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({
            "error": {
                "code": "AI_AGENT_ERROR",
                "message": "AI 功能执行失败，请稍后重试",
            }
        })),
    )
        .into_response();
    apply_headers(&mut response, outcome);
    response
}

async fn gateway(State(state): State<AiApiState>, body: Bytes) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: GatewayRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))?;

    if feature_frozen(&state, &user_id, request.feature.as_str()).await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "feature_frozen" }),
            &outcome,
        ));
    }

    let payload = Value::Object(request.payload.unwrap_or_default());
    match dispatch(&state, &user_id, request.feature, payload).await {
        Ok(data) => Ok(success_json(
            json!({ "success": true, "data": data }),
            &outcome,
        )),
        Err(error) => {
            let message = error.to_string();
            if is_abort_message(&message) {
                return Ok(success_json(
                    json!({ "skipped": true, "reason": "aborted" }),
                    &outcome,
                ));
            }
            // safeInternal：完整错误只写日志，客户端收到脱敏提示。
            tracing::error!(
                feature = request.feature.as_str(),
                error = %message,
                "[AI Gateway] 功能执行失败"
            );
            Ok(agent_error_response(&outcome))
        }
    }
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_names_match_ts_enum() {
        assert_eq!(GatewayFeature::Chat.as_str(), "chat");
        assert_eq!(GatewayFeature::Extract.as_str(), "extract");
        assert_eq!(GatewayFeature::Consistency.as_str(), "consistency");
        assert_eq!(GatewayFeature::Style.as_str(), "style");
        assert_eq!(GatewayFeature::QuickPhrases.as_str(), "quick-phrases");
    }

    #[test]
    fn gateway_request_validates_feature_enum() {
        assert!(serde_json::from_value::<GatewayRequest>(json!({ "feature": "quick-phrases" })).is_ok());
        assert!(serde_json::from_value::<GatewayRequest>(json!({ "feature": "bogus" })).is_err());
        assert!(serde_json::from_value::<GatewayRequest>(json!({})).is_err());
    }

    #[test]
    fn payload_accepts_object_or_omitted() {
        let with_payload: GatewayRequest = serde_json::from_value(json!({
            "feature": "extract",
            "payload": { "text": "hi" }
        }))
        .unwrap();
        assert_eq!(with_payload.payload.unwrap()["text"], "hi");

        let without: GatewayRequest =
            serde_json::from_value(json!({ "feature": "extract" })).unwrap();
        assert!(without.payload.is_none());

        // 非对象 payload 在 zod 的 record 下同样会被拒绝。
        assert!(serde_json::from_value::<GatewayRequest>(json!({
            "feature": "extract",
            "payload": "not-an-object"
        }))
        .is_err());
    }

    #[test]
    fn abort_detection_matches_common_shapes() {
        assert!(is_abort_message("operation aborted"));
        assert!(is_abort_message("ABORT_ERR"));
        assert!(is_abort_message("请求已取消"));
        assert!(!is_abort_message("network error"));
    }

    #[test]
    fn payload_parse_is_lenient() {
        let input: ExtractInput = parse_payload(json!({ "text": 123 }));
        assert_eq!(input.text, "");
    }
}

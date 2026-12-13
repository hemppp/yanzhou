//! 分析类端点：大纲检查 / 一致性 / 风格 / 节奏 / 时间线。
//!
//! 逐字移植自 `apps/server/src/modules/ai.ts`：
//!   - `POST /api/ai/check-outline`（纯 DB，无 AI、无限流）
//!   - `POST /api/ai/check-consistency`
//!   - `POST /api/ai/analyze-style`（含 `simple=true` 的 simplified 分支）
//!   - `POST /api/ai/analyze-rhythm`
//!   - `POST /api/ai/analyze-timeline`

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::chat::{
    build_client, feature_frozen, guard_ai_call, js_len, resolve_authorized_project, success_json,
};
use crate::prompts_analysis::{
    run_consistency_check, run_rhythm_analysis, run_simplified_style_analysis,
    run_style_analysis, run_timeline_analysis, ConsistencyInput, RhythmInput, StyleInput,
    TimelineAnalysisInput, TimelineCharacterInput, TimelineEventInput,
};
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new()
        .route("/api/ai/check-outline", post(check_outline))
        .route("/api/ai/check-consistency", post(check_consistency))
        .route("/api/ai/analyze-style", post(analyze_style))
        .route("/api/ai/analyze-rhythm", post(analyze_rhythm))
        .route("/api/ai/analyze-timeline", post(analyze_timeline))
}

fn parse_request<T: for<'de> Deserialize<'de>>(body: &Bytes) -> AppResult<T> {
    serde_json::from_slice(body)
        .map_err(|error| AppError::bad_request(format!("请求体校验失败: {error}")))
}

fn check_max_length(value: &str, max: usize, field: &str) -> AppResult<()> {
    if js_len(value) > max {
        return Err(AppError::bad_request(format!(
            "{field} 长度不能超过 {max}"
        )));
    }
    Ok(())
}

// ============================================================
// POST /api/ai/check-outline
// ============================================================

async fn check_outline(
    State(state): State<AiApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Json<Value>> {
    // requireAuth：本地单用户始终存在。
    let _user_id = local_user_id(&state).await?;

    // TS: `await c.req.json().catch(() => ({}))` —— 非法 JSON 视为空对象。
    let value: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let body_project = match value.get("projectId") {
        Some(Value::String(value)) => Some(value.clone()),
        Some(Value::Null) | None => None,
        Some(_) => {
            return Err(AppError::bad_request("projectId 必须是字符串"));
        }
    };

    let project_id = resolve_authorized_project(
        &state,
        &headers,
        body_project.as_deref(),
        true,
    )
    .await?;

    // 对应 TS `initProjectDb(project.projectId)` + `checkOutlineExists`。
    let pool = state
        .db
        .project_pool(&project_id)
        .await
        .map_err(|_| AppError::internal("检查大纲失败"))?;
    let exists = sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM outline_nodes WHERE project_id = ? LIMIT 1",
    )
    .bind(&project_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| AppError::internal("检查大纲失败"))?;

    Ok(Json(json!({
        "success": true,
        "data": { "hasOutline": exists.is_some() },
    })))
}

// ============================================================
// POST /api/ai/check-consistency
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConsistencyRequest {
    project_name: String,
    #[serde(default)]
    characters_json: Option<String>,
    #[serde(default)]
    items_json: Option<String>,
    #[serde(default)]
    locations_json: Option<String>,
    #[serde(default)]
    events_json: Option<String>,
    #[serde(default)]
    foreshadows_json: Option<String>,
    #[serde(default)]
    timeline_json: Option<String>,
    #[serde(default)]
    outline_json: Option<String>,
    #[serde(default)]
    chapters_summary: Option<String>,
}

impl ConsistencyRequest {
    fn into_input(self) -> ConsistencyInput {
        ConsistencyInput {
            project_name: self.project_name,
            characters_json: self.characters_json,
            items_json: self.items_json,
            locations_json: self.locations_json,
            events_json: self.events_json,
            foreshadows_json: self.foreshadows_json,
            timeline_json: self.timeline_json,
            outline_json: self.outline_json,
            chapters_summary: self.chapters_summary,
        }
    }
}

async fn check_consistency(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<axum::response::Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: ConsistencyRequest = parse_request(&body)?;
    if feature_frozen(&state, &user_id, "consistency").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let client = build_client(&state, &user_id).await?;
    let data = run_consistency_check(&client, &request.into_input())
        .await
        .map_err(|error| AppError::internal(error.to_string()))?;
    Ok(success_json(
        json!({ "success": true, "data": data }),
        &outcome,
    ))
}

// ============================================================
// POST /api/ai/analyze-style
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StyleRequest {
    reference_text: String,
    #[serde(default)]
    simple: Option<bool>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    genre: Option<String>,
    #[serde(default)]
    era: Option<String>,
}

fn validate_style(request: &StyleRequest) -> AppResult<()> {
    if request.reference_text.is_empty() {
        return Err(AppError::bad_request("参考文本不能为空"));
    }
    check_max_length(&request.reference_text, 500_000, "referenceText")
}

async fn analyze_style(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<axum::response::Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: StyleRequest = parse_request(&body)?;
    validate_style(&request)?;

    if feature_frozen(&state, &user_id, "style").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let client = build_client(&state, &user_id).await?;

    let result = if request.simple == Some(true) {
        run_simplified_style_analysis(&client, &request.reference_text).await
    } else {
        run_style_analysis(
            &client,
            &StyleInput {
                reference_text: request.reference_text.clone(),
                source: request.source.clone(),
                author: request.author.clone(),
                genre: request.genre.clone(),
                era: request.era.clone(),
            },
        )
        .await
    };

    match result {
        Ok(data) => Ok(success_json(
            json!({ "success": true, "data": data }),
            &outcome,
        )),
        Err(error) => {
            // JSON 解析 / 超时 / 网络错误 —— 200 降级，前端回退本地启发式。
            let reason = error.to_string();
            let reason = if reason.is_empty() {
                "AI 风格分析暂时不可用，已降级处理".to_string()
            } else {
                reason
            };
            tracing::warn!(error = %reason, "[analyze-style] 分析失败，返回降级结果");
            Ok(success_json(
                json!({
                    "success": false,
                    "degraded": true,
                    "reason": reason,
                }),
                &outcome,
            ))
        }
    }
}

// ============================================================
// POST /api/ai/analyze-rhythm
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RhythmRequest {
    text: String,
    #[serde(default)]
    chapter_title: Option<String>,
}

async fn analyze_rhythm(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<axum::response::Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: RhythmRequest = parse_request(&body)?;
    if request.text.is_empty() {
        return Err(AppError::bad_request("章节文本不能为空"));
    }
    check_max_length(&request.text, 500_000, "text")?;

    if feature_frozen(&state, &user_id, "rhythm").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let client = build_client(&state, &user_id).await?;
    let data = run_rhythm_analysis(
        &client,
        &RhythmInput {
            text: request.text,
            chapter_title: request.chapter_title,
        },
    )
    .await
    .map_err(|error| AppError::internal(error.to_string()))?;
    Ok(success_json(
        json!({ "success": true, "data": data }),
        &outcome,
    ))
}

// ============================================================
// POST /api/ai/analyze-timeline
// ============================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimelineRequest {
    events: Vec<TimelineEventInput>,
    #[serde(default)]
    characters: Option<Vec<TimelineCharacterInput>>,
    #[serde(default)]
    project_name: Option<String>,
}

fn validate_timeline(request: &TimelineRequest) -> AppResult<()> {
    for event in &request.events {
        if let Some(chapter) = event.chapter {
            if chapter < 0 {
                return Err(AppError::bad_request("chapter 不能为负数"));
            }
        }
        if event.order < 0 {
            return Err(AppError::bad_request("order 不能为负数"));
        }
    }
    Ok(())
}

async fn analyze_timeline(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<axum::response::Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = match guard_ai_call(&user_id).await {
        Ok(outcome) => outcome,
        Err(response) => return Ok(response),
    };

    let request: TimelineRequest = parse_request(&body)?;
    validate_timeline(&request)?;

    if feature_frozen(&state, &user_id, "timeline").await {
        return Ok(success_json(
            json!({ "skipped": true, "reason": "功能已关闭" }),
            &outcome,
        ));
    }

    let client = build_client(&state, &user_id).await?;
    let data = run_timeline_analysis(
        &client,
        &TimelineAnalysisInput {
            events: request.events,
            characters: request.characters,
            project_name: request.project_name,
        },
    )
    .await
    .map_err(|error| AppError::internal(error.to_string()))?;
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

    #[test]
    fn style_validation_matches_zod_bounds() {
        let mut request = StyleRequest {
            reference_text: String::new(),
            simple: None,
            source: None,
            author: None,
            genre: None,
            era: None,
        };
        assert!(validate_style(&request).is_err());

        request.reference_text = "x".repeat(500_001);
        let error = validate_style(&request).unwrap_err();
        assert!(error.to_string().contains("500000"));

        request.reference_text = "文本".to_string();
        assert!(validate_style(&request).is_ok());
    }

    #[test]
    fn timeline_validation_rejects_negative_numbers() {
        let base = TimelineEventInput {
            id: "e".to_string(),
            title: "t".to_string(),
            description: None,
            chapter: None,
            event_type: crate::prompts_analysis::TimelineEventType::Event,
            character_ids: None,
            order: 0,
            color: None,
        };
        let ok = TimelineRequest {
            events: vec![base.clone()],
            characters: None,
            project_name: None,
        };
        assert!(validate_timeline(&ok).is_ok());

        let negative_order = TimelineRequest {
            events: vec![TimelineEventInput {
                order: -1,
                ..base.clone()
            }],
            characters: None,
            project_name: None,
        };
        assert!(validate_timeline(&negative_order).is_err());

        let negative_chapter = TimelineRequest {
            events: vec![TimelineEventInput {
                chapter: Some(-2),
                ..base
            }],
            characters: None,
            project_name: None,
        };
        assert!(validate_timeline(&negative_chapter).is_err());
    }

    #[test]
    fn consistency_request_requires_project_name() {
        assert!(serde_json::from_value::<ConsistencyRequest>(json!({})).is_err());
        assert!(serde_json::from_value::<ConsistencyRequest>(json!({
            "projectName": "p"
        }))
        .is_ok());
    }

    #[test]
    fn timeline_rejects_unknown_event_type() {
        let error = serde_json::from_value::<TimelineRequest>(json!({
            "events": [{ "id": "e", "title": "t", "type": "bogus", "order": 0 }]
        }));
        assert!(error.is_err());
    }
}

//! `POST /api/ai/ghost` —— 停笔预判（Ghost Text）。
//!
//! 逐字移植自：
//!   - `apps/server/src/ai/agents/ghost-agent.ts`（prompt / sanitizeGhost）
//!   - `apps/server/src/modules/ai.ts` 的 `/ghost` 路由
//!
//! 关键语义：
//!   - 40 次/分钟限流（比普通 AI 端点宽）；
//!   - 10 秒硬超时，任一失败都返回 200 + 空串（绝不打断写作）；
//!   - temperature=0.8、maxTokens=1024；
//!   - 输出清洗：取首行、去引导词/引号/Markdown/前置标点，截到 maxChars，
//!     并在第一个句末标点处截断。

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use novel_ai::{AiClient, ChatMessage, ChatOptions};
use novel_core::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;

use crate::rate_limit::{apply_headers, limited_body, GHOST_RATE_LIMITER};
use crate::{local_user_id, AiApiState};

pub(crate) fn router() -> Router<AiApiState> {
    Router::new().route("/api/ai/ghost", post(ghost))
}

const SYSTEM_PROMPT: &str = r#"你是小说写作的内联续写助手。作者停笔时，你要给出紧接着的一小段文字，像输入法候选一样短。

硬性要求：
1. 只输出续写文字本身。不要解释、不要引号、不要 Markdown、不要「续写：」之类的引导词。
2. 长度不超过给定上限（汉字计数），宁可更短；遇到句号、问号、叹号、换行就停。
3. 必须能直接接在「光标前文本」的末尾，读起来是一句话的自然延续。
4. 不要重复光标前最后一句的内容，不要复述已经发生的事。
5. 人物、称呼、世界观设定以【故事笔记】为准；**情节走向以【光标前文本】为准**。
6. **不要用【故事笔记】里的旧情节来接续**。如果光标前文本已经进入新场景、新时间（如「第二天清晨」），
   就按当前场景继续，不要倒回上一段发生过的事；故事笔记只用于保证人物与设定不出错。
7. 如果确实没有合适的续写，输出空字符串。"#;

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GhostRequest {
    before_text: String,
    #[serde(default)]
    after_text: Option<String>,
    #[serde(default)]
    story_note: Option<String>,
    #[serde(default)]
    project_name: Option<String>,
    #[serde(default)]
    chapter_title: Option<String>,
    #[serde(default)]
    max_chars: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct GhostInput {
    pub story_note: Option<String>,
    pub before_text: String,
    pub after_text: Option<String>,
    pub project_name: Option<String>,
    pub chapter_title: Option<String>,
    pub max_chars: Option<i64>,
}

/// 中文按字计（`Array.from(text).length`）。
pub fn count_chars(text: &str) -> usize {
    text.chars().count()
}

fn clamp_limit(raw: Option<i64>) -> usize {
    match raw {
        Some(value) => (value.clamp(8, 25)) as usize,
        None => 18,
    }
}

/// 构建 ghost 消息（逐字对应 TS `buildGhostMessages`）。
pub fn build_ghost_messages(input: &GhostInput) -> Vec<ChatMessage> {
    let limit = clamp_limit(input.max_chars);
    let mut parts: Vec<String> = Vec::new();
    if let Some(project_name) = input.project_name.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【书名】{project_name}"));
    }
    if let Some(chapter_title) = input.chapter_title.as_deref().filter(|v| !v.is_empty()) {
        parts.push(format!("【本章】{chapter_title}"));
    }
    if let Some(story_note) = input.story_note.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push(
            "【故事笔记（仅用于人物与设定一致性，不要据此续接旧情节）】".to_string(),
        );
        parts.push(story_note.trim().to_string());
    }
    let before_trimmed = input.before_text.trim();
    parts.push("【光标前文本（情节以它为准）】".to_string());
    parts.push(if before_trimmed.is_empty() {
        "（本章开头，尚无正文）".to_string()
    } else {
        before_trimmed.to_string()
    });
    if let Some(after_text) = input.after_text.as_deref().filter(|v| !v.trim().is_empty()) {
        parts.push("【光标后文本（不要与之重复）】".to_string());
        parts.push(after_text.trim().chars().take(300).collect());
    }
    parts.push(String::new());
    parts.push(format!("续写，最多 {limit} 个汉字。只输出续写文字。"));

    vec![
        ChatMessage::system(SYSTEM_PROMPT),
        ChatMessage::user(parts.join("\n")),
    ]
}

fn strip_wrapping_pair(text: &str, open: char, close: char) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > 1 && chars.first() == Some(&open) && chars.last() == Some(&close) {
        return chars[1..chars.len() - 1]
            .iter()
            .collect::<String>()
            .trim()
            .to_string();
    }
    text.to_string()
}

fn trim_leading_punctuation(text: &str) -> String {
    const PUNCT: &[char] = &[
        '，', '。', '、', '；', '：', '！', '？', ',', '.', ';', ':', '!', '?', '…', '—',
    ];
    text.trim_start_matches(|ch: char| ch.is_whitespace() || PUNCT.contains(&ch))
        .to_string()
}

/// 清洗模型输出（逐字对应 TS `sanitizeGhost`）。
pub fn sanitize_ghost(raw: &str, max_chars: Option<i64>) -> String {
    let limit = clamp_limit(max_chars);
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return String::new();
    }

    // 只取第一行非空内容。
    let first_line = text
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();
    text = first_line;

    // 去掉常见引导词。
    for prefix in ["续写", "接下来", "下一句", "接续"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            // TS 正则 `[:：]` 前不允许空白，这里保持同样严格。
            if let Some(rest) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('：')) {
                text = rest.trim_start().to_string();
            }
            break;
        }
    }

    // 去掉成对包裹的引号 / 书名号。
    for (open, close) in [('"', '"'), ('“', '”'), ('「', '」'), ('『', '』'), ('\'', '\'')] {
        text = strip_wrapping_pair(&text, open, close);
    }

    // 去掉 Markdown 强调符号。
    if let Some(rest) = text.strip_prefix("**") {
        text = rest.to_string();
    }
    if let Some(rest) = text.strip_suffix("**") {
        text = rest.to_string();
    }
    text = text
        .trim()
        .trim_matches(|ch: char| matches!(ch, '*' | '_' | '`'))
        .trim()
        .to_string();

    // 去掉开头标点：ghost 是接在光标后的续写。
    text = trim_leading_punctuation(&text).trim().to_string();
    if text.is_empty() {
        return String::new();
    }

    let mut chars: Vec<char> = text.chars().collect();
    if chars.len() > limit {
        chars.truncate(limit);
    }
    let text: String = chars.into_iter().collect();

    // 句末标点之后的部分丢弃（一句就够）。
    if let Some((index, ch)) = text
        .char_indices()
        .find(|(_, ch)| matches!(ch, '。' | '！' | '？' | '!' | '?' | '…'))
    {
        return text[..index + ch.len_utf8()].trim().to_string();
    }

    text.trim().to_string()
}

fn empty_ghost() -> Response {
    Json(json!({ "success": true, "data": { "ghost": "" } })).into_response()
}

fn success_ghost(ghost: &str, outcome: &crate::rate_limit::LimitOutcome) -> Response {
    let mut response =
        Json(json!({ "success": true, "data": { "ghost": ghost } })).into_response();
    apply_headers(&mut response, outcome);
    response
}

async fn ghost(
    State(state): State<AiApiState>,
    body: Bytes,
) -> AppResult<Response> {
    let user_id = local_user_id(&state).await?;
    let outcome = GHOST_RATE_LIMITER.check(&user_id);
    if let Some(retry_after) = outcome.retry_after_secs {
        let mut response = (StatusCode::TOO_MANY_REQUESTS, Json(limited_body(retry_after)))
            .into_response();
        apply_headers(&mut response, &outcome);
        return Ok(response);
    }

    let request: GhostRequest = serde_json::from_slice(&body)
        .map_err(|error| AppError::bad_request(format!("请求体必须是合法的 JSON: {error}")))?;

    // zod 校验（长度按 UTF-16 近似为字符数）。
    if count_chars(&request.before_text) > 2000 {
        return Err(AppError::bad_request("光标前文本过长"));
    }
    if request
        .after_text
        .as_deref()
        .map(count_chars)
        .unwrap_or(0)
        > 2000
    {
        return Err(AppError::bad_request("afterText 长度不能超过 2000"));
    }
    if request
        .story_note
        .as_deref()
        .map(count_chars)
        .unwrap_or(0)
        > 4000
    {
        return Err(AppError::bad_request("storyNote 长度不能超过 4000"));
    }
    if request
        .project_name
        .as_deref()
        .map(count_chars)
        .unwrap_or(0)
        > 200
    {
        return Err(AppError::bad_request("projectName 长度不能超过 200"));
    }
    if request
        .chapter_title
        .as_deref()
        .map(count_chars)
        .unwrap_or(0)
        > 200
    {
        return Err(AppError::bad_request("chapterTitle 长度不能超过 200"));
    }
    if let Some(max_chars) = request.max_chars {
        if !(8..=25).contains(&max_chars) {
            return Err(AppError::bad_request("maxChars 必须是 8 到 25 之间的整数"));
        }
    }

    let started_at = std::time::Instant::now();
    let input = GhostInput {
        story_note: request.story_note,
        before_text: request.before_text,
        after_text: request.after_text,
        project_name: request.project_name,
        chapter_title: request.chapter_title,
        max_chars: request.max_chars,
    };
    let limit = input.max_chars;

    // 预判是旁路能力：配置/网络/超时/SSRF 任何失败都静默降级为空串。
    let config = match crate::config::prepare_config(&state, &user_id).await {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(error, "[ghost] 预判失败（已静默）");
            return Ok(empty_ghost());
        }
    };
    if let Err(message) = crate::ssrf::assert_safe_outbound_url(&config.base_url) {
        tracing::warn!(error = %message, "[ghost] 预判失败（已静默）");
        return Ok(empty_ghost());
    }

    let messages = build_ghost_messages(&input);
    let client = AiClient::new(config);
    let options = ChatOptions {
        temperature: Some(0.8),
        max_tokens: Some(1024),
        ..ChatOptions::default()
    };

    let result = tokio::time::timeout(
        Duration::from_secs(10),
        client.complete_chat(messages, options),
    )
    .await;

    let raw = match result {
        Ok(Ok(response)) => response.content.unwrap_or_default(),
        Ok(Err(error)) => {
            tracing::warn!(error = %error, "[ghost] 预判失败（已静默）");
            return Ok(empty_ghost());
        }
        Err(_) => {
            tracing::warn!("[ghost] 预判超时（已静默）");
            return Ok(empty_ghost());
        }
    };

    let ghost = sanitize_ghost(&raw, limit);
    tracing::info!(
        elapsed_ms = started_at.elapsed().as_millis() as u64,
        raw_chars = count_chars(&raw),
        out_chars = count_chars(&ghost),
        "[ghost]"
    );
    Ok(success_ghost(&ghost, &outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_messages_matches_ts_shape() {
        let input = GhostInput {
            story_note: Some("  林砚是主角  ".to_string()),
            before_text: "他推开门，".to_string(),
            after_text: Some("屋里很暗。".to_string()),
            project_name: Some("边城".to_string()),
            chapter_title: Some("第一章".to_string()),
            max_chars: Some(12),
        };
        let messages = build_ghost_messages(&input);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].content_str(), SYSTEM_PROMPT);
        assert_eq!(
            messages[1].content_str(),
            "【书名】边城\n【本章】第一章\n【故事笔记（仅用于人物与设定一致性，不要据此续接旧情节）】\n林砚是主角\n【光标前文本（情节以它为准）】\n他推开门，\n【光标后文本（不要与之重复）】\n屋里很暗。\n\n续写，最多 12 个汉字。只输出续写文字。"
        );
    }

    #[test]
    fn empty_before_text_uses_placeholder() {
        let input = GhostInput {
            before_text: "   ".to_string(),
            ..GhostInput::default()
        };
        let messages = build_ghost_messages(&input);
        assert!(messages[1]
            .content_str()
            .contains("（本章开头，尚无正文）"));
        assert!(messages[1].content_str().contains("最多 18 个汉字"));
    }

    #[test]
    fn clamps_limit_to_8_25_with_default_18() {
        assert_eq!(clamp_limit(None), 18);
        assert_eq!(clamp_limit(Some(1)), 8);
        assert_eq!(clamp_limit(Some(99)), 25);
        assert_eq!(clamp_limit(Some(12)), 12);
    }

    #[test]
    fn sanitizes_quotes_prefix_and_trailing_sentence() {
        assert_eq!(sanitize_ghost("“他拐进小巷。”", Some(25)), "他拐进小巷。");
        // 只有起始引号、没有闭合引号时不剥离（与 TS 的成对判断一致）。
        assert_eq!(
            sanitize_ghost("“他拐进小巷。”后面还有", Some(25)),
            "“他拐进小巷。"
        );
        assert_eq!(sanitize_ghost("续写：他停下脚步", Some(25)), "他停下脚步");
        assert_eq!(sanitize_ghost("**缓缓抬头**", Some(25)), "缓缓抬头");
        assert_eq!(sanitize_ghost("，他笑了。再说", Some(25)), "他笑了。");
        assert_eq!(sanitize_ghost("第一行\n第二行", Some(25)), "第一行");
    }

    #[test]
    fn truncates_to_limit_and_empty_when_unusable() {
        assert_eq!(sanitize_ghost("一二三四五六七八九十", Some(8)), "一二三四五六七八");
        assert_eq!(sanitize_ghost("   ", Some(18)), "");
        assert_eq!(sanitize_ghost("……", Some(18)), "");
        assert_eq!(sanitize_ghost("\"\"", Some(18)), "");
    }

    #[test]
    fn count_chars_is_unicode_scalar_count() {
        assert_eq!(count_chars("你好abc"), 5);
    }
}

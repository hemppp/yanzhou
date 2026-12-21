//! AI 层核心库：OpenAI 兼容 Chat Completions 客户端。
//!
//! 本 crate 是 `apps/server/src/ai/**` 与 `apps/server/src/modules/ai.ts`
//! Rust 重写的**可复用核心**，本批次覆盖：
//!   - Provider 配置（env / `user_settings.ai_provider_config` JSON）
//!   - 消息与工具类型（OpenAI 协议形状）
//!   - 非流式 / 流式补全（手写 SSE）
//!   - 工具注册表 + 内置只读工具 trait
//!   - 多轮 tool-calling 循环骨架
//!   - 技能元数据与 `skill_library` 查询接口签名
//!
//! **不覆盖**：`ai.ts` 的 40+ 业务端点、34 个具体工具实现、各 agent 的 prompt
//! 与结构化解析、SDK（@openai/agents）适配、插件工具、技能执行器。
//! 这些留给后续批次，未实现处用 [`novel_core::AppError::Unavailable`] 或 TODO 标注。

pub mod agent;
pub mod message;
pub mod provider;
pub mod skills;
mod stream;
pub mod tools;

use std::time::Duration;

use futures_util::Stream;
use serde_json::{json, Value};

use novel_core::{AppError, AppResult};

pub use agent::{run_single_turn, run_tool_loop, AgentOptions, AgentOutcome};
pub use message::{
    accumulate_tool_call_deltas, ChatMessage, ChatOptions, ChatResponse, FunctionCall,
    FunctionDefinition, Message, Role, StreamEvent, ToolCall, ToolCallDelta, ToolChoice,
    ToolDefinition, ToolEntity, ToolEntityAction, ToolEntityType, ToolResult, ToolType,
};
pub use provider::{normalize_base_url, AiConfig, ProviderKind};
pub use skills::{
    belongs_to_agent, builtin_skill_targets, CatalogSkill, EnabledSkill, SkillCatalog,
    SkillCategory, SkillLibrary, SkillMeta, SkillSource, SkillTarget, SkillTargetKind,
    SkillTargetSource, SkillVisibility,
};
pub use tools::{
    RegisteredTool, ReadOnlyTool, ToolContext, ToolFuture, ToolHandlerFn, ToolRegistry,
    ENTITY_TOOL_NAMES, READ_TOOL_NAMES,
};

/// AI 客户端。保留原骨架的构造与 `complete` API，新增流式/工具/模型列表能力。
#[derive(Clone)]
pub struct AiClient {
    /// HTTP 客户端。流式请求与非流式请求共用。
    pub(crate) http: reqwest::Client,
    pub(crate) config: AiConfig,
}

/// 进程级共享 HTTP 客户端：复用连接池，避免每次对话都重新 DNS + TCP + TLS 握手。
///
/// 以前每个 `AiClient::new` 都新建一个 `reqwest::Client`，等于每条消息都重新
/// 建连；到远端模型的 TLS 握手本身就要 1–2 秒，直接叠在首字延迟上。
fn shared_http() -> reqwest::Client {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    HTTP.get_or_init(|| {
        // 300s：流式长回复可能远超原 120s；非流式通常几十秒内结束。
        reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
    .clone()
}

impl AiClient {
    pub fn new(config: AiConfig) -> Self {
        Self {
            http: shared_http(),
            config,
        }
    }

    pub fn config(&self) -> &AiConfig {
        &self.config
    }

    /// 运行中替换配置（配置保存后无需重建客户端）。
    pub fn set_config(&mut self, config: AiConfig) {
        self.config = config;
    }

    /// 校验 API Key。Ollama 不需要 Key。
    pub(crate) fn ensure_api_key(&self) -> AppResult<()> {
        if self.config.has_api_key() {
            Ok(())
        } else {
            Err(AppError::Unavailable(
                "未配置 AI API Key（请先在 AI 设置中配置服务商）".to_string(),
            ))
        }
    }

    /// 构造 Chat Completions 请求体。
    ///
    /// 采样参数为 `None` 时不发送该字段（保持既有行为）；显式参数优先于配置。
    pub(crate) fn build_body(
        &self,
        messages: &[ChatMessage],
        options: &ChatOptions,
        stream: bool,
    ) -> Value {
        let mut body = serde_json::Map::new();
        body.insert("model".to_string(), Value::String(self.config.model.clone()));
        body.insert(
            "messages".to_string(),
            serde_json::to_value(messages).unwrap_or_else(|_| json!([])),
        );

        if stream {
            body.insert("stream".to_string(), Value::Bool(true));
        }

        if let Some(value) = options.temperature.or(self.config.temperature) {
            body.insert("temperature".to_string(), json!(value));
        }
        if let Some(value) = options.max_tokens.or(self.config.max_tokens) {
            body.insert("max_tokens".to_string(), json!(value));
        }
        if let Some(value) = options.top_p.or(self.config.top_p) {
            body.insert("top_p".to_string(), json!(value));
        }
        if let Some(value) = options.frequency_penalty.or(self.config.frequency_penalty) {
            body.insert("frequency_penalty".to_string(), json!(value));
        }
        if let Some(value) = options.presence_penalty.or(self.config.presence_penalty) {
            body.insert("presence_penalty".to_string(), json!(value));
        }

        if !options.tools.is_empty() {
            body.insert(
                "tools".to_string(),
                serde_json::to_value(&options.tools).unwrap_or_else(|_| json!([])),
            );
            body.insert(
                "tool_choice".to_string(),
                serde_json::to_value(options.tool_choice.unwrap_or(ToolChoice::Auto))
                    .unwrap_or_else(|_| json!("auto")),
            );
        }

        Value::Object(body)
    }

    /// 非流式补全（保留原骨架 API）。
    pub async fn complete(&self, messages: Vec<Message>) -> AppResult<String> {
        let response = self.complete_chat(messages, ChatOptions::default()).await?;
        Ok(response.content.unwrap_or_default().trim().to_string())
    }

    /// 非流式补全，返回正文 + 工具调用 + finish_reason。
    pub async fn complete_chat(
        &self,
        messages: Vec<ChatMessage>,
        options: ChatOptions,
    ) -> AppResult<ChatResponse> {
        self.ensure_api_key()?;

        let body = self.build_body(&messages, &options, false);
        let value = self.post_chat(&body).await?;

        let message = value.pointer("/choices/0/message");
        let content = message
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let reasoning = message
            .and_then(|message| message.get("reasoning_content"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let tool_calls = parse_tool_calls(message.and_then(|message| message.get("tool_calls")));
        let finish_reason = value
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            .map(ToString::to_string);

        // 推理模型预算饥饿保护（对应 TS 非流式路径）：
        // finish_reason=length 且正文为空时显式失败，避免上层拿到空串后
        // 解析成占位默认值却仍以为成功（「假绿」）。
        let empty_content = content
            .as_deref()
            .map(str::trim)
            .map(str::is_empty)
            .unwrap_or(true);
        if empty_content && finish_reason.as_deref() == Some("length") && tool_calls.is_empty() {
            return Err(AppError::Unavailable(format!(
                "AI 返回被截断：max_tokens={} 不足以容纳思维链与正文（finish_reason=length，内容为空）。请提高 max_tokens 或改用流式接口。",
                options
                    .max_tokens
                    .or(self.config.max_tokens)
                    .unwrap_or(8192)
            )));
        }

        Ok(ChatResponse {
            content,
            reasoning,
            tool_calls,
            finish_reason,
        })
    }

    /// 流式补全（无工具）。返回事件流。
    ///
    /// 事件：正文/思维链增量、tool_calls 增量、finish_reason、结束标记。
    /// HTTP 错误会作为流中的 `Err` 事件发出（保持返回类型一致）。
    pub fn complete_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
    ) -> impl Stream<Item = AppResult<StreamEvent>> + Send + 'static {
        let options = ChatOptions {
            tool_choice: if tools.is_empty() {
                None
            } else {
                Some(ToolChoice::Auto)
            },
            tools,
            ..ChatOptions::default()
        };
        self.complete_stream_with_options(messages, options)
    }

    /// 流式补全（完整参数）。
    ///
    /// 内部起一个 tokio 任务读取 SSE，事件通过有界 channel 交给调用方；
    /// 调用方丢弃流时任务会在下一次发送失败后自然结束。
    pub fn complete_stream_with_options(
        &self,
        messages: Vec<ChatMessage>,
        options: ChatOptions,
    ) -> impl Stream<Item = AppResult<StreamEvent>> + Send + 'static {
        let (tx, rx) = tokio::sync::mpsc::channel::<AppResult<StreamEvent>>(64);
        let client = self.clone();
        tokio::spawn(async move {
            if let Err(err) =
                stream::stream_completion(&client, messages, options, tx.clone()).await
            {
                let _ = tx.send(Err(err)).await;
            }
        });

        futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        })
    }

    /// GET `{base_url}/models`，兼容 OpenAI / 中转站 / Ollama 的多种返回形状。
    ///
    /// 对应 TS `GET /api/ai/models` 的探测逻辑（不含路由/鉴权/DNS 守卫）。
    pub async fn list_models(&self) -> AppResult<Vec<String>> {
        let mut request = self.http.get(self.config.models_url());
        if self.config.uses_bearer_auth() {
            request = request.bearer_auth(&self.config.api_key);
        }
        let response = request
            .send()
            .await
            .map_err(|err| AppError::Unavailable(format!("AI /models 请求失败: {err}")))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|err| AppError::Unavailable(format!("AI /models 读取失败: {err}")))?;
        if !status.is_success() {
            return Err(AppError::Unavailable(format!(
                "AI 服务返回 {status}: {}",
                truncate(&text, 500)
            )));
        }

        let value: Value = serde_json::from_str(&text)
            .map_err(|err| AppError::Unavailable(format!("AI /models 解析失败: {err}")))?;
        let items = value
            .as_array()
            .or_else(|| value.get("data").and_then(Value::as_array))
            .or_else(|| value.get("models").and_then(Value::as_array));

        let mut models = Vec::new();
        for item in items.into_iter().flatten() {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| item.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|name| !name.is_empty());
            if let Some(id) = id {
                models.push(id.to_string());
            }
        }
        Ok(models)
    }

    /// 发送非流式请求并解析 JSON。
    async fn post_chat(&self, body: &Value) -> AppResult<Value> {
        let mut request = self
            .http
            .post(self.config.chat_completions_url())
            .json(body);
        if self.config.uses_bearer_auth() {
            request = request.bearer_auth(&self.config.api_key);
        }

        let response = request
            .send()
            .await
            .map_err(|err| AppError::Unavailable(format!("AI 请求失败: {err}")))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|err| AppError::Unavailable(format!("AI 响应读取失败: {err}")))?;

        if !status.is_success() {
            return Err(AppError::Unavailable(format!(
                "AI 服务返回 {status}: {}",
                truncate(&text, 500)
            )));
        }

        parse_chat_json(&text)
    }
}

/// 解析非流式响应。
///
/// 兼容中转站对非流式请求返回 SSE 的情况（响应以 `data:` 开头），
/// 对应 TS `parseSSEAsJson`。
fn parse_chat_json(text: &str) -> AppResult<Value> {
    let trimmed = text.trim();
    if trimmed.starts_with("data:") {
        for line in trimmed.lines() {
            let line = line.trim();
            let Some(raw) = line.strip_prefix("data:") else {
                continue;
            };
            let data = raw.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<Value>(data) {
                return Ok(value);
            }
        }
        return Err(AppError::Unavailable(
            "AI 响应是 SSE 格式，但没有可解析的 data 行".to_string(),
        ));
    }

    serde_json::from_str(trimmed)
        .map_err(|err| AppError::Unavailable(format!("AI 响应解析失败: {err}")))
}

/// 从 `message.tool_calls` 解析完整调用（宽容处理缺失字段/空数组）。
fn parse_tool_calls(value: Option<&Value>) -> Vec<ToolCall> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_string();
            let function = item.get("function")?;
            let name = function.get("name").and_then(Value::as_str)?.to_string();
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}")
                .to_string();
            Some(ToolCall::new(id, name, arguments))
        })
        .collect()
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    text.chars().take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tool_calls_tolerantly() {
        let value = json!([
            {
                "id": "call_1",
                "type": "function",
                "function": { "name": "list_chapters", "arguments": "{}" }
            },
            { "broken": true }
        ]);
        let calls = parse_tool_calls(Some(&value));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "list_chapters");
    }

    #[test]
    fn parses_sse_wrapped_json() {
        let text = "data: {\"choices\":[{\"message\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n";
        let value = parse_chat_json(text).unwrap();
        assert_eq!(value.pointer("/choices/0/message/content").unwrap(), "hi");
    }

    #[test]
    fn default_body_omits_unset_sampling() {
        let client = AiClient::new(AiConfig {
            base_url: "https://example.com/v1".into(),
            api_key: "k".into(),
            model: "m".into(),
            provider: ProviderKind::Openai,
            temperature: None,
            top_p: None,
            frequency_penalty: None,
            presence_penalty: None,
            max_tokens: None,
        });
        let body = client.build_body(&[ChatMessage::user("hi")], &ChatOptions::default(), false);
        assert!(body.get("temperature").is_none());
        assert!(body.get("tools").is_none());
        assert_eq!(body.get("model").unwrap(), "m");
    }
}

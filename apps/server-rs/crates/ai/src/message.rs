//! 消息与工具类型。
//!
//! 对应 TS：`apps/server/src/ai/providers/provider-factory.ts` 中的
//! `ChatMessage` / `ToolCall` / `ToolDefinition` / `ToolCallDelta`。
//!
//! 序列化形状刻意与 OpenAI Chat Completions 协议保持一致，
//! 这样本 crate 生成的 `messages` / `tools` 可以直接塞进请求体。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use novel_core::{AppError, AppResult};

/// 消息角色。序列化为小写，与 OpenAI API 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

/// 一条 Chat 消息。
///
/// 字段全用 `Option` + `skip_serializing_if`，是为了还原 OpenAI 的可选语义：
///   - `assistant` 带 tool_calls 时 `content` 可以为 `null`（这里序列化为省略）；
///   - `tool` 消息必须带 `tool_call_id` 与 `name`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// assistant 消息携带的工具调用（非流式返回的完整列表）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// tool 角色消息回填的调用 ID
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// tool 角色消息携带的工具名（部分兼容服务商要求）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    fn text(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self::text(Role::System, content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::text(Role::User, content)
    }

    /// 普通 assistant 文本消息。
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::text(Role::Assistant, content)
    }

    /// 带工具调用的 assistant 消息（content 可为空）。
    pub fn assistant_with_tool_calls(content: Option<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content,
            tool_calls: if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls)
            },
            tool_call_id: None,
            name: None,
        }
    }

    /// tool 角色消息：把工具执行结果回填给模型。
    pub fn tool(tool_call_id: impl Into<String>, name: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
            name: Some(name.into()),
        }
    }

    /// 取消息正文（`None` 视为空串），避免调用方到处 `unwrap_or_default`。
    pub fn content_str(&self) -> &str {
        self.content.as_deref().unwrap_or("")
    }
}

/// 兼容旧版公开 API：`Message` 就是 `ChatMessage`。
pub type Message = ChatMessage;

/// 工具类型。当前协议只有 `function` 一种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolType {
    #[default]
    Function,
}

/// function call 的核心字段。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    /// JSON **字符串**形式的参数（OpenAI 协议如此，不是对象）。
    #[serde(default)]
    pub arguments: String,
}

/// 一次完整的工具调用（非流式）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    /// 由模型生成的调用 ID，回填 tool 消息时必须原样带回。
    pub id: String,
    #[serde(rename = "type", default)]
    pub r#type: ToolType,
    pub function: FunctionCall,
}

impl ToolCall {
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            r#type: ToolType::Function,
            function: FunctionCall {
                name: name.into(),
                arguments: arguments.into(),
            },
        }
    }

    /// 把 `function.arguments` 解析成 JSON 对象。
    ///
    /// 参数为空串时按空对象处理（部分模型会返回空字符串）。
    pub fn parse_arguments(&self) -> AppResult<Value> {
        let raw = self.function.arguments.trim();
        if raw.is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(raw).map_err(|err| {
            AppError::BadRequest(format!(
                "工具 {} 的参数不是合法 JSON: {err}",
                self.function.name
            ))
        })
    }
}

/// 流式工具调用增量。
///
/// OpenAI 流式协议里 `arguments` 是分片传输的，需要调用方按 `index`
/// 累积拼接（本 crate 提供 [`accumulate_tool_call_deltas`]）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCallDelta {
    /// 工具调用索引，用于把分片归到同一个调用上。
    pub index: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// function.name 增量（通常第一个分片就是完整名字）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// function.arguments 增量。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
}

/// 把流式增量按 `index` 累积组装成完整调用列表。
///
/// 对应 TS：`chat-agent.ts::accumulateToolCallDeltas`。
pub fn accumulate_tool_call_deltas(deltas: &[ToolCallDelta]) -> Vec<ToolCall> {
    use std::collections::BTreeMap;

    let mut map: BTreeMap<u32, (Option<String>, Option<String>, String)> = BTreeMap::new();
    for delta in deltas {
        let entry = map.entry(delta.index).or_default();
        if let Some(id) = &delta.id {
            entry.0 = Some(id.clone());
        }
        if let Some(name) = &delta.name {
            entry.1 = Some(name.clone());
        }
        if let Some(args) = &delta.arguments {
            entry.2.push_str(args);
        }
    }

    map.into_values()
        .filter_map(|(id, name, arguments)| {
            let (id, name) = (id?, name?);
            Some(ToolCall::new(
                id,
                name,
                if arguments.is_empty() { "{}" } else { &arguments },
            ))
        })
        .collect()
}

/// JSON Schema 参数默认值：空对象 schema。
pub fn empty_parameters() -> Value {
    json!({ "type": "object", "properties": {} })
}

/// 函数定义。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDefinition {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// JSON Schema 对象。
    #[serde(default = "empty_parameters")]
    pub parameters: Value,
}

/// 提供给 LLM 的工具定义（OpenAI function calling 形状）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    #[serde(rename = "type", default)]
    pub r#type: ToolType,
    pub function: FunctionDefinition,
}

impl ToolDefinition {
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: Value) -> Self {
        Self {
            r#type: ToolType::Function,
            function: FunctionDefinition {
                name: name.into(),
                description: description.into(),
                parameters,
            },
        }
    }

    pub fn name(&self) -> &str {
        &self.function.name
    }
}

/// 工具调用策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolChoice {
    Auto,
    None,
    Required,
}

/// 工具执行结果的实体副作用（供前端展示/确认）。
///
/// 对应 TS：`tools/registry.ts::ToolHandlerResult.entity`。
/// `action = Propose` 表示只是提案、没有写库（章节正文只能走提案）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolEntity {
    #[serde(rename = "type")]
    pub entity_type: ToolEntityType,
    pub action: ToolEntityAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolEntityType {
    Character,
    Foreshadow,
    Location,
    Item,
    Outline,
    Chapter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolEntityAction {
    Create,
    Update,
    Propose,
}

/// 工具执行结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub name: String,
    pub success: bool,
    /// 返回给 LLM 的文本（JSON 字符串或纯文本）。
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<ToolEntity>,
}

impl ToolResult {
    pub fn success(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        result: impl Into<String>,
    ) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            name: name.into(),
            success: true,
            result: result.into(),
            entity: None,
        }
    }

    pub fn failure(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        result: impl Into<String>,
    ) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            name: name.into(),
            success: false,
            result: result.into(),
            entity: None,
        }
    }

    pub fn with_entity(mut self, entity: ToolEntity) -> Self {
        self.entity = Some(entity);
        self
    }

    /// 转成回填给模型的 `role = tool` 消息。
    pub fn to_message(&self) -> ChatMessage {
        ChatMessage::tool(&self.tool_call_id, &self.name, &self.result)
    }
}

/// 流式事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    /// 正文增量。
    Content { delta: String },
    /// 思维链增量（reasoning_content，部分推理模型会返回）。
    Thinking { delta: String },
    /// 工具调用增量（调用方按 index 累积）。
    ToolCallDelta { delta: ToolCallDelta },
    /// 上游给出 finish_reason。
    Finish { reason: Option<String> },
    /// 流正常结束（收到 `[DONE]` 或连接关闭）。
    Done,
}

/// 非流式请求的可选参数。
///
/// 对应 TS：`provider-factory.ts::ChatOptions`。
#[derive(Debug, Clone, Default)]
pub struct ChatOptions {
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub top_p: Option<f64>,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
    /// 可用工具列表；非空时请求体带 `tools` + `tool_choice`。
    pub tools: Vec<ToolDefinition>,
    pub tool_choice: Option<ToolChoice>,
}

impl ChatOptions {
    pub fn with_tools(mut self, tools: Vec<ToolDefinition>) -> Self {
        self.tools = tools;
        self
    }

    pub fn with_temperature(mut self, temperature: f64) -> Self {
        self.temperature = Some(temperature);
        self
    }

    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }
}

/// 非流式补全的解析结果。
#[derive(Debug, Clone, Default)]
pub struct ChatResponse {
    /// 正文；工具调用模式下可能为空。
    pub content: Option<String>,
    /// 推理模型的思维链（若服务商返回）。
    pub reasoning: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: Option<String>,
}

impl ChatResponse {
    pub fn content_str(&self) -> &str {
        self.content.as_deref().unwrap_or("")
    }
}

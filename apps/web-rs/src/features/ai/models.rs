//! AI 对话的领域模型：消息、工具事件、SSE 帧里的身份与状态。
//!
//! 与 React 版 `apps/plugins/manual/workbench/web/ai/AiChatPanel.tsx` 的
//! `ChatMessage` / `ToolEvent` / `ChatAgentMeta` 同形；只保留 UI 真正消费的字段。
//! 会话持久化见 `chat.rs`：按「项目 + 章节」落 localStorage（与旧 React 版
//! `chatHistoryCache.ts` 同键同形，剔除 thinking 与 streaming 消息）。

use std::cell::Cell;

use serde::Deserialize;
use serde_json::Value;

thread_local! {
    /// 消息 / 工具调用的本地唯一 id；只用于视图 key 与配对，不参与持久化。
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// 生成本地唯一 id（`m-1`、`m-2`…）。
pub fn next_id() -> String {
    NEXT_ID.with(|cell| {
        let value = cell.get();
        cell.set(value.wrapping_add(1));
        format!("m-{value}")
    })
}

/// 恢复持久化历史后调用：把 id 计数器推进到已有 `m-N` 之上。
///
/// 页面刷新后 `NEXT_ID` 会从 1 重新计数，而历史里已存在 `m-1`、`m-2`…
/// 若不清空/推进，新消息会与历史消息撞 id；消息列表 `<For>` 按 id 键控，
/// 撞 key 会让新发出的消息（用户消息与助手回复）不渲染，表现为「发送没反应」。
pub fn reserve_ids_from(messages: &[ChatMessage]) {
    let max = messages
        .iter()
        .filter_map(|message| {
            message
                .id
                .strip_prefix("m-")
                .and_then(|value| value.parse::<u64>().ok())
        })
        .max()
        .unwrap_or(0);
    if max == 0 {
        return;
    }
    NEXT_ID.with(|cell| {
        if cell.get() <= max {
            cell.set(max + 1);
        }
    });
}

/// 消息角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
}

impl ChatRole {
    /// 与服务端 `conversationHistory.role` 的取值一致。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// 单条消息的生命周期。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatStatus {
    Streaming,
    Done,
    Error,
}

/// SSE `agent` 帧（服务端最小增量下发；缺省时用 [`ChatAgentMeta::default`] 兜底）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatAgentMeta {
    pub id: String,
    pub name: String,
    pub short: Option<String>,
    pub color: Option<String>,
    pub mode: Option<String>,
}

impl Default for ChatAgentMeta {
    /// 真源是 `apps/server-rs/crates/ai-api/src/chat.rs` 的 `agent_frame`：
    /// id=`chat` / name=`对话智能体` / short=`我` / color=`#5B7CFA`。
    fn default() -> Self {
        Self {
            id: "chat".to_string(),
            name: "对话智能体".to_string(),
            short: Some("我".to_string()),
            color: Some("#5B7CFA".to_string()),
            mode: None,
        }
    }
}

/// 工具调用状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Calling,
    Success,
    Error,
}

/// `{tool_result}.entity` 里与 UI 相关的少量字段（提案正文由
/// [`super::chapter_proposal::read_chapter_proposal`] 从原始 JSON 解析）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ToolEntity {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// 一次工具调用（`{tool_call}` + 配对的 `{tool_result}`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolEvent {
    pub id: String,
    pub name: String,
    pub status: ToolStatus,
    pub result: Option<String>,
    pub entity: Option<ToolEntity>,
}

/// 对话消息（用户 / 助手共用；助手额外带 thinking / tools / agent）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: String,
    pub role: ChatRole,
    pub content: String,
    /// 思考过程（服务端 `{thinking}` 帧；与正文分开展示，不混进消息体）。
    pub thinking: String,
    /// 本轮调用过的工具。
    pub tools: Vec<ToolEvent>,
    pub agent: ChatAgentMeta,
    pub status: ChatStatus,
    pub error: Option<String>,
}

impl ChatMessage {
    /// 用户消息：默认身份、立即完成。
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            id: next_id(),
            role: ChatRole::User,
            content: content.into(),
            thinking: String::new(),
            tools: Vec::new(),
            agent: ChatAgentMeta::default(),
            status: ChatStatus::Done,
            error: None,
        }
    }

    /// 助手占位消息：先入列，随后由 SSE 帧逐步填充。
    pub fn streaming_assistant() -> Self {
        Self {
            id: next_id(),
            role: ChatRole::Assistant,
            content: String::new(),
            thinking: String::new(),
            tools: Vec::new(),
            agent: ChatAgentMeta::default(),
            status: ChatStatus::Streaming,
            error: None,
        }
    }

    /// 把一帧 SSE 事件应用到本条消息。
    ///
    /// 语义与 React 版 `applyEvent` 逐条对应：
    /// - `thinking` / `chunk` 增量追加；
    /// - `tool_call` 以 calling 入列（按 id 去重），`tool_result` 回填状态与结果；
    /// - `agent` 覆盖身份；
    /// - `error`（`true` 或非空字符串）→ 错误态，保留已生成正文；
    /// - `done:true` → 完成态。
    pub fn apply_event(&mut self, data: &Value) {
        if let Some(thinking) = data.get("thinking").and_then(Value::as_str) {
            self.thinking.push_str(thinking);
        }
        if let Some(chunk) = data.get("chunk").and_then(Value::as_str) {
            self.content.push_str(chunk);
        }

        if let Some(call) = read_tool_call(data) {
            if !self.tools.iter().any(|tool| tool.id == call.id) {
                self.tools.push(ToolEvent {
                    id: call.id,
                    name: call.name,
                    status: ToolStatus::Calling,
                    result: None,
                    entity: None,
                });
            }
        }

        if let Some(result) = read_tool_result(data) {
            if let Some(tool) = self.tools.iter_mut().find(|tool| {
                (!result.id.is_empty() && tool.id == result.id)
                    || (!result.name.is_empty() && tool.name == result.name)
            }) {
                tool.status = if result.success {
                    ToolStatus::Success
                } else {
                    ToolStatus::Error
                };
                tool.result = Some(result.result.clone());
                tool.entity = result
                    .entity
                    .as_ref()
                    .and_then(|value| serde_json::from_value(value.clone()).ok());
            }
        }

        if let Some(agent) = read_agent(data.get("agent")) {
            self.agent = agent;
        }

        if let Some(error) = data.get("error") {
            let is_error = match error {
                Value::Bool(true) => true,
                Value::String(message) => !message.is_empty(),
                _ => false,
            };
            if is_error {
                let detail = data
                    .get("message")
                    .and_then(Value::as_str)
                    .filter(|message| !message.is_empty())
                    .unwrap_or("生成失败，请重试");
                self.status = ChatStatus::Error;
                self.error = Some(detail.to_string());
            }
        }

        if data.get("done").and_then(Value::as_bool) == Some(true) {
            self.status = ChatStatus::Done;
        }
    }
}

struct ToolCallMeta {
    id: String,
    name: String,
}

struct ToolResultMeta {
    id: String,
    name: String,
    success: bool,
    result: String,
    entity: Option<Value>,
}

/// `{agent}` 帧 → 身份；字段不全时返回 `None`（保持旧身份）。
fn read_agent(value: Option<&Value>) -> Option<ChatAgentMeta> {
    let value = value?;
    let id = value.get("id").and_then(Value::as_str)?;
    let name = value.get("name").and_then(Value::as_str)?;
    Some(ChatAgentMeta {
        id: id.to_string(),
        name: name.to_string(),
        short: value.get("short").and_then(Value::as_str).map(str::to_string),
        color: value.get("color").and_then(Value::as_str).map(str::to_string),
        mode: value.get("mode").and_then(Value::as_str).map(str::to_string),
    })
}

/// `{tool_call}` → `{id, name}`。
///
/// 形状由 provider 决定（可能是 `{id,name,arguments}` 或
/// `{function:{name}}`），两种都认；**不解析 arguments** ——
/// 前端只用它显示「正在调用 X」，参数由服务端执行时解析。
fn read_tool_call(data: &Value) -> Option<ToolCallMeta> {
    let call = data.get("tool_call")?;
    let mut name = call
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if name.is_empty() {
        if let Some(function) = call.get("function") {
            if let Some(value) = function.get("name").and_then(Value::as_str) {
                name = value.to_string();
            }
        }
    }
    if name.is_empty() {
        return None;
    }
    let id = call
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("tc-{name}-{}", next_id()));
    Some(ToolCallMeta { id, name })
}

/// `{tool_result}` → 执行结果（含可选的 entity，章节提案就藏在 entity 里）。
fn read_tool_result(data: &Value) -> Option<ToolResultMeta> {
    let result = data.get("tool_result")?;
    let name = result
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let id = result
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if name.is_empty() && id.is_empty() {
        return None;
    }
    Some(ToolResultMeta {
        id,
        name,
        success: result.get("success").and_then(Value::as_bool).unwrap_or(false),
        result: result
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        entity: result.get("entity").cloned(),
    })
}

/// 工具名 → 中文动词。只映射**已经接进来的**工具；未命中时退回原始工具名，
/// 宁可显示 `create_faction` 这种生名，也不编一个中文名。
pub fn tool_label(name: &str) -> String {
    let label = match name {
        "list_project_assets" => "盘点项目资料",
        "list_chapters" => "查看章节列表",
        "read_chapter" => "读取章节正文",
        "list_characters" => "查看角色设定",
        "list_locations" => "查看地点设定",
        "list_items" => "查看物品设定",
        "list_foreshadows" => "查看伏笔",
        "list_events" => "查看剧情事件",
        "list_outline" => "查看大纲",
        "list_reference_books" => "查看参考书",
        "read_reference_book" => "读取参考书",
        "list_notes" => "查看笔记",
        "propose_chapter_edit" => "提交正文修改提案",
        _ => "",
    };
    if label.is_empty() {
        name.to_string()
    } else {
        label.to_string()
    }
}

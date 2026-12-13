//! Agent 工具调用循环骨架。
//!
//! 对应 TS：`apps/server/src/ai/agents/chat-agent.ts::runChatAgentWithTools`。
//!
//! 流程：
//!   1. 带 `tools` 调用模型；
//!   2. 模型返回 `tool_calls` → 逐个执行；
//!   3. 追加 `assistant(tool_calls)` + `tool(result)` 消息；
//!   4. 再次调用模型，直到不再请求工具或达到最大轮数。
//!
//! 本批次实现的是**非流式**循环（最稳定、最易复用）。流式版本可以直接复用
//! `AiClient::complete_stream` 加上同一套累积/回填逻辑，留给后续批次。

use novel_core::AppResult;

use crate::message::{ChatMessage, ChatOptions, ChatResponse, ToolChoice, ToolResult};
use crate::tools::{ToolContext, ToolRegistry};
use crate::AiClient;

/// Agent 循环参数。
#[derive(Debug, Clone)]
pub struct AgentOptions {
    /// 最大模型调用轮数（防死循环）。对应 TS `maxToolRounds`，默认 5。
    pub max_tool_rounds: usize,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
}

impl Default for AgentOptions {
    fn default() -> Self {
        Self {
            max_tool_rounds: 5,
            // 与 TS 版一致：对话/工具循环固定 0.7 + 8192。
            temperature: Some(0.7),
            max_tokens: Some(8192),
        }
    }
}

/// Agent 运行结果。
#[derive(Debug, Clone)]
pub struct AgentOutcome {
    /// 完整消息轨迹（含 assistant/tool 往返），可直接持久化再续聊。
    pub messages: Vec<ChatMessage>,
    /// 最后一轮 assistant 的正文。
    pub final_content: Option<String>,
    /// 实际执行的模型轮数。
    pub rounds: usize,
    /// 本次运行中所有工具执行结果。
    pub tool_results: Vec<ToolResult>,
    /// 是否因达到 `max_tool_rounds` 而停止（此时可能仍有未完成的工具调用）。
    pub hit_round_limit: bool,
}

/// 单轮补全（不执行工具），方便调用方自己控制循环。
pub async fn run_single_turn(
    client: &AiClient,
    messages: Vec<ChatMessage>,
    options: ChatOptions,
) -> AppResult<ChatResponse> {
    client.complete_chat(messages, options).await
}

/// 多轮 tool-calling 循环。
///
/// `registry` 中注册的工具会全部作为本次会话可用工具传给模型
/// （调用方如需 allowlist，请在传入前构造只含允许项的 registry，
/// 或在 `messages` 的 system prompt 中说明约束）。
pub async fn run_tool_loop(
    client: &AiClient,
    registry: &ToolRegistry,
    tool_context: &ToolContext,
    mut messages: Vec<ChatMessage>,
    options: AgentOptions,
) -> AppResult<AgentOutcome> {
    let tool_definitions = registry.definitions();
    let max_rounds = options.max_tool_rounds.max(1);

    let mut tool_results = Vec::new();
    let mut final_content: Option<String> = None;
    let mut rounds = 0usize;

    for _ in 0..max_rounds {
        rounds += 1;

        let chat_options = ChatOptions {
            temperature: options.temperature,
            max_tokens: options.max_tokens,
            // 没有工具时不发 tools/tool_choice 字段。
            tools: tool_definitions.clone(),
            tool_choice: if tool_definitions.is_empty() {
                None
            } else {
                Some(ToolChoice::Auto)
            },
            ..ChatOptions::default()
        };

        let response = client.complete_chat(messages.clone(), chat_options).await?;
        let tool_calls = response.tool_calls.clone();
        final_content = response.content.clone();

        // 无论有没有工具调用，都把 assistant 消息写入轨迹；
        // 带 tool_calls 时 content 可以为空（OpenAI 协议允许）。
        messages.push(ChatMessage::assistant_with_tool_calls(
            response.content,
            tool_calls.clone(),
        ));

        if tool_calls.is_empty() {
            return Ok(AgentOutcome {
                messages,
                final_content,
                rounds,
                tool_results,
                hit_round_limit: false,
            });
        }

        for tool_call in tool_calls {
            let tool_name = tool_call.function.name.clone();
            let result = match tool_call.parse_arguments() {
                Ok(args) => {
                    registry
                        .execute_for_call(&tool_name, &tool_call.id, args, tool_context)
                        .await
                }
                Err(err) => ToolResult::failure(
                    &tool_call.id,
                    &tool_name,
                    format!("错误：参数 JSON 解析失败：{err}"),
                ),
            };

            // 回填 tool 消息，供下一轮模型继续推理。
            messages.push(result.to_message());
            tool_results.push(result);
        }
    }

    Ok(AgentOutcome {
        messages,
        final_content,
        rounds,
        tool_results,
        hit_round_limit: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_match_ts() {
        let options = AgentOptions::default();
        assert_eq!(options.max_tool_rounds, 5);
        assert_eq!(options.temperature, Some(0.7));
        assert_eq!(options.max_tokens, Some(8192));
    }
}

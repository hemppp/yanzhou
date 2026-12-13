//! SSE 流式补全。
//!
//! 对应 TS：`provider-factory.ts::chatStreamOnce`。
//!
//! 本 crate 不引入 SSE 库，手写解析：
//!   - 只认 `data:` 行（带不带空格都兼容）；
//!   - `[DONE]` 结束；
//!   - 跨 chunk 缓冲：按字节累积，只在遇到 `\n` 后解码整行，
//!     避免 UTF-8 多字节字符被 chunk 边界切断；
//!   - 忽略心跳/注释/非 JSON 行（中转站常见）。
//!
//! 输出事件见 [`StreamEvent`]：正文增量、思维链增量、tool_calls 增量、
//! finish_reason 与结束标记。工具调用分片由调用方按 `index` 累积。

use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::mpsc::Sender;

use novel_core::{AppError, AppResult};

use crate::message::{ChatMessage, ChatOptions, StreamEvent, ToolCallDelta};
use crate::AiClient;

/// 执行一次流式请求，把事件写入 `tx`。
///
/// 该函数由 `AiClient::complete_stream` 在 tokio 任务里调用；
/// 事件发送失败（调用方丢弃流）时安静结束。
pub(crate) async fn stream_completion(
    client: &AiClient,
    messages: Vec<ChatMessage>,
    options: ChatOptions,
    tx: Sender<AppResult<StreamEvent>>,
) -> AppResult<()> {
    client.ensure_api_key()?;

    let body = client.build_body(&messages, &options, true);
    let mut request = client
        .http
        .post(client.config.chat_completions_url())
        .json(&body);
    if client.config.uses_bearer_auth() {
        request = request.bearer_auth(&client.config.api_key);
    }

    let response = request
        .send()
        .await
        .map_err(|err| AppError::Unavailable(format!("AI 流式请求失败: {err}")))?;

    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(AppError::Unavailable(format!(
            "AI 服务返回 {status}: {}",
            truncate(&text, 500)
        )));
    }

    let mut byte_stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut finish_sent = false;

    while let Some(chunk) = byte_stream.next().await {
        let chunk = chunk.map_err(|err| AppError::Unavailable(format!("AI 流读取失败: {err}")))?;
        buffer.extend_from_slice(&chunk);

        // 只处理完整行；最后一段不完整内容留在 buffer 里等下一个 chunk。
        let mut consumed = 0usize;
        let mut stop = false;
        for index in 0..buffer.len() {
            if buffer[index] != b'\n' {
                continue;
            }
            let line = String::from_utf8_lossy(&buffer[consumed..index]).into_owned();
            consumed = index + 1;
            if process_line(line.trim_end_matches('\r'), &tx, &mut finish_sent).await? {
                stop = true;
                break;
            }
        }
        if consumed > 0 {
            buffer.drain(..consumed);
        }
        if stop {
            return Ok(());
        }
    }

    // 连接关闭时 buffer 里可能还剩最后一行（没有换行结尾）。
    if !buffer.is_empty() {
        let line = String::from_utf8_lossy(&buffer).into_owned();
        if process_line(line.trim_end_matches('\r'), &tx, &mut finish_sent).await? {
            return Ok(());
        }
    }

    // 上游没发 `[DONE]` 直接断开时，补一个结束事件。
    let _ = tx.send(Ok(StreamEvent::Done)).await;
    Ok(())
}

/// 处理一行 SSE。返回 `true` 表示流应停止（收到 `[DONE]` 或接收端已关闭）。
async fn process_line(
    line: &str,
    tx: &Sender<AppResult<StreamEvent>>,
    finish_sent: &mut bool,
) -> AppResult<bool> {
    let trimmed = line.trim();
    let Some(raw) = trimmed.strip_prefix("data:") else {
        // 注释 / event: / 空行 / 心跳，全部忽略。
        return Ok(false);
    };
    let data = raw.trim();
    if data.is_empty() {
        return Ok(false);
    }
    if data == "[DONE]" {
        let _ = tx.send(Ok(StreamEvent::Done)).await;
        return Ok(true);
    }

    // 中转站偶尔插入非 JSON 心跳，忽略而不是让整条流失败。
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return Ok(false);
    };

    // 显式的错误负载。
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| error.to_string());
        return Err(AppError::Unavailable(format!("AI 流式响应错误: {message}")));
    }

    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first());

    // finish_reason 只上报一次。
    if !*finish_sent {
        if let Some(reason) = choice
            .and_then(|choice| choice.get("finish_reason"))
            .and_then(Value::as_str)
        {
            *finish_sent = true;
            if !emit(
                tx,
                StreamEvent::Finish {
                    reason: Some(reason.to_string()),
                },
            )
            .await
            {
                return Ok(true);
            }
        }
    }

    let Some(delta) = choice.and_then(|choice| choice.get("delta")) else {
        return Ok(false);
    };

    // 思维链（推理模型）。
    if let Some(thinking) = delta
        .get("reasoning_content")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        if !emit(
            tx,
            StreamEvent::Thinking {
                delta: thinking.to_string(),
            },
        )
        .await
        {
            return Ok(true);
        }
    }

    // 正文增量。
    if let Some(content) = delta
        .get("content")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        if !emit(
            tx,
            StreamEvent::Content {
                delta: content.to_string(),
            },
        )
        .await
        {
            return Ok(true);
        }
    }

    // 工具调用增量。
    if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
        for tool_call in tool_calls {
            let Some(index) = tool_call.get("index").and_then(Value::as_u64) else {
                continue;
            };
            let function = tool_call.get("function");
            let delta = ToolCallDelta {
                index: index as u32,
                id: tool_call
                    .get("id")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                name: function
                    .and_then(|function| function.get("name"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                arguments: function
                    .and_then(|function| function.get("arguments"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
            };
            if !emit(tx, StreamEvent::ToolCallDelta { delta }).await {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

/// 发送事件；返回 `false` 表示接收端已关闭。
async fn emit(tx: &Sender<AppResult<StreamEvent>>, event: StreamEvent) -> bool {
    tx.send(Ok(event)).await.is_ok()
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    text.chars().take(limit).collect()
}

//! SSE 帧解析 —— `POST /api/ai/chat-stream` 的 `data:` 帧 → 事件对象。
//!
//! 逐行同源于 React 版 `apps/plugins/manual/workbench/web/ai/sse.ts`。
//!
//! 协议真源：`apps/server-rs/crates/ai-api/src/chat.rs`
//!   · 每个事件一帧：`data: <JSON>\n\n`
//!   · 心跳是注释行：`: keepalive\n\n`（没有 `data:`，必须忽略，否则每次
//!     心跳都会被当成一次「空事件」误触发状态变更）
//!   · 事件 JSON 形状：`{thinking}` | `{chunk}` | `{agent}`
//!                     | `{tool_call}` | `{tool_result}`
//!                     | `{done:true}` | `{error:true,message}`
//!
//! ★ 分包边界：切分单位是**字节流**，不是消息。一个 `data:` 帧可能被 TCP
//!   拆到两个 chunk（半截 JSON），一个 chunk 也可能塞着多个帧 ⇒ 必须缓冲到
//!   `\n\n` 再解析；逐 chunk `JSON.parse` 在真实网络下必然偶发丢字/抛错。

use serde_json::{Map, Value};

/// 解析后的事件对象。
#[derive(Debug, Clone, PartialEq)]
pub struct SseFrame {
    /// 解析后的事件对象（服务端 `send(obj)` 的原样回放）。
    pub data: Map<String, Value>,
    /// 原始帧文本（JSON 非法时保留，便于诊断）。
    pub raw: String,
}

impl SseFrame {
    /// `data.done === true`。
    pub fn is_done(&self) -> bool {
        self.data.get("done").and_then(Value::as_bool) == Some(true)
    }

    /// `data.error === true` 或非空字符串。
    pub fn is_error(&self) -> bool {
        match self.data.get("error") {
            Some(Value::Bool(flag)) => *flag,
            Some(Value::String(message)) => !message.is_empty(),
            _ => false,
        }
    }

    /// 增量正文（`{chunk}` 帧）；其它帧返回空串。
    pub fn chunk(&self) -> &str {
        self.data.get("chunk").and_then(Value::as_str).unwrap_or("")
    }

    /// 错误文案（`{error,message}` 帧）；无则返回 `None`。
    pub fn error_message(&self) -> Option<&str> {
        if !self.is_error() {
            return None;
        }
        self.data
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
    }
}

/// 从缓冲文本里切出「已完整的帧」。
///
/// 返回值的第二项是**尚未遇到分隔符的尾巴**，必须回填到下一次 read。
pub fn split_frames(buffer: &str) -> (Vec<String>, String) {
    let normalized = buffer.replace("\r\n", "\n");
    let mut parts: Vec<String> = normalized.split("\n\n").map(str::to_string).collect();
    let rest = parts.pop().unwrap_or_default();
    let frames = parts
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect();
    (frames, rest)
}

/// 单个帧文本 → 事件对象；非 `data:` 帧（心跳注释 / 空帧）返回 `None`。
///
/// JSON 非法时**丢弃而不是抛错** —— 一次脏帧不该掐断整条流。
pub fn parse_frame(frame: &str) -> Option<SseFrame> {
    let mut data_lines: Vec<&str> = Vec::new();
    for line in frame.split('\n') {
        if let Some(rest) = line.strip_prefix("data:") {
            // 规范允许 `data: ` 一个前导空格，去掉它。
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
        // `:` 注释行与 event:/id:/retry: 一律忽略（本端点不使用这些字段）。
    }
    if data_lines.is_empty() {
        return None;
    }
    let raw = data_lines.join("\n");
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let Value::Object(data) = parsed else {
        return None;
    };
    Some(SseFrame { data, raw })
}

// ============================================================
// 纯函数单测（不依赖浏览器；`cargo test` 在本机可跑）
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_complete_frames_and_keeps_tail() {
        let (frames, rest) = split_frames("data: {\"a\":1}\n\ndata: {\"b\"");
        assert_eq!(frames, vec!["data: {\"a\":1}".to_string()]);
        assert_eq!(rest, "data: {\"b\"");
    }

    #[test]
    fn normalizes_crlf_and_drops_empty_frames() {
        let (frames, rest) = split_frames("data: 1\r\n\r\n\r\n\r\ndata: 2\r\n\r\n");
        assert_eq!(frames, vec!["data: 1".to_string(), "data: 2".to_string()]);
        assert_eq!(rest, "");
    }

    #[test]
    fn ignores_keepalive_comments() {
        assert!(parse_frame(": keepalive").is_none());
        assert!(parse_frame("").is_none());
    }

    #[test]
    fn parses_multiline_data_joined_by_newline() {
        let frame = parse_frame("data: {\"chunk\":\ndata: \"hi\"}");
        let frame = frame.expect("multi-line data should parse");
        assert_eq!(frame.chunk(), "hi");
    }

    #[test]
    fn drops_invalid_json_without_panicking() {
        assert!(parse_frame("data: {not json").is_none());
        assert!(parse_frame("data: [1,2,3]").is_none());
    }

    #[test]
    fn recognizes_done_and_error() {
        let done = parse_frame("data: {\"done\":true}").unwrap();
        assert!(done.is_done() && !done.is_error());

        let error = parse_frame("data: {\"error\":true,\"message\":\"炸了\"}").unwrap();
        assert!(error.is_error());
        assert_eq!(error.error_message(), Some("炸了"));

        let plain = parse_frame("data: {\"chunk\":\"x\"}").unwrap();
        assert!(!plain.is_done() && !plain.is_error());
        assert_eq!(plain.chunk(), "x");
    }
}

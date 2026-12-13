//! AI 功能域：对话面板 + SSE 流式。
//!
//! - [`models`]  消息 / 工具事件 / agent 身份（与 React 版同形）；
//! - [`sse`]     `data:` 帧解析（纯函数，带单测）；
//! - [`chat`]    `AiChatPanel`：发送、流式增量、停止、清空、工具调用展示；
//! - [`proposal`] 章节修改提案：`read_chapter_proposal` + `ChapterProposalDialog`。
//!
//! 会话只存在内存；持久化留给后续批次。

pub mod chat;
pub mod models;
pub mod proposal;
pub mod sse;

#[allow(unused_imports)]
pub use chat::{queue_rewrite, AiChatPanel};
#[allow(unused_imports)]
pub use proposal::{read_chapter_proposal, ChapterProposal, ChapterProposalDialog, ProposalMode};

/// 极简 HTML → 纯文本（重写请求只发正文文字，不发送标记）。
pub fn html_to_plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

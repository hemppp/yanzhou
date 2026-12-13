//! 章节修改提案：解析 `propose_chapter_edit` 的 `tool_result.entity`，并渲染确认框。
//!
//! 对应 React 版 `apps/plugins/manual/workbench/web/ai/ChapterProposalDialog.tsx`。
//!
//! ## 数据路径
//!
//! 服务端（`apps/server-rs/crates/ai-tools/src/chapter_proposal_tools.rs`）
//! **零写入**：工具只返回
//!
//! ```json
//! {
//!   "type": "chapter",
//!   "action": "propose",
//!   "id": "<chapterId>",
//!   "name": "<chapterTitle>",
//!   "payload": {
//!     "chapterId": "...",
//!     "chapterTitle": "...",
//!     "chapterOrder": 3,
//!     "mode": "append" | "replace",
//!     "content": "纯文本正文",
//!     "reason": "一句话说明",
//!     "currentChars": 1200,
//!     "nextChars": 3000
//!   }
//! }
//! ```
//!
//! 它出现在 SSE `{tool_result}` 帧的 `tool_result.entity` 里。`ToolEvent.entity`
//! 只保留 `{type, action, name}` 三个展示字段，正文在原始 JSON 里，因此这里直接
//! 接收 `serde_json::Value`（调用方取 `frame.data["tool_result"]["entity"]`）。
//!
//! ## 确认框的边界
//!
//! 本组件**只负责展示与确认**：点「确认」后把提案原样交给调用方，由调用方
//! 决定如何落库（React 版在 `ChapterProposalDialog` 里做流式写入 + store 同步，
//! Rust 版把这段写库策略留给接线方）。没有「一键全同意」，每条提案独立确认。

use leptos::prelude::*;
use serde_json::Value;

/// 提案的写入方式：追加到章节末尾 / 整章覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposalMode {
    Append,
    Replace,
}

impl ProposalMode {
    /// 与服务端 payload 的 `mode` 取值一致（调用方写库 / 回传时用）。
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::Replace => "replace",
        }
    }
}

/// `propose_chapter_edit` 的 payload（只保留 UI 消费的字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterProposal {
    pub chapter_id: String,
    pub chapter_title: String,
    pub chapter_order: i64,
    pub mode: ProposalMode,
    /// 提案正文（纯文本；服务端已 trim，未写入任何章节）。
    pub content: String,
    pub reason: String,
    pub current_chars: i64,
    pub next_chars: i64,
}

/// 从原始 `tool_result.entity` JSON 安全解析提案。
///
/// 形状不符（不是 chapter/propose、payload 缺失、`chapterId`/`content` 不是
/// 字符串）时返回 `None`，绝不 panic —— 一条脏实体不该打断整条对话。
///
/// 数值字段与 React 版一致：缺失 / 非数字时按 `0` 处理；`mode` 非 `"replace"`
/// 一律视为 `append`。
pub fn read_chapter_proposal(entity: &Value) -> Option<ChapterProposal> {
    if entity.get("type").and_then(Value::as_str) != Some("chapter") {
        return None;
    }
    if entity.get("action").and_then(Value::as_str) != Some("propose") {
        return None;
    }
    let payload = entity.get("payload")?;
    let chapter_id = payload.get("chapterId").and_then(Value::as_str)?;
    let content = payload.get("content").and_then(Value::as_str)?;
    let mode = if payload.get("mode").and_then(Value::as_str) == Some("replace") {
        ProposalMode::Replace
    } else {
        ProposalMode::Append
    };
    Some(ChapterProposal {
        chapter_id: chapter_id.to_string(),
        chapter_title: payload
            .get("chapterTitle")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("（未命名）")
            .to_string(),
        chapter_order: as_i64(payload.get("chapterOrder")),
        mode,
        content: content.to_string(),
        reason: payload
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        current_chars: as_i64(payload.get("currentChars")),
        next_chars: as_i64(payload.get("nextChars")),
    })
}

/// JSON 数字 → `i64`（兼容整数与 `12.0` 这类浮点写法）。
fn as_i64(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value as i64))
            .unwrap_or(0),
        _ => 0,
    }
}

/// 章节修改提案确认框。
///
/// - `proposal`：由 [`read_chapter_proposal`] 解析出的提案；
/// - `on_accept`：作者点「确认追加 / 确认替换」时触发，携带原提案；
/// - `on_close`：点「放弃」、右上角关闭或点遮罩时触发。
///
/// 正文是**只读预览**：本组件不改内容、不写库。
#[component]
pub fn ChapterProposalDialog(
    proposal: ChapterProposal,
    on_accept: Callback<ChapterProposal>,
    on_close: Callback<()>,
) -> impl IntoView {
    let is_replace = proposal.mode == ProposalMode::Replace;
    let chapter_order = proposal.chapter_order;
    let chapter_title = proposal.chapter_title.clone();
    let current_chars = proposal.current_chars;
    let next_chars = proposal.next_chars;
    let reason = proposal.reason.clone();
    let content = proposal.content.clone();
    let is_empty = content.trim().is_empty();
    let accepted = proposal.clone();

    let verb = if is_replace { "替换" } else { "追加" };
    let accept_label = if is_replace { "确认替换" } else { "确认追加" };
    let accept_style = if is_replace {
        "background:hsl(var(--destructive));color:#fff"
    } else {
        "background:hsl(var(--primary));color:hsl(var(--primary-foreground))"
    };
    let next_style = if is_replace {
        "color:hsl(var(--destructive))"
    } else {
        "color:hsl(var(--foreground))"
    };
    let mode_hint = if is_replace {
        "（整章覆盖，原正文将被替换）"
    } else {
        "（追加到末尾，原正文保留）"
    };
    let icon = if is_replace { "⚠" } else { "✓" };
    let icon_style = if is_replace {
        "color:hsl(var(--destructive))"
    } else {
        "color:hsl(var(--primary))"
    };

    view! {
        <div
            role="dialog"
            aria-modal="true"
            aria-label="章节修改提案确认"
            class="fixed inset-0 z-[200] flex items-center justify-center p-4"
            style="background:rgba(0,0,0,0.35)"
            on:click=move |ev: web_sys::MouseEvent| {
                // 与 React 版一致：只有点在遮罩本身（而不是卡片内部）才关闭。
                let target = ev.target().map(wasm_bindgen::JsValue::from);
                let current = ev.current_target().map(wasm_bindgen::JsValue::from);
                if let (Some(target), Some(current)) = (target, current) {
                    if js_sys::Object::is(&target, &current) {
                        on_close.run(());
                    }
                }
            }
        >
            <div
                class="flex max-h-[86vh] w-full max-w-[620px] flex-col overflow-hidden rounded-window border shadow-xl"
                style="background:hsl(var(--card));border-color:hsl(var(--border))"
            >
                // ---- 标题条 ----
                <div
                    class="flex shrink-0 items-center gap-2 px-4 py-3"
                    style="border-bottom:1px solid hsl(var(--border))"
                >
                    <span style=icon_style aria-hidden="true">{icon}</span>
                    <span class="text-[12px] font-semibold" style="color:hsl(var(--foreground))">
                        {format!("AI 想{verb}第 {chapter_order} 章「{chapter_title}」")}
                    </span>
                    <button
                        type="button"
                        aria-label="关闭"
                        class="ml-auto rounded-chip p-1 transition-colors"
                        style="color:hsl(var(--muted-foreground))"
                        on:click=move |_| on_close.run(())
                    >
                        "✕"
                    </button>
                </div>

                // ---- 影响面 ----
                <div
                    class="shrink-0 px-4 py-2 text-[11px]"
                    style="background:hsl(var(--muted) / 0.4);color:hsl(var(--muted-foreground))"
                >
                    <div class="mc-num">
                        "字数 "
                        <b style="color:hsl(var(--foreground))">{current_chars}</b>
                        " → "
                        <b style=next_style>{next_chars}</b>
                        {mode_hint}
                    </div>
                    {(!reason.is_empty()).then(|| {
                        view! { <div class="mt-1">{format!("AI 说明：{reason}")}</div> }
                    })}
                </div>

                // ---- 正文（只读预览）----
                <div class="flex min-h-0 flex-1 flex-col gap-1.5 px-4 py-3">
                    <span class="shrink-0 text-[10.5px]" style="color:hsl(var(--muted-foreground))">
                        "提案正文（只读预览；确认后由调用方写入）"
                    </span>
                    <div
                        class="min-h-[160px] flex-1 overflow-y-auto rounded-md border p-2"
                        style="background:hsl(var(--background));border-color:hsl(var(--border));color:hsl(var(--foreground))"
                    >
                        <pre class="m-0 whitespace-pre-wrap break-words font-[Inter,sans-serif] text-[11.5px] leading-[1.7]">
                            {if is_empty { "（空）".to_string() } else { content.clone() }}
                        </pre>
                    </div>
                    <Show when=move || is_empty>
                        <div class="shrink-0 text-[10.5px]" style="color:hsl(var(--destructive))" role="alert">
                            "正文为空，无法写入。"
                        </div>
                    </Show>
                </div>

                // ---- 动作 ----
                <div
                    class="flex shrink-0 items-center gap-2 px-4 py-3"
                    style="border-top:1px solid hsl(var(--border))"
                >
                    <span class="text-[10.5px]" style="color:hsl(var(--muted-foreground))">
                        "不确认则正文保持不变"
                    </span>
                    <button
                        type="button"
                        class="ml-auto rounded-chip border px-3 py-1.5 text-[11px] transition-colors"
                        style="border-color:hsl(var(--border));color:hsl(var(--muted-foreground))"
                        on:click=move |_| on_close.run(())
                    >
                        "放弃"
                    </button>
                    <button
                        type="button"
                        class="rounded-chip px-3 py-1.5 text-[11px] font-medium disabled:opacity-40"
                        style=accept_style
                        disabled=is_empty
                        on:click=move |_| on_accept.run(accepted.clone())
                    >
                        {accept_label}
                    </button>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_valid_proposal() {
        let entity = json!({
            "type": "chapter",
            "action": "propose",
            "id": "c1",
            "name": "开端",
            "payload": {
                "chapterId": "c1",
                "chapterTitle": "开端",
                "chapterOrder": 1,
                "mode": "replace",
                "content": "正文",
                "reason": "更紧凑",
                "currentChars": 10,
                "nextChars": 2
            }
        });
        let proposal = read_chapter_proposal(&entity).expect("valid proposal");
        assert_eq!(proposal.chapter_id, "c1");
        assert_eq!(proposal.mode, ProposalMode::Replace);
        assert_eq!(proposal.chapter_order, 1);
        assert_eq!(proposal.current_chars, 10);
        assert_eq!(proposal.next_chars, 2);
    }

    #[test]
    fn defaults_mode_and_numbers() {
        let entity = json!({
            "type": "chapter",
            "action": "propose",
            "payload": { "chapterId": "c1", "content": "x" }
        });
        let proposal = read_chapter_proposal(&entity).expect("valid proposal");
        assert_eq!(proposal.mode, ProposalMode::Append);
        assert_eq!(proposal.chapter_order, 0);
        assert_eq!(proposal.chapter_title, "（未命名）");
    }

    #[test]
    fn rejects_other_entities() {
        assert!(read_chapter_proposal(&json!({ "type": "character", "action": "propose" })).is_none());
        assert!(read_chapter_proposal(&json!({ "type": "chapter", "action": "update" })).is_none());
        assert!(read_chapter_proposal(&json!({ "type": "chapter", "action": "propose" })).is_none());
    }
}

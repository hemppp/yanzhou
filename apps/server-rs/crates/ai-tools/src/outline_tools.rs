//! 大纲工具 —— 对应 TS `outline-tools.ts`。
//!
//! 大纲数据由前端 localStorage 保存，后端没有对应表。因此这三个工具
//! 与 TS 一样**不写库**：只做参数校验，返回结构化 `payload`，
//! 由前端 onToolResult 写入 useOutlineNotepadStore。

use std::sync::Arc;

use novel_ai::{
    ToolContext, ToolDefinition, ToolEntityAction, ToolEntityType, ToolRegistry, ToolResult,
};
use novel_db::Db;
use serde_json::{json, Map, Value};

use crate::util::{
    entity, failure, insert_opt, is_true, number_value, success, text_len, trimmed_arg,
};

fn core_conflict_definition() -> ToolDefinition {
    ToolDefinition::new(
        "set_outline_core_conflict",
        "设置或更新大纲的\"核心冲突\"文本。核心冲突描述主角想要什么、谁在阻止、冲突根源。调用后内容会立即填入大纲编辑器的核心冲突文本框。",
        json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "核心冲突的完整文本（一段话描述主角欲望、对立面、冲突根源与升级路径）"
                },
                "merge": {
                    "type": "boolean",
                    "description": "是否追加到已有内容末尾（false=覆盖，默认 false）"
                }
            },
            "required": ["text"]
        }),
    )
}

fn chapter_outline_definition() -> ToolDefinition {
    ToolDefinition::new(
        "set_chapter_outline",
        "设置或更新某一章的大纲细节。通过 chapter_title（章节标题）或 chapter_order（章节序号，从1开始）指定目标章节。调用后内容会立即填入大纲编辑器对应章节的细节文本框。",
        json!({
            "type": "object",
            "properties": {
                "chapter_title": {
                    "type": "string",
                    "description": "目标章节的标题（精确匹配章节列表中的标题）"
                },
                "chapter_order": {
                    "type": "number",
                    "description": "目标章节的序号（从1开始，如第1章=1）"
                },
                "text": {
                    "type": "string",
                    "description": "该章节的大纲细节文本（核心事件、冲突推进、角色行动、伏笔铺设/回收、章节结尾钩子）"
                },
                "merge": {
                    "type": "boolean",
                    "description": "是否追加到已有内容末尾（false=覆盖，默认 false）"
                }
            },
            "required": ["text"]
        }),
    )
}

fn outline_section_definition() -> ToolDefinition {
    ToolDefinition::new(
        "set_outline_section",
        "设置或更新大纲的自由笔记分区内容（如\"一句话故事\"\"核心主题\"\"故事背景\"\"主要人物\"\"结构框架\"等）。通过 title 匹配分区标题，匹配不到则创建新分区。",
        json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "分区标题（如\"一句话故事\"\"核心主题\"\"故事背景\"\"主要人物\"\"结构框架\"等）"
                },
                "content": {
                    "type": "string",
                    "description": "分区的完整内容文本"
                },
                "merge": {
                    "type": "boolean",
                    "description": "是否追加到已有内容末尾（false=覆盖，默认 false）"
                }
            },
            "required": ["title", "content"]
        }),
    )
}

pub(crate) fn register(registry: &ToolRegistry, _db: Arc<Db>) {
    registry.register_sync(core_conflict_definition(), run_core_conflict);
    registry.register_sync(chapter_outline_definition(), run_chapter_outline);
    registry.register_sync(outline_section_definition(), run_outline_section);
}

fn run_core_conflict(args: Value, _ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "set_outline_core_conflict";
    let text = trimmed_arg(&args, "text");
    if text.is_empty() {
        return failure(TOOL, "错误：text 不能为空");
    }
    let merge = is_true(&args, "merge");
    let payload = json!({
        "field": "core_conflict",
        "text": text,
        "merge": merge,
    });
    let verb = if merge { "追加" } else { "设置" };
    success(
        TOOL,
        format!(
            "已{verb}核心冲突内容（{} 字）。内容已填入大纲编辑器。",
            text_len(&text)
        ),
    )
    .with_entity(entity(
        ToolEntityType::Outline,
        ToolEntityAction::Update,
        None,
        Some("核心冲突".to_string()),
        Some(payload),
    ))
}

fn run_chapter_outline(args: Value, _ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "set_chapter_outline";
    let text = trimmed_arg(&args, "text");
    if text.is_empty() {
        return failure(TOOL, "错误：text 不能为空");
    }
    let chapter_title = trimmed_arg(&args, "chapter_title");
    let chapter_order = args
        .get("chapter_order")
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite());
    if chapter_title.is_empty() && chapter_order.is_none() {
        return failure(TOOL, "错误：必须提供 chapter_title 或 chapter_order");
    }
    let merge = is_true(&args, "merge");
    let target = if !chapter_title.is_empty() {
        chapter_title.clone()
    } else {
        format!("第{}章", js_number_display(chapter_order.unwrap_or_default()))
    };

    let mut payload = Map::new();
    payload.insert("field".to_string(), json!("chapter_detail"));
    payload.insert("chapterTitle".to_string(), json!(chapter_title));
    insert_opt(
        &mut payload,
        "chapterOrder",
        chapter_order.map(number_value),
    );
    payload.insert("text".to_string(), json!(text));
    payload.insert("merge".to_string(), json!(merge));

    let verb = if merge { "追加" } else { "设置" };
    success(
        TOOL,
        format!(
            "已{verb}「{target}」的大纲细节（{} 字）。内容已填入大纲编辑器。",
            text_len(&text)
        ),
    )
    .with_entity(entity(
        ToolEntityType::Outline,
        ToolEntityAction::Update,
        None,
        Some(target),
        Some(Value::Object(payload)),
    ))
}

fn run_outline_section(args: Value, _ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "set_outline_section";
    let title = trimmed_arg(&args, "title");
    let content = trimmed_arg(&args, "content");
    if title.is_empty() {
        return failure(TOOL, "错误：title 不能为空");
    }
    if content.is_empty() {
        return failure(TOOL, "错误：content 不能为空");
    }
    let merge = is_true(&args, "merge");
    let payload = json!({
        "field": "section",
        "title": title,
        "content": content,
        "merge": merge,
    });
    let verb = if merge { "追加" } else { "设置" };
    success(
        TOOL,
        format!(
            "已{verb}大纲分区「{title}」的内容（{} 字）。内容已填入大纲编辑器。",
            text_len(&content)
        ),
    )
    .with_entity(entity(
        ToolEntityType::Outline,
        ToolEntityAction::Update,
        None,
        Some(title),
        Some(payload),
    ))
}

/// JS 模板字符串 `${number}` 的显示：整数不带 `.0`。
fn js_number_display(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e21 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

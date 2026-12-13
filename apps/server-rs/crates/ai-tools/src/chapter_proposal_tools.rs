//! 章节「提案」工具 —— 对应 TS `chapter-proposal-tools.ts`。
//!
//! ★ 服务端零写入：这里不修改任何章节。只把「AI 想怎么写」打包成
//!   `entity.action = propose` 返回给前端，由作者逐次确认后才真正落库。

use std::sync::Arc;

use novel_ai::{
    ToolContext, ToolDefinition, ToolEntityAction, ToolEntityType, ToolRegistry, ToolResult,
};
use novel_db::Db;
use serde_json::{json, Value};

use crate::util::{
    arg, entity, execution_failure, failure, floor_arg, slice_chars, strip_tags, success,
    text_len, trimmed_string_arg,
};

const MAX_PROPOSAL_CHARS: usize = 20_000;

#[derive(Clone, sqlx::FromRow)]
struct ChapterRow {
    id: String,
    title: String,
    content: String,
    #[sqlx(rename = "order")]
    order: i64,
}

fn definition() -> ToolDefinition {
    ToolDefinition::new(
        "propose_chapter_edit",
        "【提案，不是写入】向作者提出「这样改某一章正文」的建议。调用本工具**不会修改任何内容** —— 作者会在界面上看到提案并手动确认，确认后才会真正写入。用 chapterOrder（章节序号，从 1 开始）或 chapterTitle 指定目标章节；mode=\"append\" 表示在现有正文末尾追加，mode=\"replace\" 表示整章替换。内容请直接给最终正文（纯文本即可，系统会自动转成段落格式）。如果作者只是问意见、没让你写，就不要调这个工具，直接用文字回答。",
        json!({
            "type": "object",
            "properties": {
                "chapterOrder": { "type": "number", "description": "目标章节序号（从 1 开始）" },
                "chapterTitle": { "type": "string", "description": "目标章节标题（可模糊匹配）" },
                "mode": {
                    "type": "string",
                    "enum": ["append", "replace"],
                    "description": "append=追加到现有正文末尾（推荐）；replace=整章替换（危险，慎用）"
                },
                "content": { "type": "string", "description": "要写入的正文（纯文本）" },
                "reason": { "type": "string", "description": "一句话说明为什么这样改，会显示在确认框里" }
            },
            "required": ["content"]
        }),
    )
}

pub(crate) fn register(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(definition(), move |args, ctx| {
        let db = db.clone();
        async move { run(&db, args, ctx).await }
    });
}

async fn run(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "propose_chapter_edit";
    let content = match arg(&args, "content").and_then(Value::as_str) {
        Some(text) => text.trim().to_string(),
        None => String::new(),
    };
    if content.is_empty() {
        return failure(TOOL, "错误：content 为空，没有可提案的内容。");
    }
    let content_len = text_len(&content);
    if content_len > MAX_PROPOSAL_CHARS {
        return failure(
            TOOL,
            format!(
                "错误：提案正文 {content_len} 字，超过上限 {MAX_PROPOSAL_CHARS} 字。整章重写请分几次提案，或先告诉作者你的改写思路。"
            ),
        );
    }

    let order = floor_arg(&args, "chapterOrder");
    let title = trimmed_string_arg(&args, "chapterTitle");
    let mode = if arg(&args, "mode").and_then(Value::as_str) == Some("replace") {
        "replace"
    } else {
        "append"
    };
    let reason = arg(&args, "reason")
        .and_then(Value::as_str)
        .map(|text| slice_chars(text.trim(), 200))
        .unwrap_or_default();

    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return execution_failure(TOOL, err),
    };
    let chapters = match sqlx::query_as::<_, ChapterRow>(
        "SELECT id, title, content, \"order\" FROM chapters \
         WHERE project_id = ? AND deleted_at IS NULL ORDER BY \"order\" ASC",
    )
    .bind(&ctx.project_id)
    .fetch_all(&pool)
    .await
    {
        Ok(chapters) => chapters,
        Err(err) => return execution_failure(TOOL, err),
    };
    if chapters.is_empty() {
        return failure(
            TOOL,
            "本项目还没有章节，无法提案。请让作者先创建章节。",
        );
    }

    let mut target = order.and_then(|want| chapters.iter().find(|chapter| chapter.order == want).cloned());
    if target.is_none() && !title.is_empty() {
        target = chapters
            .iter()
            .find(|chapter| chapter.title == title)
            .cloned();
    }
    if target.is_none() && !title.is_empty() {
        target = chapters
            .iter()
            .find(|chapter| chapter.title.contains(&title) || title.contains(&chapter.title))
            .cloned();
    }
    let Some(target) = target else {
        let want = match order {
            Some(order) => format!("第 {order} 章"),
            None => format!("「{title}」"),
        };
        return failure(
            TOOL,
            format!("未找到{want}。可用 list_chapters 查看现有章节，再重新提案。"),
        );
    };

    let current_chars = text_len(strip_tags(&target.content).trim());
    let next_chars = if mode == "append" {
        current_chars + content_len
    } else {
        content_len
    };

    let mode_cn = if mode == "append" {
        "追加"
    } else {
        "整章替换"
    };
    let payload = json!({
        "chapterId": target.id,
        "chapterTitle": target.title,
        "chapterOrder": target.order,
        "mode": mode,
        "content": content,
        "reason": reason,
        "currentChars": current_chars,
        "nextChars": next_chars,
    });

    success(
        TOOL,
        format!(
            "【提案已提交，尚未写入】目标：第{}章「{}」（{mode_cn}，字数 {current_chars} → {next_chars}）。作者确认后才会真正落库。若作者未确认，正文保持原样。",
            target.order, target.title
        ),
    )
    .with_entity(entity(
        ToolEntityType::Chapter,
        ToolEntityAction::Propose,
        Some(target.id),
        Some(target.title),
        Some(payload),
    ))
}

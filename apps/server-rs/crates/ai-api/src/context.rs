//! 智能续写 / 章节分析的项目上下文构建。
//!
//! 逐字移植自 `apps/server/src/ai/context-builder.ts`：从项目库读取大纲、前三章、
//! 角色、地点、物品、伏笔、事件、参考书，拼成纯文本注入对话 prompt。
//!
//! 截断预算（与 TS 一致）：
//!   - 每类最多 50 条；
//!   - 单条字段 200 字（欲望/恐惧/弱点 80 字）；
//!   - 前三章单章 3000 字；
//!   - 单本参考书 4000 字。

use std::sync::Arc;

use novel_core::{AppError, AppResult};
use novel_db::Db;
use serde_json::Value;
use sqlx::{Row, SqlitePool};

const MAX_REF_BOOK_CHARS: usize = 4000;
const MAX_ITEMS: usize = 50;
const MAX_FIELD_LENGTH: usize = 200;
const MAX_PREV_CHAPTER_CHARS: usize = 3000;

#[derive(Debug, Clone)]
pub struct PreviousChapter {
    pub title: String,
    pub content: String,
    pub order: i64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // `has_outline` / `outline_summary` 对齐 TS ProjectContext 的公开形状。
pub struct ProjectContext {
    pub has_outline: bool,
    pub text: String,
    pub previous_chapters: Vec<PreviousChapter>,
    pub outline_summary: String,
}

fn take_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

fn value_str(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// 构建完整项目上下文。
pub async fn build_project_context(
    db: &Arc<Db>,
    project_id: &str,
    current_chapter_order: i64,
) -> AppResult<ProjectContext> {
    if project_id.is_empty() {
        return Err(AppError::bad_request("缺少 projectId"));
    }
    let pool = db
        .project_pool(project_id)
        .await
        .map_err(|err| AppError::internal(format!("打开项目库失败: {err}")))?;

    let (outline_text, outline_summary, has_outline) = collect_outline(&pool).await?;
    let (prev_text, previous_chapters) =
        collect_previous_chapters(&pool, current_chapter_order).await?;
    let characters = collect_characters(&pool).await?;
    let locations = collect_locations(&pool).await?;
    let items = collect_items(&pool).await?;
    let foreshadows = collect_foreshadows(&pool).await?;
    let events = collect_events(&pool).await?;
    let reference_books = collect_reference_books(&pool).await?;

    let mut sections = vec![outline_text, prev_text];
    for section in [
        characters,
        locations,
        items,
        foreshadows,
        events,
        reference_books,
    ] {
        if !section.is_empty() {
            sections.push(section);
        }
    }

    Ok(ProjectContext {
        has_outline,
        text: sections.join("\n\n"),
        previous_chapters,
        outline_summary,
    })
}

async fn collect_outline(
    pool: &SqlitePool,
) -> AppResult<(String, String, bool)> {
    let rows = sqlx::query(
        "SELECT type, title, description, linked_chapter_ids FROM outline_nodes \
         WHERE project_id IS NOT NULL ORDER BY \"order\" ASC",
    )
    .fetch_all(pool)
    .await?;

    if rows.is_empty() {
        return Ok(("（暂未填写大纲）".to_string(), "（空）".to_string(), false));
    }

    let limited = rows.iter().take(MAX_ITEMS);
    let mut lines = Vec::new();
    for row in limited {
        let node_type: String = row.get("type");
        let title: String = row.get("title");
        let description: Option<String> = row.try_get("description").ok().flatten();
        let linked_raw: Option<String> = row.try_get("linked_chapter_ids").ok().flatten();
        let linked_count = linked_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|value| value.as_array().map(|items| items.len()))
            .unwrap_or(0);

        let desc = description
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| format!("描述：{}", take_chars(value, MAX_FIELD_LENGTH)))
            .unwrap_or_default();
        let linked = if linked_count > 0 {
            format!("关联章节：{linked_count} 个")
        } else {
            String::new()
        };

        let mut line = format!("  [{node_type}] {title}");
        if !desc.is_empty() {
            line.push_str(&format!(" | {desc}"));
        }
        if !linked.is_empty() {
            line.push_str(&format!(" | {linked}"));
        }
        lines.push(line);
    }

    let summary_titles = rows
        .iter()
        .take(MAX_ITEMS)
        .map(|row| row.get::<String, _>("title"))
        .collect::<Vec<_>>()
        .join(" → ");
    let text = format!(
        "【大纲规划】（共 {} 个节点）\n{}",
        rows.len(),
        lines.join("\n")
    );
    let summary = format!("共 {} 个节点：{}", rows.len(), summary_titles);
    Ok((text, summary, true))
}

async fn collect_characters(pool: &SqlitePool) -> AppResult<String> {
    let rows = sqlx::query(
        "SELECT name, role, personality, appearance, speech_style, backstory, desire, fear, weakness \
         FROM characters",
    )
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }

    let mut lines = Vec::new();
    for row in rows.iter().take(MAX_ITEMS) {
        let name: String = row.get("name");
        let role: Option<String> = row.try_get("role").ok().flatten();
        let role_label = role
            .as_deref()
            .map(|role| match role {
                "protagonist" => "主角",
                "femaleLead" => "女主",
                "supporting" => "配角",
                "minor" => "路人甲",
                other => other,
            })
            .unwrap_or("")
            .to_string();

        let mut parts = vec![format!("- {name}")];
        if !role_label.is_empty() {
            parts.push(format!("[{role_label}]"));
        }
        for (column, label, limit) in [
            ("personality", "性格", MAX_FIELD_LENGTH),
            ("appearance", "外貌", MAX_FIELD_LENGTH),
            ("speech_style", "说话风格", MAX_FIELD_LENGTH),
            ("backstory", "背景", MAX_FIELD_LENGTH),
            ("desire", "欲望", 80),
            ("fear", "恐惧", 80),
            ("weakness", "弱点", 80),
        ] {
            let value: Option<String> = row.try_get(column).ok().flatten();
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                parts.push(format!("{label}：{}", take_chars(&value, limit)));
            }
        }
        lines.push(parts.join(" | "));
    }

    Ok(format!(
        "【角色设定】（共 {} 个角色）\n{}",
        rows.len(),
        lines.join("\n")
    ))
}

async fn collect_locations(pool: &SqlitePool) -> AppResult<String> {
    let rows = sqlx::query("SELECT name, world, description FROM locations")
        .fetch_all(pool)
        .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }

    let mut lines = Vec::new();
    for row in rows.iter().take(MAX_ITEMS) {
        let name: String = row.get("name");
        let world: Option<String> = row.try_get("world").ok().flatten();
        let description: Option<String> = row.try_get("description").ok().flatten();
        let mut parts = vec![format!("- {name}")];
        if let Some(world) = world.filter(|value| !value.is_empty()) {
            parts.push(format!("世界：{world}"));
        }
        if let Some(description) = description.filter(|value| !value.is_empty()) {
            parts.push(format!("描述：{}", take_chars(&description, MAX_FIELD_LENGTH)));
        }
        lines.push(parts.join(" | "));
    }

    Ok(format!(
        "【地点设定】（共 {} 个地点）\n{}",
        rows.len(),
        lines.join("\n")
    ))
}

async fn collect_items(pool: &SqlitePool) -> AppResult<String> {
    let rows = sqlx::query(
        "SELECT name, type, description, current_holders FROM items",
    )
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }

    let mut lines = Vec::new();
    for row in rows.iter().take(MAX_ITEMS) {
        let name: String = row.get("name");
        let item_type: Option<String> = row.try_get("type").ok().flatten();
        let description: Option<String> = row.try_get("description").ok().flatten();
        let holders_raw: Option<String> = row.try_get("current_holders").ok().flatten();
        let holders = holders_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|value| value.as_str().map(ToString::to_string))
            .collect::<Vec<_>>();

        let mut parts = vec![format!("- {name}")];
        if let Some(item_type) = item_type.filter(|value| !value.is_empty()) {
            parts.push(format!("类型：{item_type}"));
        }
        if let Some(description) = description.filter(|value| !value.is_empty()) {
            parts.push(format!("描述：{}", take_chars(&description, MAX_FIELD_LENGTH)));
        }
        if !holders.is_empty() {
            parts.push(format!("持有者：{}", holders.join("、")));
        }
        lines.push(parts.join(" | "));
    }

    Ok(format!(
        "【物品设定】（共 {} 个物品）\n{}",
        rows.len(),
        lines.join("\n")
    ))
}

async fn collect_foreshadows(pool: &SqlitePool) -> AppResult<String> {
    let rows = sqlx::query(
        "SELECT description, type, status, seed_chapter, payoff_chapter FROM foreshadows",
    )
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }

    let mut lines = Vec::new();
    for row in rows.iter().take(MAX_ITEMS) {
        let description: String = row.get("description");
        let foreshadow_type: String = row.get("type");
        let status: String = row.get("status");
        let seed_chapter: i64 = row.get("seed_chapter");
        let payoff_chapter: Option<i64> = row.try_get("payoff_chapter").ok().flatten();

        let type_label = match foreshadow_type.as_str() {
            "identity" => "身份",
            "motivation" => "动机",
            "relation" => "关系",
            "trauma" => "创伤",
            "turning" => "转折",
            "fate" => "命运",
            other => other,
        };
        let status_label = match status.as_str() {
            "planted" => "已播种",
            "hinted" => "已暗示",
            "payed_off" => "已回收",
            "abandoned" => "已废弃",
            other => other,
        };

        let mut parts = vec![format!(
            "- [{type_label}] {}",
            take_chars(&description, MAX_FIELD_LENGTH)
        )];
        parts.push(format!("第{seed_chapter}章播种"));
        match payoff_chapter {
            Some(chapter) if chapter != 0 => parts.push(format!("第{chapter}章回收")),
            _ => parts.push(format!("状态：{status_label}")),
        }
        lines.push(parts.join(" | "));
    }

    Ok(format!(
        "【伏笔列表】（共 {} 条）\n{}",
        rows.len(),
        lines.join("\n")
    ))
}

async fn collect_events(pool: &SqlitePool) -> AppResult<String> {
    let rows = sqlx::query("SELECT chapter, title, description FROM story_events")
        .fetch_all(pool)
        .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }

    let mut lines = Vec::new();
    for row in rows.iter().take(MAX_ITEMS) {
        let chapter: i64 = row.get("chapter");
        let title: String = row.get("title");
        let description: Option<String> = row.try_get("description").ok().flatten();
        let desc = description
            .filter(|value| !value.is_empty())
            .map(|value| format!("：{}", take_chars(&value, MAX_FIELD_LENGTH)))
            .unwrap_or_default();
        lines.push(format!("  - 第{chapter}章：{title}{desc}"));
    }

    Ok(format!(
        "【事件列表】（共 {} 个事件）\n{}",
        rows.len(),
        lines.join("\n")
    ))
}

async fn collect_reference_books(pool: &SqlitePool) -> AppResult<String> {
    let rows = sqlx::query("SELECT title, author, chapters FROM reference_books")
        .fetch_all(pool)
        .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }

    let mut lines = Vec::new();
    for row in rows.iter().take(MAX_ITEMS) {
        let title: String = row.get("title");
        let author: Option<String> = row.try_get("author").ok().flatten();
        let chapters_raw: Option<String> = row.try_get("chapters").ok().flatten();
        let chapters = chapters_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();

        let mut parts = vec![format!("- 《{title}》")];
        if let Some(author) = author.filter(|value| !value.is_empty()) {
            parts.push(format!("作者：{author}"));
        }
        parts.push(format!("章节数：{}", chapters.len()));

        let mut content_preview = String::new();
        let mut remaining = MAX_REF_BOOK_CHARS;
        for chapter in &chapters {
            if remaining == 0 {
                break;
            }
            let chapter_title = value_str(chapter, "title");
            let chapter_content = value_str(chapter, "content");
            let content_len = char_len(&chapter_content);
            let take = content_len.min(remaining);
            content_preview.push_str(&format!(
                "\n    【{chapter_title}】{}",
                take_chars(&chapter_content, take)
            ));
            remaining -= take;
        }
        if !chapters.is_empty() && char_len(&content_preview) > MAX_REF_BOOK_CHARS {
            content_preview.push_str("\n    （内容过长，已截断）");
        }
        parts.push(format!(
            "内容摘要：{}",
            if content_preview.is_empty() {
                "(空)"
            } else {
                &content_preview
            }
        ));
        lines.push(parts.join(" | "));
    }

    Ok(format!(
        "【参考书】（共 {} 本）\n{}",
        rows.len(),
        lines.join("\n\n")
    ))
}

async fn collect_previous_chapters(
    pool: &SqlitePool,
    current_chapter_order: i64,
) -> AppResult<(String, Vec<PreviousChapter>)> {
    let rows = sqlx::query(
        "SELECT title, content, \"order\" FROM chapters WHERE deleted_at IS NULL ORDER BY \"order\" ASC",
    )
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(("（暂未创建章节）".to_string(), Vec::new()));
    }

    let mut chapters: Vec<PreviousChapter> = rows
        .iter()
        .map(|row| PreviousChapter {
            title: row.get("title"),
            content: row.try_get("content").ok().flatten().unwrap_or_default(),
            order: row.get("order"),
        })
        .filter(|chapter| chapter.order < current_chapter_order)
        .collect();
    // 取最新的 3 章（按 order 升序后的最后 3 个）。
    if chapters.len() > 3 {
        chapters = chapters.split_off(chapters.len() - 3);
    }
    if chapters.is_empty() {
        return Ok(("（当前为第一章，无前文）".to_string(), Vec::new()));
    }

    let mut lines = Vec::new();
    for chapter in &chapters {
        let content = if chapter.content.is_empty() {
            "（空内容）".to_string()
        } else {
            take_chars(&chapter.content, MAX_PREV_CHAPTER_CHARS)
        };
        let trunc_msg = if char_len(&chapter.content) > MAX_PREV_CHAPTER_CHARS {
            "\n（内容过长，已截断至前 3000 字）"
        } else {
            ""
        };
        lines.push(format!(
            "--- 第{}章：{} ---\n{}{}",
            chapter.order, chapter.title, content, trunc_msg
        ));
    }

    Ok((
        format!("【前三章内容】\n{}", lines.join("\n\n")),
        chapters,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::*;

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    async fn fixture() -> (Arc<Db>, std::path::PathBuf) {
        let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "novel-ai-api-context-{}-{nanos}-{unique}",
            std::process::id()
        ));
        let projects_dir = root.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/db/drizzle");
        let db = Db::open(&root.join("main.db"), &projects_dir, &migrations)
            .await
            .unwrap();
        db.ensure_local_user().await.unwrap();
        (db, root)
    }

    #[tokio::test]
    async fn builds_all_sections_and_previous_chapters() {
        let (db, root) = fixture().await;
        sqlx::query(
            "INSERT INTO projects (id, user_id, name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind("p1")
        .bind(novel_db::LOCAL_USER_ID)
        .bind("书")
        .bind(1_i64)
        .bind(1_i64)
        .execute(db.main_pool())
        .await
        .unwrap();

        let pool = db.project_pool("p1").await.unwrap();
        for (id, title, content, order) in [
            ("c1", "第一章", "旧文一", 1_i64),
            ("c2", "第二章", "旧文二", 2_i64),
            ("c3", "第三章", "旧文三", 3_i64),
            ("c4", "第四章", "当前", 4_i64),
        ] {
            sqlx::query(
                "INSERT INTO chapters (id, project_id, title, content, \"order\", word_count, status, created_at, updated_at) \
                 VALUES (?, 'p1', ?, ?, ?, ?, 'draft', 1, 1)",
            )
            .bind(id)
            .bind(title)
            .bind(content)
            .bind(order)
            .bind(content.chars().count() as i64)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO outline_nodes (id, project_id, type, title, description, \"order\", linked_chapter_ids, tags, created_at, updated_at) \
             VALUES ('o1', 'p1', 'volume', '第一卷', '开端', 1, '[\"c1\",\"c2\"]', '[]', 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO characters (id, project_id, name, role, personality, desire, created_at, updated_at) \
             VALUES ('ch1', 'p1', '林砚', 'protagonist', '沉稳', '变强', 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO locations (id, project_id, name, world, description, created_at, updated_at) \
             VALUES ('l1', 'p1', '客栈', '江湖', '边城客栈', 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO items (id, project_id, name, type, description, current_holders, created_at, updated_at) \
             VALUES ('i1', 'p1', '玉佩', '信物', '旧玉佩', '[\"林砚\"]', 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO foreshadows (id, project_id, description, type, status, seed_chapter, created_at, updated_at) \
             VALUES ('f1', 'p1', '玉佩来历', 'identity', 'planted', 1, 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO story_events (id, project_id, title, description, chapter, created_at, updated_at) \
             VALUES ('e1', 'p1', '入城', '抵达边城', 1, 1, 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO reference_books (id, project_id, title, author, chapters, created_at, updated_at) \
             VALUES ('r1', 'p1', '参考', '某人', ?, 1, 1)",
        )
        .bind(json!([{"title": "引子", "content": "参考内容"}]).to_string())
        .execute(&pool)
        .await
        .unwrap();

        let context = build_project_context(&db, "p1", 4).await.unwrap();
        assert!(context.has_outline);
        assert!(context.text.starts_with("【大纲规划】（共 1 个节点）"));
        assert!(context.text.contains("【前三章内容】"));
        assert!(context.text.contains("--- 第1章：第一章 ---"));
        assert!(context.text.contains("--- 第2章：第二章 ---"));
        assert!(context.text.contains("--- 第3章：第三章 ---"));
        assert!(!context.text.contains("--- 第4章：第四章 ---"));
        assert!(context.text.contains("【角色设定】（共 1 个角色）"));
        assert!(context.text.contains("1. 林砚") || context.text.contains("- 林砚 | [主角]"));
        assert!(context.text.contains("持有者：林砚"));
        assert!(context.text.contains("【伏笔列表】（共 1 条）"));
        assert!(context.text.contains("第1章播种"));
        assert!(context.text.contains("【事件列表】（共 1 个事件）"));
        assert!(context.text.contains("【参考书】（共 1 本）"));
        assert_eq!(context.previous_chapters.len(), 3);
        assert_eq!(context.previous_chapters[0].order, 1);

        db.close_all().await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn empty_project_uses_placeholder_text() {
        let (db, root) = fixture().await;
        sqlx::query(
            "INSERT INTO projects (id, user_id, name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind("p2")
        .bind(novel_db::LOCAL_USER_ID)
        .bind("空书")
        .bind(1_i64)
        .bind(1_i64)
        .execute(db.main_pool())
        .await
        .unwrap();

        let context = build_project_context(&db, "p2", 0).await.unwrap();
        assert!(!context.has_outline);
        assert!(context.text.starts_with("（暂未填写大纲）"));
        assert!(context.text.contains("（暂未创建章节）"));

        db.close_all().await;
        let _ = std::fs::remove_dir_all(root);
    }
}

//! 只读工具 —— 对应 TS `apps/server/src/ai/tools/read-tools.ts`。
//!
//! 安全边界与 TS 一致：只查询、不写库；所有查询都绑定
//! [`ToolContext::project_id`]，不访问项目库之外的数据。

// 行结构里保留了 SELECT 出的部分列（与 TS 模型字段一一对应），
// 其中少数当前输出格式未用到；不要为消除告警而删掉查询列。
#![allow(dead_code)]

use std::sync::Arc;

use novel_ai::{ToolContext, ToolDefinition, ToolRegistry, ToolResult};
use novel_db::Db;
use serde_json::{json, Value};
use sqlx::{FromRow, SqlitePool};

use crate::util::{
    clip, fields, floor_or_arg, html_to_text, one_line, slice_chars, success, text_len,
    trimmed_string_arg, LIST_LIMIT, MAX_ITEM_CHARS, MAX_RESULT_CHARS,
};

// ---- 行结构 ----

#[derive(Debug, Clone, FromRow)]
struct ChapterRow {
    id: String,
    title: String,
    content: String,
    #[sqlx(rename = "order")]
    order: i64,
    word_count: i64,
    status: String,
}

#[derive(Debug, FromRow)]
struct CharacterRow {
    id: String,
    name: String,
    aliases: Option<String>,
    role: Option<String>,
    desire: Option<String>,
    fear: Option<String>,
    belief: Option<String>,
    weakness: Option<String>,
    appearance: Option<String>,
    personality: Option<String>,
    backstory: Option<String>,
    speech_style: Option<String>,
}

#[derive(Debug, FromRow)]
struct LocationRow {
    id: String,
    name: String,
    description: Option<String>,
}

#[derive(Debug, FromRow)]
struct ItemRow {
    id: String,
    name: String,
    #[sqlx(rename = "type")]
    item_type: Option<String>,
    description: Option<String>,
}

#[derive(Debug, FromRow)]
struct ForeshadowRow {
    id: String,
    description: String,
    #[sqlx(rename = "type")]
    foreshadow_type: String,
    status: String,
    seed_chapter: i64,
    payoff_chapter: Option<i64>,
}

#[derive(Debug, FromRow)]
struct EventRow {
    id: String,
    title: String,
    description: Option<String>,
    chapter: i64,
}

#[derive(Debug, FromRow)]
struct OutlineRow {
    id: String,
    title: String,
    description: Option<String>,
    #[sqlx(rename = "order")]
    order: i64,
}

#[derive(Debug, Clone, FromRow)]
struct ReferenceRow {
    id: String,
    title: String,
    author: Option<String>,
    content: String,
    chapters: Option<String>,
}

#[derive(Debug, FromRow)]
struct NoteRow {
    id: String,
    title: Option<String>,
    content: String,
}

// ---- 载入函数（对应各 service 的 list*/get*） ----

async fn load_chapters(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<ChapterRow>> {
    Ok(sqlx::query_as::<_, ChapterRow>(
        "SELECT id, title, content, \"order\", word_count, status FROM chapters \
         WHERE project_id = ? AND deleted_at IS NULL ORDER BY \"order\" ASC",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_characters(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<CharacterRow>> {
    Ok(sqlx::query_as::<_, CharacterRow>(
        "SELECT id, name, aliases, role, desire, fear, belief, weakness, appearance, \
                personality, backstory, speech_style FROM characters WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_locations(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<LocationRow>> {
    Ok(sqlx::query_as::<_, LocationRow>(
        "SELECT id, name, description FROM locations WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_items(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<ItemRow>> {
    Ok(sqlx::query_as::<_, ItemRow>(
        "SELECT id, name, \"type\", description FROM items WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_foreshadows(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<ForeshadowRow>> {
    Ok(sqlx::query_as::<_, ForeshadowRow>(
        "SELECT id, description, \"type\", status, seed_chapter, payoff_chapter \
         FROM foreshadows WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_events(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<EventRow>> {
    Ok(sqlx::query_as::<_, EventRow>(
        "SELECT id, title, description, chapter FROM story_events WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_outline(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<OutlineRow>> {
    Ok(sqlx::query_as::<_, OutlineRow>(
        "SELECT id, title, description, \"order\" FROM outline_nodes \
         WHERE project_id = ? ORDER BY \"order\" ASC",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn load_reference_books(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<ReferenceRow>> {
    Ok(sqlx::query_as::<_, ReferenceRow>(
        "SELECT id, title, author, content, chapters FROM reference_books WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

async fn get_reference_book(
    pool: &SqlitePool,
    project_id: &str,
    id: &str,
) -> anyhow::Result<Option<ReferenceRow>> {
    Ok(sqlx::query_as::<_, ReferenceRow>(
        "SELECT id, title, author, content, chapters FROM reference_books \
         WHERE id = ? AND project_id = ?",
    )
    .bind(id)
    .bind(project_id)
    .fetch_optional(pool)
    .await?)
}

async fn load_notes(pool: &SqlitePool, project_id: &str) -> anyhow::Result<Vec<NoteRow>> {
    Ok(sqlx::query_as::<_, NoteRow>(
        "SELECT id, title, content FROM notes WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?)
}

// ---- 公共格式化 ----

fn parse_json_array(raw: Option<&String>) -> Vec<Value> {
    raw.and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
}

fn aliases_of(row: &CharacterRow) -> Vec<String> {
    parse_json_array(row.aliases.as_ref())
        .iter()
        .filter_map(|value| value.as_str().map(ToString::to_string))
        .collect()
}

fn reference_sections(row: &ReferenceRow) -> Vec<RefSection> {
    row.chapters
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Vec<RefSection>>(raw).ok())
        .unwrap_or_default()
}

#[derive(Debug, Default, serde::Deserialize)]
struct RefSection {
    #[serde(default)]
    title: String,
    #[serde(default)]
    content: String,
}

const ROLE_CN: &[(&str, &str)] = &[
    ("protagonist", "主角"),
    ("femaleLead", "女主"),
    ("supporting", "配角"),
    ("minor", "龙套"),
];

fn role_cn(role: &str) -> &str {
    ROLE_CN
        .iter()
        .find(|(key, _)| *key == role)
        .map(|(_, label)| *label)
        .unwrap_or(role)
}

const STATUS_CN: &[(&str, &str)] = &[
    ("planted", "已播种"),
    ("hinted", "已暗示"),
    ("recovered", "已回收"),
];

fn status_cn(status: &str) -> &str {
    STATUS_CN
        .iter()
        .find(|(key, _)| *key == status)
        .map(|(_, label)| *label)
        .unwrap_or(status)
}

/// TS `names` 辅助函数：前 N 个名称用「、」连接，超出时追加总数。
fn names(items: &[String], preview: usize, total: usize) -> String {
    let mut out = items
        .iter()
        .take(preview)
        .filter(|name| !name.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("、");
    if total > preview {
        out.push_str(&format!("…（共 {total}）"));
    }
    out
}

// ---- 工具注册 ----

pub(crate) fn register(registry: &ToolRegistry, db: Arc<Db>) {
    register_list_project_assets(registry, db.clone());
    register_list_chapters(registry, db.clone());
    register_read_chapter(registry, db.clone());
    register_list_characters(registry, db.clone());
    register_list_locations(registry, db.clone());
    register_list_items(registry, db.clone());
    register_list_foreshadows(registry, db.clone());
    register_list_events(registry, db.clone());
    register_list_outline(registry, db.clone());
    register_list_reference_books(registry, db.clone());
    register_read_reference_book(registry, db.clone());
    register_list_notes(registry, db);
}

fn tool_list_project_assets() -> ToolDefinition {
    ToolDefinition::new(
        "list_project_assets",
        "列出当前项目的全部资料概况（章节数、角色数、地点数、物品数、伏笔数、事件数、大纲节点数、参考书数、笔记数），每类附带名称清单。当你不确定项目里有什么、该查哪一类时，先调这个。不返回正文。",
        json!({
            "type": "object",
            "properties": {
                "previewCount": {
                    "type": "number",
                    "description": "每类最多列出几个名称（默认 12，最多 40）"
                }
            }
        }),
    )
}

fn register_list_project_assets(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_project_assets(), move |args, ctx| {
        let db = db.clone();
        async move { run_list_project_assets(&db, args, ctx).await }
    });
}

async fn run_list_project_assets(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    let preview = floor_or_arg(&args, "previewCount", 12).clamp(1, 40) as usize;
    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return crate::util::execution_failure("list_project_assets", err),
    };

    let (chapters, characters, locations, items, foreshadows, events, outlines, refs, notes) = tokio::join!(
        load_chapters(&pool, &ctx.project_id),
        load_characters(&pool, &ctx.project_id),
        load_locations(&pool, &ctx.project_id),
        load_items(&pool, &ctx.project_id),
        load_foreshadows(&pool, &ctx.project_id),
        load_events(&pool, &ctx.project_id),
        load_outline(&pool, &ctx.project_id),
        load_reference_books(&pool, &ctx.project_id),
        load_notes(&pool, &ctx.project_id),
    );

    macro_rules! unwrap_or_fail {
        ($result:expr) => {
            match $result {
                Ok(value) => value,
                Err(err) => return crate::util::execution_failure("list_project_assets", err),
            }
        };
    }
    let chapters = unwrap_or_fail!(chapters);
    let characters = unwrap_or_fail!(characters);
    let locations = unwrap_or_fail!(locations);
    let items = unwrap_or_fail!(items);
    let foreshadows = unwrap_or_fail!(foreshadows);
    let events = unwrap_or_fail!(events);
    let outlines = unwrap_or_fail!(outlines);
    let refs = unwrap_or_fail!(refs);
    let notes = unwrap_or_fail!(notes);

    let chapter_names: Vec<String> = chapters
        .iter()
        .map(|chapter| format!("{}.{}", chapter.order, chapter.title))
        .collect();
    let character_names: Vec<String> = characters.iter().map(|c| c.name.clone()).collect();
    let location_names: Vec<String> = locations.iter().map(|l| l.name.clone()).collect();
    let item_names: Vec<String> = items.iter().map(|i| i.name.clone()).collect();
    let foreshadow_names: Vec<String> = foreshadows
        .iter()
        .map(|f| slice_chars(&one_line(Some(&f.description)), 20))
        .collect();
    let event_names: Vec<String> = events
        .iter()
        .map(|e| slice_chars(&one_line(Some(&e.title)), 20))
        .collect();
    let ref_names: Vec<String> = refs
        .iter()
        .map(|book| {
            let sections = reference_sections(book).len();
            let suffix = if sections > 0 {
                format!("({sections}节)")
            } else {
                String::new()
            };
            format!("《{}》{suffix}", book.title)
        })
        .collect();
    let note_names: Vec<String> = notes
        .iter()
        .map(|note| slice_chars(&one_line(note.title.as_deref()), 20))
        .collect();

    let chapter_suffix = if chapters.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&chapter_names, preview, chapters.len()))
    };
    let character_suffix = if characters.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&character_names, preview, characters.len()))
    };
    let location_suffix = if locations.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&location_names, preview, locations.len()))
    };
    let item_suffix = if items.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&item_names, preview, items.len()))
    };
    let foreshadow_suffix = if foreshadows.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&foreshadow_names, preview, foreshadows.len()))
    };
    let event_suffix = if events.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&event_names, preview, events.len()))
    };
    let ref_suffix = if refs.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&ref_names, preview, refs.len()))
    };
    let note_suffix = if notes.is_empty() {
        String::new()
    } else {
        format!("：{}", names(&note_names, preview, notes.len()))
    };

    let lines = [
        "【项目资料概况】".to_string(),
        format!("章节 {} 章{}", chapters.len(), chapter_suffix),
        format!("角色 {} 位{}", characters.len(), character_suffix),
        format!("地点 {} 处{}", locations.len(), location_suffix),
        format!("物品 {} 件{}", items.len(), item_suffix),
        format!("伏笔 {} 条{}", foreshadows.len(), foreshadow_suffix),
        format!("事件 {} 个{}", events.len(), event_suffix),
        format!("大纲节点 {} 个", outlines.len()),
        format!("参考书 {} 本{}", refs.len(), ref_suffix),
        format!("笔记 {} 条{}", notes.len(), note_suffix),
        String::new(),
        "提示：要读具体内容，分别用 read_chapter / list_characters / read_reference_book / list_notes 等工具。"
            .to_string(),
    ];
    success("list_project_assets", clip(&lines.join("\n"), MAX_RESULT_CHARS))
}

fn tool_list_chapters() -> ToolDefinition {
    ToolDefinition::new(
        "list_chapters",
        "列出当前项目的全部章节（序号、标题、字数、状态），不含正文。用于了解全书结构与进度。",
        json!({ "type": "object", "properties": {} }),
    )
}

fn register_list_chapters(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_chapters(), move |_args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_chapters", err),
            };
            match load_chapters(&pool, &ctx.project_id).await {
                Ok(chapters) => list_chapters_result(chapters),
                Err(err) => crate::util::execution_failure("list_chapters", err),
            }
        }
    });
}

fn list_chapters_result(chapters: Vec<ChapterRow>) -> ToolResult {
    if chapters.is_empty() {
        return success("list_chapters", "本项目暂无章节。");
    }
    let total = chapters.len();
    let lines = chapters
        .iter()
        .take(LIST_LIMIT)
        .map(|chapter| {
            let status = if chapter.status.is_empty() {
                String::new()
            } else {
                format!("，{}", chapter.status)
            };
            format!(
                "{}. {}（{} 字{}）",
                chapter.order, chapter.title, chapter.word_count, status
            )
        })
        .collect::<Vec<_>>();
    success(
        "list_chapters",
        clip(&format!("共 {total} 章：\n{}", lines.join("\n")), MAX_RESULT_CHARS),
    )
}

fn tool_read_chapter() -> ToolDefinition {
    ToolDefinition::new(
        "read_chapter",
        "读取当前项目中某一章的正文。用 chapterOrder（章节序号，从 1 开始）或 chapterTitle（标题）指定目标，两者都可用，序号优先。返回纯文本（已去掉 HTML 标签）。",
        json!({
            "type": "object",
            "properties": {
                "chapterOrder": { "type": "number", "description": "章节序号（从 1 开始）" },
                "chapterTitle": { "type": "string", "description": "章节标题（可模糊匹配）" }
            }
        }),
    )
}

fn register_read_chapter(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_read_chapter(), move |args, ctx| {
        let db = db.clone();
        async move { run_read_chapter(&db, args, ctx).await }
    });
}

async fn run_read_chapter(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    let order = crate::util::floor_arg(&args, "chapterOrder");
    let title = trimmed_string_arg(&args, "chapterTitle");

    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return crate::util::execution_failure("read_chapter", err),
    };
    let chapters = match load_chapters(&pool, &ctx.project_id).await {
        Ok(chapters) => chapters,
        Err(err) => return crate::util::execution_failure("read_chapter", err),
    };
    if chapters.is_empty() {
        return success("read_chapter", "本项目暂无章节。");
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
        return crate::util::failure(
            "read_chapter",
            format!("未找到{want}。可用 list_chapters 先看有哪些章。"),
        );
    };

    let text = html_to_text(&target.content);
    let body = if text.trim().is_empty() {
        "（本章尚无正文）".to_string()
    } else {
        text
    };
    let result = format!(
        "【第{}章 {}】（{} 字）\n\n{}",
        target.order, target.title, target.word_count, body
    );
    success(
        "read_chapter",
        clip(&result, MAX_ITEM_CHARS * 3),
    )
}

fn tool_list_characters() -> ToolDefinition {
    ToolDefinition::new(
        "list_characters",
        "列出当前项目的角色设定（姓名、定位、欲望、恐惧、信念、性格、说话风格、背景）。这是查「人物是谁、什么性格、想什么」的首选工具。",
        json!({
            "type": "object",
            "properties": {
                "role": {
                    "type": "string",
                    "enum": ["protagonist", "femaleLead", "supporting", "minor"],
                    "description": "只看某一类角色（可选）"
                }
            }
        }),
    )
}

fn register_list_characters(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_characters(), move |args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_characters", err),
            };
            let characters = match load_characters(&pool, &ctx.project_id).await {
                Ok(value) => value,
                Err(err) => return crate::util::execution_failure("list_characters", err),
            };
            list_characters_result(characters, &args)
        }
    });
}

fn list_characters_result(characters: Vec<CharacterRow>, args: &Value) -> ToolResult {
    if characters.is_empty() {
        return success("list_characters", "本项目暂无角色设定。");
    }
    let role = args.get("role").and_then(Value::as_str).unwrap_or("");
    let characters: Vec<CharacterRow> = if role.is_empty() {
        characters
    } else {
        characters
            .into_iter()
            .filter(|character| character.role.as_deref() == Some(role))
            .collect()
    };
    if characters.is_empty() {
        return success(
            "list_characters",
            format!("本项目暂无定位为 {role} 的角色。"),
        );
    }

    let lines = characters
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, character)| {
            let head = match character.role.as_deref().filter(|role| !role.is_empty()) {
                Some(role) => format!("{}. {}（{}）", index + 1, character.name, role_cn(role)),
                None => format!("{}. {}", index + 1, character.name),
            };
            let body = fields(&[
                ("别名", Some(aliases_of(character).join("/"))),
                ("欲望", character.desire.clone()),
                ("恐惧", character.fear.clone()),
                ("信念", character.belief.clone()),
                ("弱点", character.weakness.clone()),
                ("外貌", character.appearance.clone()),
                ("性格", character.personality.clone()),
                ("说话风格", character.speech_style.clone()),
                ("背景", character.backstory.clone()),
            ]);
            if body.is_empty() {
                head
            } else {
                format!("{head}\n   {body}")
            }
        })
        .collect::<Vec<_>>();

    success(
        "list_characters",
        clip(
            &format!("【角色设定】共 {} 位\n{}", characters.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_list_locations() -> ToolDefinition {
    ToolDefinition::new(
        "list_locations",
        "列出当前项目的地点设定（名称、描述、类型、所属区域）。",
        json!({ "type": "object", "properties": {} }),
    )
}

fn register_list_locations(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_locations(), move |_args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_locations", err),
            };
            match load_locations(&pool, &ctx.project_id).await {
                Ok(locations) => list_locations_result(locations),
                Err(err) => crate::util::execution_failure("list_locations", err),
            }
        }
    });
}

fn list_locations_result(locations: Vec<LocationRow>) -> ToolResult {
    if locations.is_empty() {
        return success("list_locations", "本项目暂无地点设定。");
    }
    let lines = locations
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, location)| {
            // TS 读取的 type / region 在当前模型上不存在，保持同样的输出（只显示描述）。
            let body = fields(&[
                ("类型", None),
                ("描述", location.description.clone()),
                ("区域", None),
            ]);
            if body.is_empty() {
                format!("{}. {}", index + 1, location.name)
            } else {
                format!("{}. {}\n   {body}", index + 1, location.name)
            }
        })
        .collect::<Vec<_>>();
    success(
        "list_locations",
        clip(
            &format!("【地点设定】共 {} 处\n{}", locations.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_list_items() -> ToolDefinition {
    ToolDefinition::new(
        "list_items",
        "列出当前项目的物品设定（名称、描述、类型、归属）。",
        json!({ "type": "object", "properties": {} }),
    )
}

fn register_list_items(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_items(), move |_args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_items", err),
            };
            match load_items(&pool, &ctx.project_id).await {
                Ok(items) => list_items_result(items),
                Err(err) => crate::util::execution_failure("list_items", err),
            }
        }
    });
}

fn list_items_result(items: Vec<ItemRow>) -> ToolResult {
    if items.is_empty() {
        return success("list_items", "本项目暂无物品设定。");
    }
    let lines = items
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, item)| {
            // TS 读取的 owner 在当前模型上不存在，保持同样的输出。
            let body = fields(&[
                ("类型", item.item_type.clone()),
                ("描述", item.description.clone()),
                ("归属", None),
            ]);
            if body.is_empty() {
                format!("{}. {}", index + 1, item.name)
            } else {
                format!("{}. {}\n   {body}", index + 1, item.name)
            }
        })
        .collect::<Vec<_>>();
    success(
        "list_items",
        clip(
            &format!("【物品设定】共 {} 件\n{}", items.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_list_foreshadows() -> ToolDefinition {
    ToolDefinition::new(
        "list_foreshadows",
        "列出当前项目的伏笔（内容、状态：已播种/已暗示/已回收、埋设章节、回收章节）。写新章节前查这个，避免提前回收或忘了回收。",
        json!({
            "type": "object",
            "properties": {
                "status": {
                    "type": "string",
                    "enum": ["planted", "hinted", "recovered"],
                    "description": "只看某个状态（可选）"
                }
            }
        }),
    )
}

fn register_list_foreshadows(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_foreshadows(), move |args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_foreshadows", err),
            };
            let foreshadows = match load_foreshadows(&pool, &ctx.project_id).await {
                Ok(value) => value,
                Err(err) => return crate::util::execution_failure("list_foreshadows", err),
            };
            list_foreshadows_result(foreshadows, &args)
        }
    });
}

fn list_foreshadows_result(foreshadows: Vec<ForeshadowRow>, args: &Value) -> ToolResult {
    if foreshadows.is_empty() {
        return success("list_foreshadows", "本项目暂无伏笔。");
    }
    let status = args.get("status").and_then(Value::as_str).unwrap_or("");
    let foreshadows: Vec<ForeshadowRow> = if status.is_empty() {
        foreshadows
    } else {
        foreshadows
            .into_iter()
            .filter(|foreshadow| foreshadow.status == status)
            .collect()
    };
    if foreshadows.is_empty() {
        return success(
            "list_foreshadows",
            format!("本项目暂无状态为 {status} 的伏笔。"),
        );
    }

    let lines = foreshadows
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, foreshadow)| {
            // TS 读取 plantedChapter / recoveredChapter / content；当前模型里对应字段
            // 不存在（真实列是 seedChapter / payoffChapter / description），
            // 这里保持与 TS 输出一致：只展示 description 与 status/type。
            let body = fields(&[
                ("状态", Some(status_cn(&foreshadow.status).to_string())),
                ("埋设", None),
                ("回收", None),
                ("类型", Some(foreshadow.foreshadow_type.clone())),
            ]);
            let text = one_line(Some(&foreshadow.description));
            if body.is_empty() {
                format!("{}. {text}", index + 1)
            } else {
                format!("{}. {text}\n   {body}", index + 1)
            }
        })
        .collect::<Vec<_>>();
    success(
        "list_foreshadows",
        clip(
            &format!("【伏笔】共 {} 条\n{}", foreshadows.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_list_events() -> ToolDefinition {
    ToolDefinition::new(
        "list_events",
        "列出当前项目的剧情事件（标题、摘要、发生章节）。用于回顾「已经发生了什么」。",
        json!({ "type": "object", "properties": {} }),
    )
}

fn register_list_events(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_events(), move |_args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_events", err),
            };
            match load_events(&pool, &ctx.project_id).await {
                Ok(events) => list_events_result(events),
                Err(err) => crate::util::execution_failure("list_events", err),
            }
        }
    });
}

fn list_events_result(events: Vec<EventRow>) -> ToolResult {
    if events.is_empty() {
        return success("list_events", "本项目暂无剧情事件。");
    }
    let lines = events
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, event)| {
            // TS 读取 summary / chapterOrder（模型中不存在），保持同样输出。
            let body = fields(&[("摘要", None), ("章节", None)]);
            let title = if one_line(Some(&event.title)).is_empty() {
                "(无标题)".to_string()
            } else {
                one_line(Some(&event.title))
            };
            if body.is_empty() {
                format!("{}. {title}", index + 1)
            } else {
                format!("{}. {title}\n   {body}", index + 1)
            }
        })
        .collect::<Vec<_>>();
    success(
        "list_events",
        clip(
            &format!("【剧情事件】共 {} 个\n{}", events.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_list_outline() -> ToolDefinition {
    ToolDefinition::new(
        "list_outline",
        "列出当前项目的大纲节点（层级、标题、内容摘要）。用于确认全书走向与当前章节该写什么。",
        json!({
            "type": "object",
            "properties": {
                "limit": { "type": "number", "description": "最多返回几个节点（默认 40，最多 100）" }
            }
        }),
    )
}

fn register_list_outline(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_outline(), move |args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_outline", err),
            };
            let nodes = match load_outline(&pool, &ctx.project_id).await {
                Ok(value) => value,
                Err(err) => return crate::util::execution_failure("list_outline", err),
            };
            list_outline_result(nodes, &args)
        }
    });
}

fn list_outline_result(nodes: Vec<OutlineRow>, args: &Value) -> ToolResult {
    if nodes.is_empty() {
        return success("list_outline", "本项目暂无大纲。");
    }
    let limit = floor_or_arg(args, "limit", 40).clamp(1, 100) as usize;
    let lines = nodes
        .iter()
        .take(limit)
        .enumerate()
        .map(|(index, node)| {
            // TS 读取 content / summary / level（模型中不存在；真实列是 description）。
            // 保持与 TS 输出一致：不展示描述、不缩进。
            let body = String::new();
            let title = if one_line(Some(&node.title)).is_empty() {
                "(无标题)".to_string()
            } else {
                one_line(Some(&node.title))
            };
            if body.is_empty() {
                format!("{}. {title}", index + 1)
            } else {
                format!("{}. {title}：{body}", index + 1)
            }
        })
        .collect::<Vec<_>>();
    let suffix = if nodes.len() > limit {
        format!("（仅列前 {limit} 个）")
    } else {
        String::new()
    };
    success(
        "list_outline",
        clip(
            &format!(
                "【大纲】共 {} 个节点{suffix}\n{}",
                nodes.len(),
                lines.join("\n")
            ),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_list_reference_books() -> ToolDefinition {
    ToolDefinition::new(
        "list_reference_books",
        "列出当前项目的参考书（书名、作者、分节数）。要看具体内容用 read_reference_book。",
        json!({ "type": "object", "properties": {} }),
    )
}

fn register_list_reference_books(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_reference_books(), move |_args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_reference_books", err),
            };
            match load_reference_books(&pool, &ctx.project_id).await {
                Ok(books) => list_reference_books_result(books),
                Err(err) => crate::util::execution_failure("list_reference_books", err),
            }
        }
    });
}

fn list_reference_books_result(books: Vec<ReferenceRow>) -> ToolResult {
    if books.is_empty() {
        return success("list_reference_books", "本项目暂无参考书。");
    }
    let lines = books
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, book)| {
            let sections = reference_sections(book).len();
            let author = book
                .author
                .as_deref()
                .filter(|author| !author.is_empty())
                .map(|author| format!(" · {author}"))
                .unwrap_or_default();
            let detail = if sections > 0 {
                format!("（{sections} 节）")
            } else {
                format!("（{} 字）", text_len(&book.content))
            };
            format!("{}. 《{}》{author}{detail}", index + 1, book.title)
        })
        .collect::<Vec<_>>();
    success(
        "list_reference_books",
        clip(
            &format!("【参考书】共 {} 本\n{}", books.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

fn tool_read_reference_book() -> ToolDefinition {
    ToolDefinition::new(
        "read_reference_book",
        "读取一本参考书的内容。可用 bookTitle（书名，可模糊匹配）或 bookId 指定。可用 sectionIndex（第几节，从 0 开始）只读某一节；不给则读开头部分。单次返回有字数上限，超长会明确标注截断。",
        json!({
            "type": "object",
            "properties": {
                "bookTitle": { "type": "string", "description": "书名（可模糊匹配）" },
                "bookId": { "type": "string", "description": "参考书 id（精确）" },
                "sectionIndex": { "type": "number", "description": "第几节（从 0 开始，可选）" }
            }
        }),
    )
}

fn register_read_reference_book(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_read_reference_book(), move |args, ctx| {
        let db = db.clone();
        async move { run_read_reference_book(&db, args, ctx).await }
    });
}

async fn run_read_reference_book(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    let book_id = trimmed_string_arg(&args, "bookId");
    let book_title = trimmed_string_arg(&args, "bookTitle");
    let section_index = crate::util::floor_arg(&args, "sectionIndex");

    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return crate::util::execution_failure("read_reference_book", err),
    };

    let mut book = None;
    if !book_id.is_empty() {
        match get_reference_book(&pool, &ctx.project_id, &book_id).await {
            Ok(found) => book = found,
            Err(err) => return crate::util::execution_failure("read_reference_book", err),
        }
    }
    if book.is_none() {
        let books = match load_reference_books(&pool, &ctx.project_id).await {
            Ok(books) => books,
            Err(err) => return crate::util::execution_failure("read_reference_book", err),
        };
        if books.is_empty() {
            return success("read_reference_book", "本项目暂无参考书。");
        }
        if !book_title.is_empty() {
            book = books
                .iter()
                .find(|book| book.title == book_title)
                .cloned()
                .or_else(|| {
                    books
                        .iter()
                        .find(|book| {
                            book.title.contains(&book_title) || book_title.contains(&book.title)
                        })
                        .cloned()
                });
        }
        if book.is_none() {
            let label = if book_title.is_empty() {
                String::new()
            } else {
                format!("「{book_title}」")
            };
            return crate::util::failure(
                "read_reference_book",
                format!("未找到参考书{label}。可用 list_reference_books 看有哪些。"),
            );
        }
    }
    let book = book.expect("book checked above");
    let sections = reference_sections(&book);

    if let Some(section_index) = section_index {
        if !sections.is_empty() {
            let len = sections.len() as i64;
            if section_index < 0 || section_index >= len {
                return crate::util::failure(
                    "read_reference_book",
                    format!(
                        "《{}》只有 {len} 节（下标 0~{}），sectionIndex={section_index} 越界。",
                        book.title,
                        len - 1
                    ),
                );
            }
            let section = &sections[section_index as usize];
            let result = format!(
                "《{}》第 {section_index} 节【{}】\n\n{}",
                book.title, section.title, section.content
            );
            return success("read_reference_book", clip(&result, MAX_ITEM_CHARS));
        }
    }

    if !sections.is_empty() {
        let take = sections.len().min(5);
        let parts = sections
            .iter()
            .take(take)
            .enumerate()
            .map(|(index, section)| {
                format!(
                    "【{index}. {}】\n{}",
                    section.title,
                    slice_chars(&section.content, MAX_ITEM_CHARS)
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let result = format!(
            "《{}》共 {} 节，下面是前 {take} 节（要看其余节请传 sectionIndex）：\n\n{parts}",
            book.title,
            sections.len()
        );
        return success("read_reference_book", clip(&result, MAX_RESULT_CHARS));
    }

    let body = book.content.trim();
    if body.is_empty() {
        return success(
            "read_reference_book",
            format!("《{}》没有内容。", book.title),
        );
    }
    let result = format!("《{}》\n\n{body}", book.title);
    success("read_reference_book", clip(&result, MAX_ITEM_CHARS * 2))
}

fn tool_list_notes() -> ToolDefinition {
    ToolDefinition::new(
        "list_notes",
        "列出当前项目的笔记（标题、内容摘要）。作者的随手记录、灵感、待办常在这里。",
        json!({ "type": "object", "properties": {} }),
    )
}

fn register_list_notes(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(tool_list_notes(), move |_args, ctx| {
        let db = db.clone();
        async move {
            let pool = match db.project_pool(&ctx.project_id).await {
                Ok(pool) => pool,
                Err(err) => return crate::util::execution_failure("list_notes", err),
            };
            match load_notes(&pool, &ctx.project_id).await {
                Ok(notes) => list_notes_result(notes),
                Err(err) => crate::util::execution_failure("list_notes", err),
            }
        }
    });
}

fn list_notes_result(notes: Vec<NoteRow>) -> ToolResult {
    if notes.is_empty() {
        return success("list_notes", "本项目暂无笔记。");
    }
    let lines = notes
        .iter()
        .take(LIST_LIMIT)
        .enumerate()
        .map(|(index, note)| {
            let title = if one_line(note.title.as_deref()).is_empty() {
                "(无标题)".to_string()
            } else {
                one_line(note.title.as_deref())
            };
            let body = slice_chars(&one_line(Some(&note.content)), 200);
            if body.is_empty() {
                format!("{}. {title}", index + 1)
            } else {
                format!("{}. {title}：{body}", index + 1)
            }
        })
        .collect::<Vec<_>>();
    success(
        "list_notes",
        clip(
            &format!("【笔记】共 {} 条\n{}", notes.len(), lines.join("\n")),
            MAX_RESULT_CHARS,
        ),
    )
}

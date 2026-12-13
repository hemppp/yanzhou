//! 伏笔工具 —— 对应 TS `foreshadow-tools.ts`。

use std::sync::Arc;

use novel_ai::{ToolContext, ToolDefinition, ToolEntityAction, ToolEntityType, ToolRegistry, ToolResult};
use novel_db::{now_sec, Db};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::util::{
    arg, entity_basic, execution_failure, failure, js_number, js_string, json_array_arg,
    opt_string_arg, success, trimmed_arg,
};

fn create_definition() -> ToolDefinition {
    ToolDefinition::new(
        "create_foreshadow",
        "创建一个新伏笔。伏笔是预先埋下的线索，后续可回收形成反转或揭示。必填字段为 description、type、seedChapter。",
        json!({
            "type": "object",
            "properties": {
                "description": { "type": "string", "description": "伏笔的一句话描述（必填）" },
                "type": {
                    "type": "string",
                    "enum": ["identity", "motivation", "relation", "trauma", "turning", "fate"],
                    "description": "伏笔类型：identity=身份, motivation=动机, relation=关系, trauma=创伤, turning=转折, fate=命运（必填）"
                },
                "seedChapter": { "type": "integer", "minimum": 1, "description": "播种章节序号（必填，1-based）" },
                "seedText": { "type": "string", "description": "播种位置的文字描述" },
                "status": {
                    "type": "string",
                    "enum": ["planted", "hinted", "payed_off", "abandoned"],
                    "description": "初始状态，默认 planted"
                },
                "relatedCharacters": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "关联角色 ID 列表"
                },
                "relatedItems": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "关联物品 ID 列表"
                },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "标签列表"
                }
            },
            "required": ["description", "type", "seedChapter"]
        }),
    )
}

fn update_definition() -> ToolDefinition {
    ToolDefinition::new(
        "update_foreshadow",
        "更新现有伏笔。必须提供 id 或通过 description 模糊匹配。常用于更新状态（如 planted→payed_off）或补充 payoffChapter。",
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "伏笔 ID（优先使用）" },
                "description": { "type": "string", "description": "伏笔描述（用于模糊匹配，若无 id）" },
                "newDescription": { "type": "string", "description": "修改后的描述" },
                "status": {
                    "type": "string",
                    "enum": ["planted", "hinted", "payed_off", "abandoned"],
                    "description": "新状态"
                },
                "payoffChapter": { "type": "integer", "minimum": 1, "description": "回收章节序号（设为 0 或 null 表示取消回收）" },
                "payoffText": { "type": "string", "description": "回收位置的文字描述" },
                "type": {
                    "type": "string",
                    "enum": ["identity", "motivation", "relation", "trauma", "turning", "fate"],
                    "description": "伏笔类型"
                },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "标签列表（整体替换）"
                }
            }
        }),
    )
}

pub(crate) fn register(registry: &ToolRegistry, db: Arc<Db>) {
    registry.register_fn(create_definition(), {
        let db = db.clone();
        move |args, ctx| {
            let db = db.clone();
            async move { run_create(&db, args, ctx).await }
        }
    });
    registry.register_fn(update_definition(), move |args, ctx| {
        let db = db.clone();
        async move { run_update(&db, args, ctx).await }
    });
}

async fn run_create(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "create_foreshadow";
    let description = trimmed_arg(&args, "description");
    if description.is_empty() {
        return failure(TOOL, "错误：description 不能为空");
    }
    if matches!(arg(&args, "seedChapter"), None | Some(Value::Null)) {
        return failure(TOOL, "错误：seedChapter 不能为空");
    }
    let seed_chapter = arg(&args, "seedChapter")
        .and_then(js_number)
        .unwrap_or(0.0) as i64;
    let foreshadow_type = opt_string_arg(&args, "type").unwrap_or_default();
    let status = opt_string_arg(&args, "status").unwrap_or_else(|| "planted".to_string());

    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return execution_failure(TOOL, err),
    };

    let id = Uuid::new_v4().to_string();
    let now = now_sec();
    let related_characters = json_array_arg(&args, "relatedCharacters");
    let related_items = json_array_arg(&args, "relatedItems");
    let tags = json_array_arg(&args, "tags");
    let result = sqlx::query(
        "INSERT INTO foreshadows (id, project_id, description, \"type\", status, seed_chapter, \
            seed_text, hints, related_characters, related_items, related_events, earmarks, tags, \
            created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, '[]', ?, ?, '[]', '[]', ?, ?, ?)",
    )
    .bind(&id)
    .bind(&ctx.project_id)
    .bind(&description)
    .bind(&foreshadow_type)
    .bind(&status)
    .bind(seed_chapter)
    .bind(opt_string_arg(&args, "seedText"))
    .bind(&related_characters)
    .bind(&related_items)
    .bind(&tags)
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await;

    match result {
        Ok(_) => {
            let preview = crate::util::slice_chars(&description, 30);
            success(
                TOOL,
                format!(
                    "已创建伏笔「{preview}…」（id: {id}，类型: {foreshadow_type}，播种于第{seed_chapter}章）。"
                ),
            )
            .with_entity(entity_basic(
                ToolEntityType::Foreshadow,
                ToolEntityAction::Create,
                Some(id),
                None,
            ))
        }
        Err(err) => execution_failure(TOOL, err),
    }
}

async fn run_update(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "update_foreshadow";
    let mut foreshadow_id = opt_string_arg(&args, "id").filter(|value| !value.is_empty());
    let description_match = opt_string_arg(&args, "description").filter(|value| !value.is_empty());

    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return execution_failure(TOOL, err),
    };

    if foreshadow_id.is_none() {
        if let Some(wanted) = &description_match {
            match find_by_description(&pool, &ctx.project_id, wanted).await {
                Ok(Some(id)) => foreshadow_id = Some(id),
                Ok(None) => {
                    return failure(TOOL, format!("错误：未找到描述含「{wanted}」的伏笔"));
                }
                Err(err) => return execution_failure(TOOL, err),
            }
        }
    }

    let Some(foreshadow_id) = foreshadow_id else {
        return failure(TOOL, "错误：必须提供 id 或 description");
    };

    let exists: Option<i64> = match sqlx::query_scalar(
        "SELECT 1 FROM foreshadows WHERE id = ? AND project_id = ?",
    )
    .bind(&foreshadow_id)
    .bind(&ctx.project_id)
    .fetch_optional(&pool)
    .await
    {
        Ok(value) => value,
        Err(err) => return execution_failure(TOOL, err),
    };
    if exists.is_none() {
        return failure(TOOL, format!("错误：未找到 id 为 {foreshadow_id} 的伏笔"));
    }

    let description_update = update_text(&args, "newDescription");
    let status_update = update_text(&args, "status");
    let type_update = update_text(&args, "type");
    let tags_update = update_json(&args, "tags");
    let payoff_text_update = update_text(&args, "payoffText");

    // payoffChapter：0 或 null 表示取消回收（显式写 NULL）。
    let payoff_present = arg(&args, "payoffChapter").is_some();
    let payoff_chapter: Option<i64> = arg(&args, "payoffChapter")
        .and_then(js_number)
        .map(|number| number as i64)
        .filter(|number| *number > 0);

    let updated_fields = [
        description_update.is_some(),
        status_update.is_some(),
        type_update.is_some(),
        tags_update.is_some(),
        payoff_text_update.is_some(),
        payoff_present,
    ]
    .iter()
    .filter(|present| **present)
    .count();

    let result = sqlx::query(
        "UPDATE foreshadows SET description = COALESCE(?, description), \
            status = COALESCE(?, status), \"type\" = COALESCE(?, \"type\"), \
            tags = COALESCE(?, tags), payoff_text = COALESCE(?, payoff_text), \
            payoff_chapter = CASE WHEN ? THEN ? ELSE payoff_chapter END, updated_at = ? \
         WHERE id = ? AND project_id = ?",
    )
    .bind(&description_update)
    .bind(&status_update)
    .bind(&type_update)
    .bind(&tags_update)
    .bind(&payoff_text_update)
    .bind(payoff_present)
    .bind(payoff_chapter)
    .bind(now_sec())
    .bind(&foreshadow_id)
    .bind(&ctx.project_id)
    .execute(&pool)
    .await;

    match result {
        Ok(_) => success(
            TOOL,
            format!("已更新伏笔（id: {foreshadow_id}），更新了 {updated_fields} 个字段。"),
        )
        .with_entity(entity_basic(
            ToolEntityType::Foreshadow,
            ToolEntityAction::Update,
            Some(foreshadow_id),
            None,
        )),
        Err(err) => execution_failure(TOOL, err),
    }
}

async fn find_by_description(
    pool: &SqlitePool,
    project_id: &str,
    wanted: &str,
) -> anyhow::Result<Option<String>> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT id, description FROM foreshadows WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .find(|(_, description)| description.contains(wanted))
        .map(|(id, _)| id))
}

fn update_text(args: &Value, key: &str) -> Option<String> {
    arg(args, key).map(js_string)
}

fn update_json(args: &Value, key: &str) -> Option<String> {
    arg(args, key).map(|value| serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()))
}

//! 地点工具 —— 对应 TS `location-tools.ts`。

use std::sync::Arc;

use novel_ai::{ToolContext, ToolDefinition, ToolEntityAction, ToolEntityType, ToolRegistry, ToolResult};
use novel_db::{now_sec, Db};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::util::{
    arg, entity_basic, execution_failure, failure, json_array_arg, js_string, opt_string_arg,
    success, trimmed_arg,
};

fn create_definition() -> ToolDefinition {
    ToolDefinition::new(
        "create_location",
        "在当前项目中创建一个新地点。必填字段为 name。",
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "地点名称（必填）" },
                "description": { "type": "string", "description": "地点描述" },
                "world": { "type": "string", "description": "所属世界（多世界/穿越小说使用）" },
                "color": { "type": "string", "description": "高亮颜色（hex）" },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "标签列表"
                }
            },
            "required": ["name"]
        }),
    )
}

fn update_definition() -> ToolDefinition {
    ToolDefinition::new(
        "update_location",
        "更新现有地点。必须提供 id 或 name（用于模糊匹配）。",
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "地点 ID（优先使用）" },
                "name": { "type": "string", "description": "地点名（用于模糊匹配）" },
                "newName": { "type": "string", "description": "修改后的名称" },
                "description": { "type": "string", "description": "地点描述" },
                "world": { "type": "string", "description": "所属世界" },
                "color": { "type": "string", "description": "高亮颜色（hex）" },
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
    const TOOL: &str = "create_location";
    let name = trimmed_arg(&args, "name");
    if name.is_empty() {
        return failure(TOOL, "错误：name 不能为空");
    }
    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return execution_failure(TOOL, err),
    };

    let id = Uuid::new_v4().to_string();
    let now = now_sec();
    let tags = json_array_arg(&args, "tags");
    let result = sqlx::query(
        "INSERT INTO locations (id, project_id, name, description, color, world, states, relations, \
            chapters, tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, '[]', '[]', '[]', ?, ?, ?)",
    )
    .bind(&id)
    .bind(&ctx.project_id)
    .bind(&name)
    .bind(opt_string_arg(&args, "description"))
    .bind(opt_string_arg(&args, "color"))
    .bind(opt_string_arg(&args, "world"))
    .bind(&tags)
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await;

    match result {
        Ok(_) => success(TOOL, format!("已创建地点「{name}」（id: {id}）。")).with_entity(
            entity_basic(
                ToolEntityType::Location,
                ToolEntityAction::Create,
                Some(id),
                Some(name),
            ),
        ),
        Err(err) => execution_failure(TOOL, err),
    }
}

async fn run_update(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "update_location";
    let mut location_id = opt_string_arg(&args, "id").filter(|value| !value.is_empty());
    let mut location_name = opt_string_arg(&args, "name").filter(|value| !value.is_empty());

    let pool = match db.project_pool(&ctx.project_id).await {
        Ok(pool) => pool,
        Err(err) => return execution_failure(TOOL, err),
    };

    if location_id.is_none() {
        if let Some(wanted) = &location_name {
            match find_by_name(&pool, &ctx.project_id, wanted).await {
                Ok(Some((id, name))) => {
                    location_id = Some(id);
                    location_name = Some(name);
                }
                Ok(None) => {
                    return failure(TOOL, format!("错误：未找到名为「{wanted}」的地点"));
                }
                Err(err) => return execution_failure(TOOL, err),
            }
        }
    }

    let Some(location_id) = location_id else {
        return failure(TOOL, "错误：必须提供 id 或 name");
    };

    let existing: Option<String> =
        match sqlx::query_scalar("SELECT name FROM locations WHERE id = ? AND project_id = ?")
            .bind(&location_id)
            .bind(&ctx.project_id)
            .fetch_optional(&pool)
            .await
        {
            Ok(value) => value,
            Err(err) => return execution_failure(TOOL, err),
        };
    let Some(existing_name) = existing else {
        return failure(TOOL, format!("错误：未找到 id 为 {location_id} 的地点"));
    };

    let name_update = update_text(&args, "newName");
    let description_update = update_text(&args, "description");
    let world_update = update_text(&args, "world");
    let color_update = update_text(&args, "color");
    let tags_update = update_json(&args, "tags");

    let updated_fields = [
        &name_update,
        &description_update,
        &world_update,
        &color_update,
        &tags_update,
    ]
    .iter()
    .filter(|value| value.is_some())
    .count();

    let result = sqlx::query(
        "UPDATE locations SET name = COALESCE(?, name), description = COALESCE(?, description), \
            world = COALESCE(?, world), color = COALESCE(?, color), tags = COALESCE(?, tags), \
            updated_at = ? \
         WHERE id = ? AND project_id = ?",
    )
    .bind(&name_update)
    .bind(&description_update)
    .bind(&world_update)
    .bind(&color_update)
    .bind(&tags_update)
    .bind(now_sec())
    .bind(&location_id)
    .bind(&ctx.project_id)
    .execute(&pool)
    .await;

    match result {
        Ok(_) => {
            let display = location_name.clone().unwrap_or(existing_name);
            success(
                TOOL,
                format!(
                    "已更新地点「{display}」（id: {location_id}），更新了 {updated_fields} 个字段。"
                ),
            )
            .with_entity(entity_basic(
                ToolEntityType::Location,
                ToolEntityAction::Update,
                Some(location_id),
                Some(display),
            ))
        }
        Err(err) => execution_failure(TOOL, err),
    }
}

async fn find_by_name(
    pool: &SqlitePool,
    project_id: &str,
    wanted: &str,
) -> anyhow::Result<Option<(String, String)>> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT id, name FROM locations WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .find(|(_, name)| name == wanted || name.contains(wanted)))
}

fn update_text(args: &Value, key: &str) -> Option<String> {
    arg(args, key).map(js_string)
}

fn update_json(args: &Value, key: &str) -> Option<String> {
    arg(args, key).map(|value| serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()))
}

//! 角色工具 —— 对应 TS `character-tools.ts`。

use std::sync::Arc;

use novel_ai::{ToolContext, ToolDefinition, ToolEntityAction, ToolEntityType, ToolRegistry, ToolResult};
use novel_db::{now_sec, Db};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::util::{
    arg, entity_basic, execution_failure, failure, js_string, json_array_arg, opt_string_arg,
    success, trimmed_arg,
};

fn create_definition() -> ToolDefinition {
    ToolDefinition::new(
        "create_character",
        "在当前项目中创建一个新角色。必填字段为 name，其余字段可选。创建后角色会立即写入数据库并出现在角色库中。",
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "角色姓名（必填）" },
                "aliases": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "别名/代称列表"
                },
                "role": {
                    "type": "string",
                    "enum": ["protagonist", "femaleLead", "supporting", "minor"],
                    "description": "角色定位：protagonist=主角, femaleLead=女主, supporting=配角, minor=龙套"
                },
                "desire": { "type": "string", "description": "核心欲望" },
                "fear": { "type": "string", "description": "恐惧" },
                "belief": { "type": "string", "description": "信念" },
                "weakness": { "type": "string", "description": "致命弱点" },
                "appearance": { "type": "string", "description": "外貌描写" },
                "personality": { "type": "string", "description": "性格特征" },
                "backstory": { "type": "string", "description": "背景故事" },
                "speechStyle": { "type": "string", "description": "说话风格/口头禅" },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "标签列表"
                },
                "color": { "type": "string", "description": "高亮颜色（hex）" }
            },
            "required": ["name"]
        }),
    )
}

fn update_definition() -> ToolDefinition {
    ToolDefinition::new(
        "update_character",
        "更新现有角色的字段。必须提供 id（角色 ID）或 name（角色名，用于模糊查找）。只更新提供的字段，未提供的字段保持不变。",
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "角色 ID（优先使用）" },
                "name": { "type": "string", "description": "角色名（若无 id，按名称模糊匹配第一个）" },
                "newName": { "type": "string", "description": "修改后的姓名" },
                "aliases": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "别名/代称列表（整体替换）"
                },
                "role": {
                    "type": "string",
                    "enum": ["protagonist", "femaleLead", "supporting", "minor"],
                    "description": "角色定位"
                },
                "desire": { "type": "string", "description": "核心欲望" },
                "fear": { "type": "string", "description": "恐惧" },
                "belief": { "type": "string", "description": "信念" },
                "weakness": { "type": "string", "description": "致命弱点" },
                "appearance": { "type": "string", "description": "外貌描写" },
                "personality": { "type": "string", "description": "性格特征" },
                "backstory": { "type": "string", "description": "背景故事" },
                "speechStyle": { "type": "string", "description": "说话风格/口头禅" },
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

async fn pool_for(db: &Db, ctx: &ToolContext, tool: &str) -> Result<SqlitePool, ToolResult> {
    db.project_pool(&ctx.project_id)
        .await
        .map_err(|err| execution_failure(tool, err))
}

async fn run_create(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "create_character";
    let name = trimmed_arg(&args, "name");
    if name.is_empty() {
        return failure(TOOL, "错误：name 不能为空");
    }
    let pool = match pool_for(db, &ctx, TOOL).await {
        Ok(pool) => pool,
        Err(result) => return result,
    };

    let id = Uuid::new_v4().to_string();
    let now = now_sec();
    let aliases = json_array_arg(&args, "aliases");
    let tags = json_array_arg(&args, "tags");
    let result = sqlx::query(
        "INSERT INTO characters (id, project_id, name, aliases, color, role, desire, fear, belief, \
            weakness, appearance, personality, backstory, speech_style, states, relations, chapters, \
            tags, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '[]', '[]', '[]', ?, ?, ?)",
    )
    .bind(&id)
    .bind(&ctx.project_id)
    .bind(&name)
    .bind(&aliases)
    .bind(opt_string_arg(&args, "color"))
    .bind(opt_string_arg(&args, "role"))
    .bind(opt_string_arg(&args, "desire"))
    .bind(opt_string_arg(&args, "fear"))
    .bind(opt_string_arg(&args, "belief"))
    .bind(opt_string_arg(&args, "weakness"))
    .bind(opt_string_arg(&args, "appearance"))
    .bind(opt_string_arg(&args, "personality"))
    .bind(opt_string_arg(&args, "backstory"))
    .bind(opt_string_arg(&args, "speechStyle"))
    .bind(&tags)
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await;

    match result {
        Ok(_) => success(
            TOOL,
            format!(
                "已创建角色「{name}」（id: {id}）。角色已写入数据库，用户可在角色库中查看。"
            ),
        )
        .with_entity(entity_basic(
            ToolEntityType::Character,
            ToolEntityAction::Create,
            Some(id),
            Some(name),
        )),
        Err(err) => execution_failure(TOOL, err),
    }
}

async fn run_update(db: &Db, args: Value, ctx: ToolContext) -> ToolResult {
    const TOOL: &str = "update_character";
    let mut character_id = opt_string_arg(&args, "id").filter(|value| !value.is_empty());
    let mut character_name = opt_string_arg(&args, "name").filter(|value| !value.is_empty());

    let pool = match pool_for(db, &ctx, TOOL).await {
        Ok(pool) => pool,
        Err(result) => return result,
    };

    if character_id.is_none() {
        if let Some(wanted) = &character_name {
            let found = match find_by_name(&pool, &ctx.project_id, wanted).await {
                Ok(found) => found,
                Err(err) => return execution_failure(TOOL, err),
            };
            let Some((id, name)) = found else {
                return failure(TOOL, format!("错误：未找到名为「{wanted}」的角色"));
            };
            character_id = Some(id);
            character_name = Some(name);
        }
    }

    let Some(character_id) = character_id else {
        return failure(TOOL, "错误：必须提供 id 或 name");
    };

    let existing: Option<String> = match sqlx::query_scalar(
        "SELECT name FROM characters WHERE id = ? AND project_id = ?",
    )
    .bind(&character_id)
    .bind(&ctx.project_id)
    .fetch_optional(&pool)
    .await
    {
        Ok(value) => value,
        Err(err) => return execution_failure(TOOL, err),
    };
    let Some(existing_name) = existing else {
        return failure(TOOL, format!("错误：未找到 id 为 {character_id} 的角色"));
    };

    let name_update = update_text(&args, "newName");
    let aliases_update = update_json(&args, "aliases");
    let role_update = update_text(&args, "role");
    let desire_update = update_text(&args, "desire");
    let fear_update = update_text(&args, "fear");
    let belief_update = update_text(&args, "belief");
    let weakness_update = update_text(&args, "weakness");
    let appearance_update = update_text(&args, "appearance");
    let personality_update = update_text(&args, "personality");
    let backstory_update = update_text(&args, "backstory");
    let speech_update = update_text(&args, "speechStyle");
    let tags_update = update_json(&args, "tags");

    let updated_fields = [
        &name_update,
        &aliases_update,
        &role_update,
        &desire_update,
        &fear_update,
        &belief_update,
        &weakness_update,
        &appearance_update,
        &personality_update,
        &backstory_update,
        &speech_update,
        &tags_update,
    ]
    .iter()
    .filter(|value| value.is_some())
    .count();

    let result = sqlx::query(
        "UPDATE characters SET name = COALESCE(?, name), aliases = COALESCE(?, aliases), \
            role = COALESCE(?, role), desire = COALESCE(?, desire), fear = COALESCE(?, fear), \
            belief = COALESCE(?, belief), weakness = COALESCE(?, weakness), \
            appearance = COALESCE(?, appearance), personality = COALESCE(?, personality), \
            backstory = COALESCE(?, backstory), speech_style = COALESCE(?, speech_style), \
            tags = COALESCE(?, tags), updated_at = ? \
         WHERE id = ? AND project_id = ?",
    )
    .bind(&name_update)
    .bind(&aliases_update)
    .bind(&role_update)
    .bind(&desire_update)
    .bind(&fear_update)
    .bind(&belief_update)
    .bind(&weakness_update)
    .bind(&appearance_update)
    .bind(&personality_update)
    .bind(&backstory_update)
    .bind(&speech_update)
    .bind(&tags_update)
    .bind(now_sec())
    .bind(&character_id)
    .bind(&ctx.project_id)
    .execute(&pool)
    .await;

    match result {
        Ok(_) => {
            let display = character_name.clone().unwrap_or(existing_name);
            success(
                TOOL,
                format!(
                    "已更新角色「{display}」（id: {character_id}），更新了 {updated_fields} 个字段。"
                ),
            )
            .with_entity(entity_basic(
                ToolEntityType::Character,
                ToolEntityAction::Update,
                Some(character_id),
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
    let rows = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT id, name, aliases FROM characters WHERE project_id = ?",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;

    for (id, name, aliases) in rows {
        let aliases = aliases
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        let alias_match = aliases.iter().any(|alias| alias.as_str() == Some(wanted));
        if name == wanted || alias_match {
            return Ok(Some((id, name)));
        }
    }
    Ok(None)
}

/// 更新字段：参数存在就写（包括显式 null → "null"，对应 TS 的 `String(args.x)`）。
fn update_text(args: &Value, key: &str) -> Option<String> {
    arg(args, key).map(js_string)
}

/// JSON 字段整体替换：参数存在就序列化原值。
fn update_json(args: &Value, key: &str) -> Option<String> {
    arg(args, key).map(|value| serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()))
}

//! 业务模块共用的项目作用域与 JSON 列辅助函数。
//!
//! 与 TypeScript 版 `lib/project-scope.ts` 保持一致：
//! 1. projectId 从 URL 参数优先、其次 `X-Project-Id` 头部提取；
//! 2. 先校验项目归属（本地用户），再打开项目库。

use axum::http::HeaderMap;
use novel_core::{AppError, AppResult};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::collections::HashMap;
use uuid::Uuid;

use crate::AppState;

/// 章节引用索引。`all` 含回收站章节（写入兼容输入 / 迁移用），
/// `active` 只含活跃章节（读取投影 / 积分校验用）。
#[derive(Debug, Default, Clone)]
pub(crate) struct ChapterIndex {
    pub active_order_by_id: HashMap<String, i64>,
    pub all_order_by_id: HashMap<String, i64>,
    pub active_id_by_order: HashMap<i64, String>,
    pub all_id_by_order: HashMap<i64, String>,
}

impl ChapterIndex {
    pub(crate) async fn load(pool: &SqlitePool, project_id: &str) -> AppResult<Self> {
        let rows = sqlx::query(
            "SELECT id, \"order\" AS chapter_order, deleted_at FROM chapters \
             WHERE project_id = ? \
             ORDER BY \"order\" ASC, \
               CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END ASC, \
               created_at ASC, id ASC",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?;
        let mut index = Self::default();
        for row in rows {
            let id: String = row.get("id");
            let order: i64 = row.get("chapter_order");
            let deleted: Option<i64> = row.get("deleted_at");
            index.all_order_by_id.insert(id.clone(), order);
            index.all_id_by_order.entry(order).or_insert_with(|| id.clone());
            if deleted.is_none() {
                index.active_order_by_id.insert(id.clone(), order);
                index.active_id_by_order.entry(order).or_insert(id);
            }
        }
        Ok(index)
    }

    pub(crate) async fn load_conn(
        conn: &mut SqliteConnection,
        project_id: &str,
    ) -> AppResult<Self> {
        let rows = sqlx::query(
            "SELECT id, \"order\" AS chapter_order, deleted_at FROM chapters \
             WHERE project_id = ? \
             ORDER BY \"order\" ASC, \
               CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END ASC, \
               created_at ASC, id ASC",
        )
        .bind(project_id)
        .fetch_all(&mut *conn)
        .await?;
        let mut index = Self::default();
        for row in rows {
            let id: String = row.get("id");
            let order: i64 = row.get("chapter_order");
            let deleted: Option<i64> = row.get("deleted_at");
            index.all_order_by_id.insert(id.clone(), order);
            index.all_id_by_order.entry(order).or_insert_with(|| id.clone());
            if deleted.is_none() {
                index.active_order_by_id.insert(id.clone(), order);
                index.active_id_by_order.entry(order).or_insert(id);
            }
        }
        Ok(index)
    }

    pub(crate) fn active(&self) -> &HashMap<String, i64> {
        &self.active_order_by_id
    }
}

/// 写入规范化：优先 `chapterId`（必须存在于 `all`），否则兼容数字 `chapter`。
/// 返回 `(chapterId, 当前 order)`；无效锚点返回 `None`。
pub(crate) fn normalize_anchor(
    value: &Value,
    index: &ChapterIndex,
    active_only: bool,
) -> Option<(String, i64)> {
    if let Some(raw_chapter_id) = value.get("chapterId") {
        let chapter_id = raw_chapter_id.as_str()?.trim();
        if chapter_id.is_empty() {
            return None;
        }
        let orders = if active_only {
            &index.active_order_by_id
        } else {
            &index.all_order_by_id
        };
        return orders
            .get(chapter_id)
            .map(|order| (chapter_id.to_string(), *order));
    }
    let order = value.get("chapter").and_then(Value::as_i64)?;
    let ids = if active_only {
        &index.active_id_by_order
    } else {
        &index.all_id_by_order
    };
    ids.get(&order)
        .map(|chapter_id| (chapter_id.clone(), order))
}

/// 从活跃章节映射投影 `chapterId` → 当前 `chapter`（数字 / null）。
pub(crate) fn project_chapter_fields(
    value: &mut Value,
    active: &HashMap<String, i64>,
) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let chapter_id = object
        .get("chapterId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if let Some(chapter_id) = chapter_id {
        let chapter = active
            .get(&chapter_id)
            .map(|order| Value::from(*order))
            .unwrap_or(Value::Null);
        object.insert("chapter".to_string(), chapter);
    }
}

/// 投影实体 JSON 中的章节锚点数组（角色 states/relations/backRelations、物品 holders/states）。
pub(crate) fn project_chapter_arrays(
    value: &mut Value,
    active: &HashMap<String, i64>,
) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    for key in ["states", "relations", "backRelations", "holders"] {
        if let Some(items) = object.get_mut(key).and_then(Value::as_array_mut) {
            for item in items {
                project_chapter_fields(item, active);
            }
        }
    }
}

/// 按章节顺序重放流转记录，推导当前持有者。
///
/// 排序键优先 `chapterId`（可解析到任意项目章节序，含回收站），否则旧数字
/// `chapter`，都没有用 `i64::MAX`；同键保持数组原顺序。
pub(crate) fn recompute_current_holders(
    holders: &[Value],
    order_by_chapter_id: &HashMap<String, i64>,
) -> Vec<Value> {
    let mut sorted: Vec<(i64, usize, &Value)> = holders
        .iter()
        .enumerate()
        .map(|(index, holder)| {
            let order = if holder.get("chapterId").is_some() {
                holder
                    .get("chapterId")
                    .and_then(Value::as_str)
                    .and_then(|chapter_id| order_by_chapter_id.get(chapter_id.trim()).copied())
                    .unwrap_or(i64::MAX)
            } else {
                holder
                    .get("chapter")
                    .and_then(Value::as_i64)
                    .unwrap_or(i64::MAX)
            };
            (order, index, holder)
        })
        .collect();
    sorted.sort_by_key(|(order, index, _)| (*order, *index));
    let mut current: Vec<String> = Vec::new();
    for (_, _, holder) in sorted {
        let Some(character_id) = holder.get("characterId").and_then(Value::as_str) else {
            continue;
        };
        match holder.get("action").and_then(Value::as_str) {
            Some("gained") | Some("transferred") => {
                if !current.iter().any(|existing| existing == character_id) {
                    current.push(character_id.to_string());
                }
            }
            Some("lost") => current.retain(|existing| existing != character_id),
            _ => {}
        }
    }
    current.into_iter().map(Value::String).collect()
}

/// 从 URL 参数（若有）或 `X-Project-Id` 头部提取 projectId；都为空返回空字符串。
pub(crate) fn extract_project_id(headers: &HeaderMap, url_project_id: Option<&str>) -> String {
    if let Some(id) = url_project_id {
        if !id.is_empty() {
            return id.to_string();
        }
    }
    headers
        .get("x-project-id")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or("")
        .to_string()
}

/// 校验项目归属：空 projectId → 400，非本地用户项目 → 404。
pub(crate) async fn require_project(state: &AppState, project_id: &str) -> AppResult<()> {
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 URL 参数或 X-Project-Id 头部中提供）",
        ));
    }
    let user_id = state
        .db
        .ensure_local_user()
        .await
        .map_err(|err| AppError::internal(err.to_string()))?;
    let found = sqlx::query("SELECT 1 FROM projects WHERE id = ? AND user_id = ?")
        .bind(project_id)
        .bind(user_id)
        .fetch_optional(state.db.main_pool())
        .await?;
    if found.is_none() {
        return Err(AppError::not_found("项目不存在"));
    }
    Ok(())
}

/// 校验归属后打开项目库连接。
pub(crate) async fn open_project(
    state: &AppState,
    project_id: &str,
) -> AppResult<sqlx::SqlitePool> {
    require_project(state, project_id).await?;
    state
        .db
        .project_pool(project_id)
        .await
        .map_err(|err| AppError::internal(err.to_string()))
}

/// 与 TS `resolveEntityId` 一致：空白 / 空串视为未提供，生成新 UUID。
pub(crate) fn resolve_entity_id(id: Option<String>) -> String {
    match id {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => Uuid::new_v4().to_string(),
    }
}

/// 解析 JSON 列；NULL 或非法 JSON 回退为空数组（与 TS parseJson 一致）。
pub(crate) fn parse_json_array(raw: &Option<String>) -> Value {
    raw.as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

/// 写入 JSON 列：未提供时使用给定默认值（通常是 `"[]"`）。
pub(crate) fn json_or_default(value: &Option<Value>, default: &str) -> String {
    match value {
        Some(value) => serde_json::to_string(value).unwrap_or_else(|_| default.to_string()),
        None => default.to_string(),
    }
}

/// 部分更新用：提供了新值则序列化，否则保留原列值。
pub(crate) fn merge_json_field(incoming: &Option<Value>, existing: Option<String>) -> Option<String> {
    match incoming {
        Some(value) => serde_json::to_string(value).ok(),
        None => existing,
    }
}

/// 校验可选 JSON 列：字段缺省时放行；提供时必须是字符串数组。
///
/// 对应 TS zod 的 `z.array(z.string()).optional()`。
pub(crate) fn validate_string_array(value: &Option<Value>, field: &str) -> AppResult<()> {
    let Some(value) = value else {
        return Ok(());
    };
    let items = value
        .as_array()
        .ok_or_else(|| AppError::bad_request(format!("{field} 必须是字符串数组")))?;
    if items.iter().any(|item| !item.is_string()) {
        return Err(AppError::bad_request(format!(
            "{field} 必须是字符串数组"
        )));
    }
    Ok(())
}

/// 反序列化 `Option<Option<T>>`：区分「字段缺失」(None) 与「显式 null」(Some(None))。
/// 用于地点 lat/lon/mapZoom 这类 `nullable().optional()` 字段。
pub(crate) fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// 创建响应辅助：序列化实体后，把值为 `null` 的指定键移除。
///
/// TS 的 create / PUT-upsert 响应直接返回请求 DTO 展开后的内存对象，未提供的
/// 可选字段是 `undefined`，`JSON.stringify` 会丢弃这些键；Rust 从数据库行映射
/// 只能得到 `null`。仅在创建语义处调用本函数，列表 / 详情 / 更新仍保留 `null`。
///
/// `keys` 使用序列化后的 camelCase 字段名，且只移除 `null`，不会影响已提供的值。
pub(crate) fn omit_null_keys<T: Serialize>(value: &T, keys: &[&str]) -> AppResult<Value> {
    let mut value = serde_json::to_value(value)?;
    if let Value::Object(map) = &mut value {
        for key in keys {
            if map.get(*key).is_some_and(Value::is_null) {
                map.remove(*key);
            }
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn omit_null_keys_only_removes_listed_null_fields() {
        let value = json!({
            "id": "a",
            "thumbnail": null,
            "description": "kept",
            "color": null,
        });

        let stripped = omit_null_keys(&value, &["thumbnail", "color", "missing"]).unwrap();

        assert_eq!(stripped, json!({ "id": "a", "description": "kept" }));
    }
}

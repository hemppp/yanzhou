//! 业务模块共用的项目作用域与 JSON 列辅助函数。
//!
//! 与 TypeScript 版 `lib/project-scope.ts` 保持一致：
//! 1. projectId 从 URL 参数优先、其次 `X-Project-Id` 头部提取；
//! 2. 先校验项目归属（本地用户），再打开项目库。

use axum::http::HeaderMap;
use novel_core::{AppError, AppResult};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::AppState;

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

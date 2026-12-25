//! 分卷（章节管理的「卷」层）：列表 / 新建 / 重命名 / 删除 / 排序。
//!
//! 卷只负责「分组 + 排序」：章节通过 `chapters.volume_id` 归入某个卷（NULL = 未分卷）。
//! 会改变展示顺序的操作（删除卷、卷排序、章节移动/重排）会调用
//! [`renumber_chapters_by_volumes`]，把全书未删除章节的 `order` 重写为 1..N，
//! 保证 `order` 始终等于展示顺序（卷序 → 卷内章序 → 未分卷）；新建 / 重命名卷不改变顺序，无需重排。
//!
//! 设计稿：`docs/design/chapter-volume-management-design.md`。

use std::collections::HashSet;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;
use uuid::Uuid;

use crate::chapters::{project_from_request, renumber_chapters_by_volumes, require_project};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/volumes", post(create_volume))
        .route(
            "/api/volumes/{id}",
            put(update_volume).delete(delete_volume),
        )
        .route("/api/volumes/{id}/reorder", put(reorder_volumes))
        .route("/api/volumes/projects/{project_id}", get(list_volumes))
}

#[derive(Debug, FromRow)]
struct VolumeRow {
    id: String,
    project_id: String,
    title: String,
    #[sqlx(rename = "order")]
    order: i64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Volume {
    id: String,
    project_id: String,
    title: String,
    order: i64,
    created_at: i64,
    updated_at: i64,
}

impl From<VolumeRow> for Volume {
    fn from(row: VolumeRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            title: row.title,
            order: row.order,
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_VOLUME: &str =
    "SELECT id, project_id, title, \"order\", created_at, updated_at FROM volumes";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateVolume {
    #[serde(default)]
    pub project_id: String,
    /// 卷名；缺省 / 空串 / 形如「第X卷」时按实际 order 自动生成。
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateVolume {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

/// 默认卷名：前十卷用中文数字（第一卷 … 第十卷），之后「第 N 卷」。
fn default_volume_title(order: i64) -> String {
    const CHINESE: [&str; 11] = [
        "零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十",
    ];
    if (1..=10).contains(&order) {
        format!("第{}卷", CHINESE[order as usize])
    } else {
        format!("第 {order} 卷")
    }
}

/// 等价 `/^第\s*(\d+|[一二三四五六七八九十]+)\s*卷$/`（与章节默认标题同口径）。
fn is_default_volume_title(title: &str) -> bool {
    let Some(rest) = title.strip_prefix('第') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(body) = rest.strip_suffix('卷') else {
        return false;
    };
    let body = body.trim_end();
    if body.is_empty() {
        return false;
    }
    body.chars().all(|ch| ch.is_ascii_digit())
        || body
            .chars()
            .all(|ch| "零一二三四五六七八九十".contains(ch))
}

/// 卷名最大长度（按 Unicode 字符数计，不按字节）。
const MAX_VOLUME_TITLE_CHARS: usize = 100;

/// 校验并规范化用户输入的卷名：先 trim，再拒绝空名、控制字符与超长卷名。
///
/// 缺省 / 空串（`""`）的「自动命名」语义由调用方在调用本函数之前处理。
fn normalize_volume_title(raw: &str) -> AppResult<String> {
    let title = raw.trim();
    if title.is_empty() {
        return Err(AppError::bad_request("卷名不能为空"));
    }
    if title.chars().any(char::is_control) {
        return Err(AppError::bad_request("卷名不能包含控制字符"));
    }
    if title.chars().count() > MAX_VOLUME_TITLE_CHARS {
        return Err(AppError::bad_request(format!(
            "卷名不能超过 {MAX_VOLUME_TITLE_CHARS} 个字符"
        )));
    }
    Ok(title.to_string())
}

async fn list_volumes(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let rows = sqlx::query_as::<_, VolumeRow>(&format!(
        "{SELECT_VOLUME} WHERE project_id = ? ORDER BY \"order\" ASC, created_at ASC"
    ))
    .bind(&project_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<Volume> = rows.into_iter().map(Volume::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn create_volume(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateVolume>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = project_from_request(&headers, &body.project_id);
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;

    // 未提供 / 空串 → 自动命名；其余（含纯空白、控制字符、超长）先校验再规范化。
    let raw_title = body.title.unwrap_or_default();
    let requested_title = if raw_title.is_empty() {
        None
    } else {
        Some(normalize_volume_title(&raw_title)?)
    };
    let id = Uuid::new_v4().to_string();
    let now = now_sec();

    // 计数、取卷序、插入、首个卷收纳未分卷章节：同一事务，避免并发 / 中途失败留下半截状态。
    let mut tx = pool.begin().await?;
    let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM volumes WHERE project_id = ?")
        .bind(&project_id)
        .fetch_one(&mut *tx)
        .await?;
    let order: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(\"order\"), 0) + 1 FROM volumes WHERE project_id = ?")
            .bind(&project_id)
            .fetch_one(&mut *tx)
            .await?;

    let title = match requested_title {
        Some(title) if !is_default_volume_title(&title) => title,
        _ => default_volume_title(order),
    };

    sqlx::query(
        "INSERT INTO volumes (id, project_id, title, \"order\", created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&project_id)
    .bind(&title)
    .bind(order)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // 该项目的第一个卷：把现有未分卷章节自动归入（相当于「第一卷 = 现有章节」）。
    // 之后新建的卷不再收纳，章节通过「移到其他卷」或「在本卷新建章节」归位。
    if existing_count == 0 {
        sqlx::query(
            "UPDATE chapters SET volume_id = ?, updated_at = ? \
             WHERE project_id = ? AND deleted_at IS NULL AND volume_id IS NULL",
        )
        .bind(&id)
        .bind(now)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    let row = sqlx::query_as::<_, VolumeRow>(&format!(
        "{SELECT_VOLUME} WHERE id = ? AND project_id = ?"
    ))
        .bind(&id)
        .bind(&project_id)
        .fetch_one(&pool)
        .await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": Volume::from(row) }))))
}

async fn update_volume(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<UpdateVolume>,
) -> AppResult<Json<Value>> {
    // 空串 / 纯空白 / 控制字符 / 超长 → 400；未提供 title 时保持原名。
    let requested_title = body
        .title
        .as_deref()
        .map(normalize_volume_title)
        .transpose()?;
    let project_id = project_from_request(&headers, body.project_id.as_deref().unwrap_or(""));
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 X-Project-Id 头部中提供）",
        ));
    }
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let existing = sqlx::query_as::<_, VolumeRow>(&format!(
        "{SELECT_VOLUME} WHERE id = ? AND project_id = ?"
    ))
        .bind(&id)
        .bind(&project_id)
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| AppError::not_found("卷不存在"))?;
    let title = requested_title.unwrap_or(existing.title);
    sqlx::query("UPDATE volumes SET title = ?, updated_at = ? WHERE id = ? AND project_id = ?")
        .bind(&title)
        .bind(now_sec())
        .bind(&id)
        .bind(&project_id)
        .execute(&pool)
        .await?;
    let row = sqlx::query_as::<_, VolumeRow>(&format!(
        "{SELECT_VOLUME} WHERE id = ? AND project_id = ?"
    ))
        .bind(&id)
        .bind(&project_id)
        .fetch_one(&pool)
        .await?;
    Ok(Json(json!({ "data": Volume::from(row) })))
}

/// DELETE /api/volumes/{id} —— 删除卷；卷内章节（含回收站里的）回到「未分卷」，
/// 剩余卷的 order 压成 1..N，随后整表重排章节，未分卷章节排在最后。
/// `movedChapters` 只统计活跃（未进回收站）章节，与前端确认文案口径一致。
async fn delete_volume(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = project_from_request(&headers, "");
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 X-Project-Id 头部中提供）",
        ));
    }
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;

    let now = now_sec();
    let mut tx = pool.begin().await?;
    // 存在性校验与删除放在同一事务内，避免与并发删除竞态。
    let exists = sqlx::query("SELECT 1 FROM volumes WHERE id = ? AND project_id = ?")
        .bind(&id)
        .bind(&project_id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found("卷不存在"));
    }
    let moved: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM chapters \
         WHERE project_id = ? AND volume_id = ? AND deleted_at IS NULL",
    )
    .bind(&project_id)
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    // 回收站里的同卷章节也一并置空 volume_id，避免还原后指向已删除的卷。
    sqlx::query(
        "UPDATE chapters SET volume_id = NULL, updated_at = ? \
         WHERE project_id = ? AND volume_id = ?",
    )
    .bind(now)
    .bind(&project_id)
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM volumes WHERE id = ? AND project_id = ?")
        .bind(&id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    // 剩余卷 order 压成 1..N：删掉中间卷后，新建卷的卷序与默认卷名（第 N 卷）才对得上。
    let remaining: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM volumes WHERE project_id = ? ORDER BY \"order\" ASC, created_at ASC",
    )
    .bind(&project_id)
    .fetch_all(&mut *tx)
    .await?;
    for (index, volume_id) in remaining.iter().enumerate() {
        let new_order = index as i64 + 1;
        sqlx::query(
            "UPDATE volumes SET \"order\" = ?, updated_at = ? \
             WHERE id = ? AND project_id = ? AND \"order\" != ?",
        )
        .bind(new_order)
        .bind(now)
        .bind(volume_id)
        .bind(&project_id)
        .bind(new_order)
        .execute(&mut *tx)
        .await?;
    }
    renumber_chapters_by_volumes(&mut *tx, &project_id, None).await?;
    tx.commit().await?;

    Ok(Json(json!({
        "data": { "success": true, "movedChapters": moved }
    })))
}

/// PUT /api/volumes/{id}/reorder —— 按 orderedIds 顺序重排卷；章节 order 跟着重排
/// （卷内章节的相对顺序不变）。`orderedIds` 必须是本项目全部卷的一个完整排列。
async fn reorder_volumes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let project_id = project_from_request(&headers, "");
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 X-Project-Id 头部中提供）",
        ));
    }
    let ordered_ids = body
        .get("orderedIds")
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::bad_request("orderedIds 必须是字符串数组"))?;
    let mut ordered_ids_vec = Vec::with_capacity(ordered_ids.len());
    for value in ordered_ids {
        let ordered_id = value
            .as_str()
            .ok_or_else(|| AppError::bad_request("orderedIds 必须是字符串数组"))?;
        ordered_ids_vec.push(ordered_id.to_string());
    }

    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;

    let now = now_sec();
    let mut tx = pool.begin().await?;
    // 校验与写入放在同一事务内，避免校验通过后、写入前有卷被并发增删，
    // 导致 orderedIds 不再是完整排列、写出重复的 order。
    let start_exists = sqlx::query("SELECT 1 FROM volumes WHERE id = ? AND project_id = ?")
        .bind(&id)
        .bind(&project_id)
        .fetch_optional(&mut *tx)
        .await?;
    if start_exists.is_none() {
        return Err(AppError::not_found("卷不存在"));
    }
    for ordered_id in &ordered_ids_vec {
        let found = sqlx::query("SELECT 1 FROM volumes WHERE id = ? AND project_id = ?")
            .bind(ordered_id)
            .bind(&project_id)
            .fetch_optional(&mut *tx)
            .await?;
        if found.is_none() {
            return Err(AppError::not_found("卷不存在"));
        }
    }
    // 部分 / 重复的 orderedIds 会让未列出的卷与其它卷 order 撞车：必须是完整排列。
    let all_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM volumes WHERE project_id = ?")
        .bind(&project_id)
        .fetch_all(&mut *tx)
        .await?;
    let mut seen = HashSet::new();
    for ordered_id in &ordered_ids_vec {
        if !seen.insert(ordered_id.as_str()) {
            return Err(AppError::bad_request("orderedIds 不能包含重复的卷"));
        }
    }
    if seen.len() != all_ids.len() || !all_ids.iter().all(|id| seen.contains(id.as_str())) {
        return Err(AppError::bad_request("orderedIds 必须包含全部卷"));
    }

    for (index, ordered_id) in ordered_ids_vec.iter().enumerate() {
        sqlx::query(
            "UPDATE volumes SET \"order\" = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(index as i64 + 1)
        .bind(now)
        .bind(ordered_id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }
    // 卷序变了：章节 order 按新卷序重排（卷内相对顺序不变），与卷序更新同一事务。
    renumber_chapters_by_volumes(&mut *tx, &project_id, None).await?;
    tx.commit().await?;

    Ok(Json(json!({ "data": { "success": true } })))
}

fn internal(err: anyhow::Error) -> AppError {
    AppError::internal(err.to_string())
}

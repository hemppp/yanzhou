//! 快照（snapshots）路由：与 TS `modules/snapshots.ts` + `snapshot-service.ts` 对齐。
//!
//! 已覆盖：按章节列表、详情、创建、删除（无更新）。删除为硬删除。
//!
//! 快照表没有 project_id，按章节归属到项目库（`crates/db` 项目级表）。
//! 创建自动快照（`auto=true`）后，保留该章节最近 20 个自动快照，超出部分删除；
//! 手动快照不受限制（与 TS `pruneAutoSnapshots` 一致）。
//!
//! 与 TS 的已知差异：TS 用 zod 校验，失败返回 `VALIDATION_ERROR`；本实现统一返回
//! 400 `BAD_REQUEST` + 中文提示。

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;

use crate::common;
use crate::AppState;

/// 每章自动快照最大保留数量（与 TS 一致）。
const MAX_AUTO_SNAPSHOTS_PER_CHAPTER: usize = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/snapshots/chapters/{chapter_id}",
            get(list_snapshots),
        )
        .route("/api/snapshots", post(create_snapshot))
        .route(
            "/api/snapshots/{id}",
            get(get_snapshot).delete(delete_snapshot),
        )
}

#[derive(Debug, FromRow)]
struct SnapshotRow {
    id: String,
    chapter_id: String,
    content: String,
    word_count: i64,
    label: Option<String>,
    auto: bool,
    created_at: i64,
    updated_at: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    id: String,
    chapter_id: String,
    content: String,
    word_count: i64,
    label: Option<String>,
    auto: bool,
    created_at: i64,
    updated_at: i64,
}

impl From<SnapshotRow> for Snapshot {
    fn from(row: SnapshotRow) -> Self {
        Self {
            id: row.id,
            chapter_id: row.chapter_id,
            content: row.content,
            word_count: row.word_count,
            label: row.label,
            auto: row.auto,
            created_at: db_ts_to_ms(row.created_at),
            // TS `normalizeTimestamps` 将 null 时间戳转成 0。
            updated_at: db_ts_to_ms(row.updated_at.unwrap_or(0)),
        }
    }
}

const SELECT_SNAPSHOT: &str = "SELECT id, chapter_id, content, word_count, label, auto, \
     created_at, updated_at FROM snapshots";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotInput {
    pub id: Option<String>,
    pub chapter_id: Option<String>,
    pub content: Option<String>,
    pub word_count: Option<i64>,
    pub label: Option<String>,
    pub auto: Option<bool>,
}

async fn list_snapshots(
    State(state): State<AppState>,
    Path(chapter_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let rows = sqlx::query_as::<_, SnapshotRow>(&format!(
        "{SELECT_SNAPSHOT} WHERE chapter_id = ? ORDER BY rowid ASC"
    ))
    .bind(&chapter_id)
    .fetch_all(&pool)
    .await?;
    let data: Vec<Snapshot> = rows.into_iter().map(Snapshot::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_snapshot(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let row = fetch_snapshot(&pool, &id)
        .await?
        .ok_or_else(|| AppError::not_found("快照不存在"))?;
    Ok(Json(json!({ "data": Snapshot::from(row) })))
}

async fn create_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SnapshotInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    let chapter_id = body
        .chapter_id
        .clone()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("chapterId 不能为空"))?;
    let content = body
        .content
        .clone()
        .ok_or_else(|| AppError::bad_request("content 不能为空"))?;
    let word_count = body
        .word_count
        .ok_or_else(|| AppError::bad_request("wordCount 不能为空"))?;
    if word_count < 0 {
        return Err(AppError::bad_request("wordCount 不能为负数"));
    }
    let auto = body.auto.unwrap_or(true);

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    let now = now_sec();
    sqlx::query(
        "INSERT INTO snapshots (id, chapter_id, content, word_count, label, auto, created_at, \
         updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&chapter_id)
    .bind(&content)
    .bind(word_count)
    .bind(&body.label)
    .bind(auto)
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await?;

    if auto {
        prune_auto_snapshots(&pool, &chapter_id).await?;
    }

    let row = fetch_snapshot(&pool, &id)
        .await?
        .ok_or_else(|| AppError::internal("快照写入后读取失败"))?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": Snapshot::from(row) })),
    ))
}

async fn delete_snapshot(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    sqlx::query("DELETE FROM snapshots WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

/// 清理单章过期自动快照：按 createdAt 倒序保留最近 20 个。
async fn prune_auto_snapshots(
    pool: &sqlx::SqlitePool,
    chapter_id: &str,
) -> AppResult<()> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM snapshots WHERE chapter_id = ? AND auto = 1 \
         ORDER BY created_at DESC",
    )
    .bind(chapter_id)
    .fetch_all(pool)
    .await?;

    if ids.len() <= MAX_AUTO_SNAPSHOTS_PER_CHAPTER {
        return Ok(());
    }
    for id in &ids[MAX_AUTO_SNAPSHOTS_PER_CHAPTER..] {
        sqlx::query("DELETE FROM snapshots WHERE id = ?")
            .bind(id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

async fn fetch_snapshot(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> AppResult<Option<SnapshotRow>> {
    let row = sqlx::query_as::<_, SnapshotRow>(&format!("{SELECT_SNAPSHOT} WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

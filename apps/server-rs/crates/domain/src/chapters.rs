use std::collections::HashSet;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqliteConnection};
use uuid::Uuid;

use crate::common;
use crate::chapter_impact::{
    apply_chapter_cleanup, insert_delete_log, latest_delete_log, plan_chapter_cleanup,
    ChapterDeleteLog, ChapterImpact, ChapterSnapshot, CleanupMode,
};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/chapters", post(create_chapter))
        .route(
            "/api/chapters/{id}",
            get(get_chapter).put(update_chapter).delete(delete_chapter),
        )
        .route("/api/chapters/{id}/restore", post(restore_chapter))
        .route(
            "/api/chapters/{id}/delete-impact",
            get(get_delete_impact),
        )
        .route("/api/chapters/{id}/delete-log", get(get_delete_log))
        .route("/api/chapters/{id}/reorder", put(reorder_chapters))
        .route("/api/chapters/{id}/move", put(move_chapter))
        .route("/api/chapters/projects/{project_id}", get(list_chapters))
        .route(
            "/api/chapters/projects/{project_id}/count",
            get(count_chapters),
        )
        .route(
            "/api/chapters/projects/{project_id}/trash",
            get(list_trash).delete(empty_trash),
        )
}

#[derive(Debug, FromRow)]
struct ChapterRow {
    id: String,
    project_id: String,
    title: String,
    content: String,
    #[sqlx(rename = "order")]
    order: i64,
    word_count: i64,
    summary: Option<String>,
    status: String,
    label: Option<String>,
    pov: Option<String>,
    story_time: Option<String>,
    deleted_at: Option<i64>,
    /// 所属卷（volumes.id）；NULL = 未分卷。
    volume_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Chapter {
    id: String,
    project_id: String,
    title: String,
    content: String,
    order: i64,
    word_count: i64,
    summary: Option<String>,
    status: String,
    label: Option<String>,
    pov: Option<String>,
    story_time: Option<String>,
    deleted_at: Option<i64>,
    volume_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<ChapterRow> for Chapter {
    fn from(row: ChapterRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            title: row.title,
            content: row.content,
            order: row.order,
            word_count: row.word_count,
            summary: row.summary,
            status: row.status,
            label: row.label,
            pov: row.pov,
            story_time: row.story_time,
            deleted_at: row.deleted_at.map(db_ts_to_ms),
            volume_id: row.volume_id,
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

const SELECT_CHAPTER: &str = "SELECT id, project_id, title, content, \"order\", word_count, \
     summary, status, label, pov, story_time, deleted_at, volume_id, created_at, updated_at FROM chapters";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChapter {
    pub id: Option<String>,
    pub project_id: String,
    pub title: String,
    pub content: Option<String>,
    pub order: Option<i64>,
    pub word_count: Option<i64>,
    pub summary: Option<String>,
    pub status: Option<String>,
    pub label: Option<String>,
    pub pov: Option<String>,
    /// 所属卷 id（可空 / 缺省 = 未分卷）。指定卷时新章插到该卷末尾。
    #[serde(default)]
    pub volume_id: Option<String>,
    // 注意：TS `createChapterSchema` 不含 storyTime（zod 默认剥离未知键），
    // 因此请求体里的 storyTime 必须被忽略，不能写入数据库。
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateChapter {
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub order: Option<i64>,
    pub word_count: Option<i64>,
    pub summary: Option<String>,
    pub status: Option<String>,
    pub label: Option<String>,
    pub pov: Option<String>,
    // 同 CreateChapter：TS 的 update schema 也不含 storyTime。
}

/// 等价 TS `/^第\s*(\d+|[一二三四五六七八九十]+)\s*章$/`。
fn is_default_chapter_title(title: &str) -> bool {
    let Some(rest) = title.strip_prefix('第') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(body) = rest.strip_suffix('章') else {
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

/// 与 TS `content.replace(/<[^>]+>/g, '').trim().length` 等价的字数估算。
///
/// JS `String.length` 按 UTF-16 码元计数，非 BMP 字符占 2。
fn content_word_count(content: &str) -> i64 {
    let mut stripped = String::with_capacity(content.len());
    let mut in_tag = false;
    for ch in content.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
            }
        } else if ch == '<' {
            in_tag = true;
        } else {
            stripped.push(ch);
        }
    }
    stripped.trim().encode_utf16().count() as i64
}

/// TS `syncProjectWordCount`：重算未删除章节字数并回写主库 `projects.current_word_count`。
async fn sync_project_word_count(state: &AppState, project_id: &str) -> AppResult<()> {
    let pool = state.db.project_pool(project_id).await.map_err(internal)?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(word_count), 0) FROM chapters \
         WHERE project_id = ? AND deleted_at IS NULL",
    )
    .bind(project_id)
    .fetch_one(&pool)
    .await?;
    sqlx::query("UPDATE projects SET current_word_count = ?, updated_at = ? WHERE id = ?")
        .bind(total)
        .bind(now_sec())
        .bind(project_id)
        .execute(state.db.main_pool())
        .await?;
    Ok(())
}

pub(crate) async fn require_project(state: &AppState, project_id: &str) -> AppResult<()> {
    if project_id.is_empty() {
        return Err(AppError::bad_request("缺少 projectId"));
    }
    let user_id = state.db.ensure_local_user().await.map_err(internal)?;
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

pub(crate) fn project_from_request(headers: &HeaderMap, body_project_id: &str) -> String {
    headers
        .get("x-project-id")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or(body_project_id)
        .to_string()
}

async fn list_chapters(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let rows = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE deleted_at IS NULL ORDER BY \"order\" ASC"
    ))
    .fetch_all(&pool)
    .await?;
    let data: Vec<Chapter> = rows.into_iter().map(Chapter::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn list_trash(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    require_project(&state, &project_id).await?;
    // 与 TS `listTrashedChapters` 一致：查询前即时清理超过 30 天的回收站章节。
    // 清理失败不阻塞列表。
    let _ = cleanup_expired_chapters(&state).await;
    // 清理会扫描全部项目库，可能把本项目库从 LRU 中淘汰；重新取一次池。
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let rows = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC"
    ))
    .fetch_all(&pool)
    .await?;
    let data: Vec<Chapter> = rows.into_iter().map(Chapter::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn count_chapters(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM chapters WHERE deleted_at IS NULL")
            .fetch_one(&pool)
            .await?;
    Ok(Json(json!({ "data": { "count": count } })))
}

async fn get_chapter(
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
    let row = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_optional(&pool)
    .await?
    .ok_or_else(|| AppError::not_found("章节不存在"))?;
    // 与 TS 一致：回收站中的章节不通过详情接口返回。
    if row.deleted_at.is_some() {
        return Err(AppError::not_found("章节已在回收站"));
    }
    Ok(Json(json!({ "data": Chapter::from(row) })))
}

struct ChapterDraft {
    id: Option<String>,
    title: String,
    content: Option<String>,
    word_count: Option<i64>,
    summary: Option<String>,
    status: Option<String>,
    label: Option<String>,
    pov: Option<String>,
    /// 所属卷；`None` = 未分卷（追加到全书末尾）。
    volume_id: Option<String>,
}

/// 计算新章节的插入位置（1..=N+1），插入后 `order` 仍等于展示顺序
/// （卷序 → 卷内章序 → 未分卷）；既有的软删空洞不会被压紧。
///
/// - 未指定卷：追加到全书末尾（与原行为一致）；
/// - 指定卷：插到该卷末尾；卷还是空的就接在「前一个卷的最后一章」之后，
///   前面没有章节则插到最前。
async fn compute_insert_order(
    conn: &mut SqliteConnection,
    project_id: &str,
    volume_id: Option<&str>,
) -> AppResult<i64> {
    let max_order: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(\"order\"), 0) FROM chapters WHERE project_id = ? AND deleted_at IS NULL",
    )
    .bind(project_id)
    .fetch_one(&mut *conn)
    .await?;

    let Some(volume_id) = volume_id else {
        return Ok(max_order + 1);
    };

    let last_in_volume: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(\"order\") FROM chapters WHERE project_id = ? AND deleted_at IS NULL AND volume_id = ?",
    )
    .bind(project_id)
    .bind(volume_id)
    .fetch_one(&mut *conn)
    .await?;
    if let Some(order) = last_in_volume {
        return Ok(order + 1);
    }

    let volume_order: Option<i64> =
        sqlx::query_scalar("SELECT \"order\" FROM volumes WHERE id = ? AND project_id = ?")
            .bind(volume_id)
            .bind(project_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(volume_order) = volume_order else {
        return Ok(max_order + 1);
    };
    let last_before: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(c.\"order\") FROM chapters c JOIN volumes v ON c.volume_id = v.id \
         WHERE c.project_id = ? AND c.deleted_at IS NULL AND v.project_id = ? AND v.\"order\" < ?",
    )
    .bind(project_id)
    .bind(project_id)
    .bind(volume_order)
    .fetch_one(&mut *conn)
    .await?;
    Ok(last_before.map(|order| order + 1).unwrap_or(1))
}

/// 插入章节（order 由服务端计算），对应 TS `createChapter`。
async fn insert_chapter(
    state: &AppState,
    project_id: &str,
    draft: ChapterDraft,
) -> AppResult<ChapterRow> {
    let pool = state.db.project_pool(project_id).await.map_err(internal)?;
    let id = draft.id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let now = now_sec();
    // 计算插入点、顺延后续章节、写入新章节必须原子完成，避免中途失败留下半截顺序。
    let mut tx = pool.begin().await?;
    // 卷存在性校验放在同一事务内，避免校验通过后卷被并发删除、留下悬空的 volume_id。
    if let Some(volume_id) = draft.volume_id.as_deref() {
        let found = sqlx::query("SELECT 1 FROM volumes WHERE id = ? AND project_id = ?")
            .bind(volume_id)
            .bind(project_id)
            .fetch_optional(&mut *tx)
            .await?;
        if found.is_none() {
            return Err(AppError::not_found("卷不存在"));
        }
    }
    // order 只统计未删除章节；指定卷时插到该卷末尾（见 compute_insert_order）。
    let order = compute_insert_order(&mut *tx, project_id, draft.volume_id.as_deref()).await?;
    // 插入点之后的章节顺延一位，保持展示顺序（不压紧既有软删空洞）。
    sqlx::query(
        "UPDATE chapters SET \"order\" = \"order\" + 1 \
         WHERE project_id = ? AND deleted_at IS NULL AND \"order\" >= ?",
    )
    .bind(project_id)
    .bind(order)
    .execute(&mut *tx)
    .await?;
    // TS createChapter：标题形如「第X章」时按实际 order 重新生成（前十章用中文数字）。
    let title = if is_default_chapter_title(&draft.title) {
        if order <= 10 {
            const CHINESE: [&str; 11] = [
                "零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十",
            ];
            format!("第{}章", CHINESE[order as usize])
        } else {
            format!("第 {order} 章")
        }
    } else {
        draft.title
    };
    let content = draft.content.unwrap_or_default();
    let word_count = draft.word_count.unwrap_or(0);

    sqlx::query(
        "INSERT INTO chapters (id, project_id, title, content, \"order\", word_count, summary, \
         status, label, pov, deleted_at, volume_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, ?)",
    )
    .bind(&id)
    .bind(project_id)
    .bind(&title)
    .bind(&content)
    .bind(order)
    .bind(word_count)
    .bind(&draft.summary)
    .bind(draft.status.unwrap_or_else(|| "draft".to_string()))
    .bind(&draft.label)
    .bind(&draft.pov)
    .bind(&draft.volume_id)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let row = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(project_id)
    .fetch_one(&pool)
    .await?;
    Ok(row)
}

async fn create_chapter(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateChapter>,
) -> AppResult<(StatusCode, Json<Value>)> {
    // TS 的 zValidator 在业务处理前执行：先校验标题，再看项目作用域。
    // zod 只要求 `min(1)`：空串拒绝，纯空白接受；这里保持同样的判定。
    if body.title.is_empty() {
        return Err(AppError::bad_request("章节标题不能为空"));
    }
    let project_id = project_from_request(&headers, &body.project_id);
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;

    if let Some(id) = body.id.as_deref() {
        if let Some(existing) = sqlx::query_as::<_, ChapterRow>(&format!(
            "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
        ))
        .bind(id)
        .bind(&project_id)
        .fetch_optional(&pool)
        .await?
        {
            // 幂等创建：撤回项目库池后仍返回既有章节，不重复插入。
            return Ok((
                StatusCode::OK,
                Json(json!({ "data": Chapter::from(existing) })),
            ));
        }
    }

    // TS `createChapter` 始终在事务内计算 MAX(order)+1，客户端传的 order 会被覆盖。
    // 请求 DTO 仍保留 `order` 字段以兼容调用方，但不参与写入。
    let _ = body.order;
    // 指定了卷：卷必须属于当前项目（空串按未分卷处理）。
    let volume_id = body.volume_id.filter(|value| !value.is_empty());
    let row = insert_chapter(
        &state,
        &project_id,
        ChapterDraft {
            id: body.id,
            title: body.title,
            content: body.content,
            word_count: body.word_count,
            summary: body.summary,
            status: body.status,
            label: body.label,
            pov: body.pov,
            volume_id,
        },
    )
    .await?;
    // TS createChapter 在插入后同步项目总字数。
    sync_project_word_count(&state, &project_id).await?;
    // TS createChapter 返回请求 DTO 展开的对象：未提供的 summary/label/pov/storyTime
    // 以及 create schema 不含的 deletedAt 都是 undefined，JSON 会省略这些键。
    let data = common::omit_null_keys(
        &Chapter::from(row),
        &["summary", "label", "pov", "storyTime", "deletedAt"],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

async fn update_chapter(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<UpdateChapter>,
) -> AppResult<(StatusCode, Json<Value>)> {
    // TS updateChapterSchema: title.min(1).optional() —— 空串拒绝，纯空白接受。
    if body.title.as_deref().is_some_and(str::is_empty) {
        return Err(AppError::bad_request("章节标题不能为空"));
    }
    let project_id = project_from_request(&headers, body.project_id.as_deref().unwrap_or(""));
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 X-Project-Id 头部中提供）",
        ));
    }
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let exists = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM chapters WHERE id = ? AND project_id = ?",
    )
    .bind(&id)
    .bind(&project_id)
    .fetch_one(&pool)
    .await?;

    // PUT upsert：不存在则按创建处理并返回 201（TS 路由同语义）。
    if exists == 0 {
        let title = body
            .title
            .ok_or_else(|| AppError::bad_request("章节标题不能为空"))?;
        let row = insert_chapter(
            &state,
            &project_id,
            ChapterDraft {
                id: Some(id),
                title,
                content: body.content,
                word_count: body.word_count,
                summary: body.summary,
                status: body.status,
                label: body.label,
                pov: body.pov,
                volume_id: None,
            },
        )
        .await?;
        sync_project_word_count(&state, &project_id).await?;
        let data = common::omit_null_keys(
            &Chapter::from(row),
            &["summary", "label", "pov", "storyTime", "deletedAt"],
        )?;
        return Ok((StatusCode::CREATED, Json(json!({ "data": data }))));
    }

    let mut tx = pool.begin().await?;
    let existing = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("章节不存在"))?;

    // 最终字数：请求给了 wordCount 用它；只改正文时按正文推导；否则沿用旧值。
    // 触发判断、UPDATE 与项目总字数同步必须共用这一个值，避免「清理了但字数没变」。
    let content_changed = body.content.is_some();
    let word_count_changed = body.word_count.is_some();
    let final_word_count = body.word_count.unwrap_or_else(|| {
        body.content
            .as_deref()
            .map(content_word_count)
            .unwrap_or(existing.word_count)
    });

    // TS updateChapter：内容从有字变为近乎空（>20 → <=20）时联动清理关联实体。
    // 清空正文不是删章：只清现有级联覆盖的关联，不删积分 / 状态 / 关系锚点。
    let mut cleanup_impact: Option<ChapterImpact> = None;
    if content_changed {
        if existing.deleted_at.is_none()
            && existing.word_count > 20
            && final_word_count <= 20
        {
            let snapshot = snapshot_from_row(&existing);
            let plan = plan_chapter_cleanup(
                &mut tx,
                &project_id,
                &snapshot,
                CleanupMode::ContentCleared,
            )
            .await?;
            apply_chapter_cleanup(&mut tx, &plan).await?;
            insert_delete_log(
                &mut tx,
                &project_id,
                &snapshot,
                CleanupMode::ContentCleared,
                &plan.impact,
            )
            .await?;
            cleanup_impact = Some(plan.impact);
        }
    }

    // `order` 只由 reorder / move 接口修改：更新标题、正文等字段时忽略请求体里的
    // `order`，避免绕过 1..N 完整排列校验、破坏「order 等于展示顺序」的不变量。
    sqlx::query(
        "UPDATE chapters SET title = ?, content = ?, \"order\" = ?, word_count = ?, summary = ?, \
         status = ?, label = ?, pov = ?, updated_at = ? WHERE id = ? AND project_id = ?",
    )
    .bind(body.title.unwrap_or(existing.title))
    .bind(body.content.unwrap_or(existing.content))
    .bind(existing.order)
    .bind(final_word_count)
    .bind(body.summary.or(existing.summary))
    .bind(body.status.unwrap_or(existing.status))
    .bind(body.label.or(existing.label))
    .bind(body.pov.or(existing.pov))
    .bind(now_sec())
    .bind(&id)
    .bind(&project_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let row = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_one(&pool)
    .await?;
    // 请求改了 wordCount 或正文时都同步项目总字数（正文推导的字数也要落进总字数）。
    if word_count_changed || content_changed {
        sync_project_word_count(&state, &project_id).await?;
    }
    let data = Chapter::from(row);
    match cleanup_impact {
        Some(impact) => Ok((
            StatusCode::OK,
            Json(json!({ "data": data, "impact": impact })),
        )),
        None => Ok((StatusCode::OK, Json(json!({ "data": data })))),
    }
}

#[derive(Debug, Deserialize)]
struct DeleteChapterQuery {
    hard: Option<String>,
}

/// DELETE /api/chapters/{id}?hard=true —— 软删除（回收站）或硬删除。
///
/// 与 TS 路由语义一致：
/// - 章节不存在 → 404；
/// - hard=true 且未软删除 → 400「请先移入回收站」；
/// - hard=true 且已在回收站 → 物理删除；
/// - 否则软删除（已软删除则幂等成功）。
async fn delete_chapter(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<DeleteChapterQuery>,
) -> AppResult<Json<Value>> {
    let project_id = project_from_request(&headers, "");
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 X-Project-Id 头部中提供）",
        ));
    }
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    let hard = query.hard.as_deref() == Some("true");
    if hard {
        let mut tx = pool.begin().await?;
        let existing = sqlx::query_as::<_, ChapterRow>(&format!(
            "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
        ))
        .bind(&id)
        .bind(&project_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::not_found("章节不存在"))?;
        // 安全约束：硬删除前必须先软删除（移入回收站）。
        if existing.deleted_at.is_none() {
            return Err(AppError::bad_request("请先移入回收站"));
        }
        let snapshot = snapshot_from_row(&existing);
        let (log_id, impact, report_source) =
            match latest_delete_log(&mut tx, &project_id, &id).await? {
                Some(log) => (Some(log.id), log.impact, "saved"),
                None => {
                    let plan =
                        plan_chapter_cleanup(&mut tx, &project_id, &snapshot, CleanupMode::Delete)
                            .await?;
                    (None, plan.impact, "computed")
                }
            };
        delete_chapter_children(&mut *tx, &id).await?;
        sqlx::query("DELETE FROM chapters WHERE id = ? AND project_id = ?")
            .bind(&id)
            .bind(&project_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        sync_project_word_count(&state, &project_id).await?;
        return Ok(Json(json!({
            "data": {
                "success": true,
                "hard": true,
                "alreadyDeleted": true,
                "logId": log_id,
                "reportSource": report_source,
                "impact": impact,
            }
        })));
    }

    let mut tx = pool.begin().await?;
    let existing = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("章节不存在"))?;

    // 幂等：已软删章节不重复级联、不新增日志。
    if existing.deleted_at.is_some() {
        let snapshot = snapshot_from_row(&existing);
        let (log_id, impact, report_source) =
            match latest_delete_log(&mut tx, &project_id, &id).await? {
                Some(log) => (Some(log.id), log.impact, "saved"),
                None => {
                    let plan =
                        plan_chapter_cleanup(&mut tx, &project_id, &snapshot, CleanupMode::Delete)
                            .await?;
                    (None, plan.impact, "computed")
                }
            };
        tx.commit().await?;
        return Ok(Json(json!({
            "data": {
                "success": true,
                "hard": false,
                "alreadyDeleted": true,
                "logId": log_id,
                "reportSource": report_source,
                "impact": impact,
            }
        })));
    }

    let snapshot = snapshot_from_row(&existing);
    let plan = plan_chapter_cleanup(&mut tx, &project_id, &snapshot, CleanupMode::Delete).await?;
    apply_chapter_cleanup(&mut tx, &plan).await?;
    let now = now_sec();
    sqlx::query(
        "UPDATE chapters SET deleted_at = ?, updated_at = ? WHERE id = ? AND project_id = ?",
    )
    .bind(now)
    .bind(now)
    .bind(&id)
    .bind(&project_id)
    .execute(&mut *tx)
    .await?;
    let log_id = insert_delete_log(
        &mut tx,
        &project_id,
        &snapshot,
        CleanupMode::Delete,
        &plan.impact,
    )
    .await?;
    tx.commit().await?;
    // TS softDeleteChapter / deleteChapter 都会同步项目总字数。
    sync_project_word_count(&state, &project_id).await?;
    Ok(Json(json!({
        "data": {
            "success": true,
            "hard": false,
            "alreadyDeleted": false,
            "logId": log_id,
            "reportSource": "computed",
            "impact": plan.impact,
        }
    })))
}

async fn get_delete_impact(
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
    let mut conn = pool.acquire().await?;
    let existing = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::not_found("章节不存在"))?;
    let snapshot = snapshot_from_row(&existing);
    if existing.deleted_at.is_some() {
        if let Some(log) = latest_delete_log(&mut conn, &project_id, &id).await? {
            return Ok(Json(json!({
                "data": {
                    "impact": log.impact,
                    "alreadyDeleted": true,
                    "logId": log.id,
                    "reportSource": "saved",
                }
            })));
        }
    }
    let plan = plan_chapter_cleanup(&mut conn, &project_id, &snapshot, CleanupMode::Delete).await?;
    Ok(Json(json!({
        "data": {
            "impact": plan.impact,
            "alreadyDeleted": existing.deleted_at.is_some(),
            "logId": Value::Null,
            "reportSource": "computed",
        }
    })))
}

async fn get_delete_log(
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
    let mut conn = pool.acquire().await?;
    let log = latest_delete_log(&mut conn, &project_id, &id)
        .await?
        .ok_or_else(|| AppError::not_found("暂无删除记录"))?;
    let already_deleted: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM chapters WHERE id = ? AND project_id = ? AND deleted_at IS NOT NULL",
    )
    .bind(&id)
    .bind(&project_id)
    .fetch_one(&mut *conn)
    .await?;
    let chapter_exists: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM chapters WHERE id = ? AND project_id = ?")
            .bind(&id)
            .bind(&project_id)
            .fetch_one(&mut *conn)
            .await?;
    Ok(Json(json!({
        "data": delete_log_json(&log, already_deleted > 0 || chapter_exists == 0)
    })))
}

fn delete_log_json(log: &ChapterDeleteLog, already_deleted: bool) -> Value {
    json!({
        "logId": log.id,
        "chapterId": log.chapter_id,
        "chapterTitle": log.chapter_title,
        "chapterOrder": log.chapter_order,
        "wordCount": log.word_count,
        "reason": log.reason,
        "createdAt": db_ts_to_ms(log.created_at),
        "alreadyDeleted": already_deleted,
        "reportSource": "saved",
        "impact": log.impact,
    })
}

fn snapshot_from_row(row: &ChapterRow) -> ChapterSnapshot {
    ChapterSnapshot {
        id: row.id.clone(),
        title: row.title.clone(),
        order: row.order,
        word_count: row.word_count,
        volume_id: row.volume_id.clone(),
    }
}

async fn delete_chapter_children(
    conn: &mut SqliteConnection,
    chapter_id: &str,
) -> AppResult<()> {
    for table in ["annotations", "earmarks", "snapshots", "text_markers"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE chapter_id = ?"))
            .bind(chapter_id)
            .execute(&mut *conn)
            .await?;
    }
    sqlx::query("UPDATE notes SET linked_chapter_id = NULL WHERE linked_chapter_id = ?")
        .bind(chapter_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// POST /api/chapters/{id}/restore —— 仅还原回收站中的章节。
async fn restore_chapter(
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
    let existing = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_optional(&pool)
    .await?;
    let Some(existing) = existing else {
        return Err(AppError::bad_request("章节不在回收站中"));
    };
    if existing.deleted_at.is_none() {
        return Err(AppError::bad_request("章节不在回收站中"));
    }

    // 软删除期间其它章节可能已重排（新建 / 移动 / 卷排序 / 删卷），回收站里的旧
    // order 会与活跃章节撞车：还原时把它放到原卷末尾，并把全书 order 重排为 1..N。
    let mut tx = pool.begin().await?;
    let delete_log_id = latest_delete_log(&mut tx, &project_id, &id)
        .await?
        .map(|log| log.id);
    sqlx::query(
        "UPDATE chapters SET deleted_at = NULL, updated_at = ? WHERE id = ? AND project_id = ?",
    )
        .bind(now_sec())
        .bind(&id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    renumber_chapters_by_volumes(&mut *tx, &project_id, Some(&id)).await?;
    tx.commit().await?;
    sync_project_word_count(&state, &project_id).await?;

    let row = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_one(&pool)
    .await?;
    let mut data = serde_json::to_value(Chapter::from(row))?;
    if let Some(object) = data.as_object_mut() {
        object.insert("cascadeRestored".to_string(), Value::Bool(false));
        object.insert(
            "deleteLogId".to_string(),
            delete_log_id.map(Value::String).unwrap_or(Value::Null),
        );
    }
    Ok(Json(json!({ "data": data })))
}

/// DELETE /api/chapters/projects/{project_id}/trash —— 清空回收站。
async fn empty_trash(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
    // 已软删除的章节在删除时已完成联动清理，这里直接物理删除（与 TS emptyTrash 一致）。
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM chapters WHERE deleted_at IS NOT NULL")
            .fetch_all(&pool)
            .await?;
    let mut tx = pool.begin().await?;
    for id in &ids {
        delete_chapter_children(&mut *tx, id).await?;
        sqlx::query("DELETE FROM chapters WHERE id = ? AND deleted_at IS NOT NULL")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    // TS emptyTrash 仅在确有删除时同步项目总字数。
    if !ids.is_empty() {
        sync_project_word_count(&state, &project_id).await?;
    }
    Ok(Json(json!({
        "data": { "success": true, "removed": ids.len() }
    })))
}

/// 回收站保留时长：30 天（与 TS `SOFT_DELETE_RETENTION_MS` 一致）。
const SOFT_DELETE_RETENTION_SECS: i64 = 30 * 24 * 60 * 60;

/// TS `cleanupExpiredChapters`：跨项目硬删除软删除超过 30 天的章节。
///
/// 由 `list_trash`（即时清理）和 server 的每小时定时器调用。
/// 单个项目失败不影响其它项目。
pub async fn cleanup_expired_chapters(state: &AppState) -> AppResult<usize> {
    let project_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM projects")
        .fetch_all(state.db.main_pool())
        .await?;
    if project_ids.is_empty() {
        return Ok(0);
    }
    let cutoff = now_sec() - SOFT_DELETE_RETENTION_SECS;
    let mut removed = 0usize;

    for project_id in project_ids {
        let result: AppResult<usize> = async {
            let pool = state.db.project_pool(&project_id).await.map_err(internal)?;
            let expired: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM chapters WHERE deleted_at IS NOT NULL AND deleted_at < ?",
            )
            .bind(cutoff)
            .fetch_all(&pool)
            .await?;
            if expired.is_empty() {
                return Ok(0);
            }
            let mut tx = pool.begin().await?;
            for id in &expired {
                delete_chapter_children(&mut *tx, id).await?;
                sqlx::query("DELETE FROM chapters WHERE id = ? AND project_id = ?")
                    .bind(id)
                    .bind(&project_id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            // 与 TS 一致：过期清理走 `service.delete`，不调用 syncProjectWordCount
            // （这些行早已软删除、不计入字数；也不应无谓刷新 projects.updated_at）。
            Ok(expired.len())
        }
        .await;

        match result {
            Ok(count) => removed += count,
            Err(err) => {
                tracing::warn!(project_id = %project_id, "清理过期回收站章节失败: {err}");
            }
        }
    }
    Ok(removed)
}

/// PUT /api/chapters/{id}/reorder —— 按 orderedIds 顺序重排章节。
async fn reorder_chapters(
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
    // `orderedIds` 缺失或形状不合法 → 400（TS zod 语义）。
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
    // 校验与写入放在同一事务内，避免校验通过后、写入前有章节被并发增删导致
    // orderedIds 不再是完整排列，写出重复的 order。
    // 起始章节必须存在且属于当前项目（项目库隔离，仍用 project_id 二次校验）。
    let start_exists = sqlx::query("SELECT 1 FROM chapters WHERE id = ? AND project_id = ?")
        .bind(&id)
        .bind(&project_id)
        .fetch_optional(&mut *tx)
        .await?;
    if start_exists.is_none() {
        return Err(AppError::not_found("章节不存在"));
    }
    // 每个 orderedIds 中的章节也必须属于当前项目，否则视为越权。
    for ordered_id in &ordered_ids_vec {
        let found = sqlx::query("SELECT 1 FROM chapters WHERE id = ? AND project_id = ?")
            .bind(ordered_id)
            .bind(&project_id)
            .fetch_optional(&mut *tx)
            .await?;
        if found.is_none() {
            return Err(AppError::not_found("章节不存在"));
        }
    }
    // orderedIds 必须是本项目全部未删除章节的一个完整排列：缺项或重复都会让
    // 未列出的章节保留旧 order，与重排后的 order 撞车。
    let active_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM chapters WHERE project_id = ? AND deleted_at IS NULL",
    )
    .bind(&project_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut seen = HashSet::new();
    for ordered_id in &ordered_ids_vec {
        if !seen.insert(ordered_id.as_str()) {
            return Err(AppError::bad_request("orderedIds 不能包含重复章节"));
        }
    }
    if seen.len() != active_ids.len() || !active_ids.iter().all(|id| seen.contains(id.as_str())) {
        return Err(AppError::bad_request("orderedIds 必须包含全部未删除章节"));
    }
    for (index, ordered_id) in ordered_ids_vec.iter().enumerate() {
        sqlx::query(
            "UPDATE chapters SET \"order\" = ?, updated_at = ? WHERE id = ? AND project_id = ?",
        )
        .bind(index as i64 + 1)
        .bind(now)
        .bind(ordered_id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }
    // 有卷时，把顺序再按「卷序 → 卷内章序 → 未分卷」归一化：卷内相对顺序按传入的
    // orderedIds 生效，但不会让跨卷的旧客户端重排把 order 与分组顺序弄乱。
    renumber_chapters_by_volumes(&mut *tx, &project_id, None).await?;
    tx.commit().await?;

    Ok(Json(json!({ "data": { "success": true } })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveChapter {
    /// 目标卷 id；`null` / 缺省 = 移到「未分卷」末尾。
    #[serde(default)]
    volume_id: Option<String>,
}

/// PUT /api/chapters/{id}/move —— 把章节移到目标卷（null = 未分卷）的末尾，
/// 随后按「卷序 → 卷内章序 → 未分卷」重排整本书的 `chapters.order`。
async fn move_chapter(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<MoveChapter>,
) -> AppResult<Json<Value>> {
    let project_id = project_from_request(&headers, "");
    if project_id.is_empty() {
        return Err(AppError::bad_request(
            "缺少 projectId（应在 X-Project-Id 头部中提供）",
        ));
    }
    require_project(&state, &project_id).await?;
    let pool = state.db.project_pool(&project_id).await.map_err(internal)?;

    let target = body.volume_id.filter(|value| !value.is_empty());
    let mut tx = pool.begin().await?;
    // 章节与目标卷的存在性校验和写入放在同一事务内：既避免与删卷 / 软删并发留下
    // 悬空 volume_id 或移动回收站里的章节，也保证校验结果与写入时一致。
    let existing = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("章节不存在"))?;
    // 回收站中的章节不参与移动（与详情接口口径一致）。
    if existing.deleted_at.is_some() {
        return Err(AppError::not_found("章节已在回收站"));
    }
    if let Some(volume_id) = target.as_deref() {
        let found = sqlx::query("SELECT 1 FROM volumes WHERE id = ? AND project_id = ?")
            .bind(volume_id)
            .bind(&project_id)
            .fetch_optional(&mut *tx)
            .await?;
        if found.is_none() {
            return Err(AppError::not_found("卷不存在"));
        }
    }

    sqlx::query(
        "UPDATE chapters SET volume_id = ?, updated_at = ? WHERE id = ? AND project_id = ?",
    )
    .bind(target.as_deref())
    .bind(now_sec())
    .bind(&id)
    .bind(&project_id)
    .execute(&mut *tx)
    .await?;
    // volume_id 已更新：重排时会把该章放到目标分组的末尾。
    renumber_chapters_by_volumes(&mut *tx, &project_id, Some(&id)).await?;
    tx.commit().await?;

    let row = sqlx::query_as::<_, ChapterRow>(&format!(
        "{SELECT_CHAPTER} WHERE id = ? AND project_id = ?"
    ))
    .bind(&id)
    .bind(&project_id)
    .fetch_one(&pool)
    .await?;
    Ok(Json(json!({ "data": Chapter::from(row) })))
}

/// 按「卷序 → 卷内章序 → 未分卷」扁平化全书未删除章节，并把 `chapters.order`
/// 重写为 1..N（`order` 始终等于展示顺序）。
///
/// - `place_at_end_of_group`：需要强制放到目标分组末尾的章节 id（移动章节后使用；
///   该章的 `volume_id` 需已更新为目标卷，`None` 表示未分卷）；
/// - 指向已删除 / 未知卷的章节按「未分卷」处理（排在最后）；
/// - 软删除（回收站）里的章节不参与重排，保持原 `order`。
///
/// 调用方负责开启事务：本函数在传入的连接上执行（失败时随事务一起回滚）。
pub(crate) async fn renumber_chapters_by_volumes(
    conn: &mut SqliteConnection,
    project_id: &str,
    place_at_end_of_group: Option<&str>,
) -> AppResult<()> {
    let volume_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM volumes WHERE project_id = ? ORDER BY \"order\" ASC, created_at ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;

    #[derive(Debug, FromRow)]
    struct OrderRow {
        id: String,
        volume_id: Option<String>,
    }
    let rows: Vec<OrderRow> = sqlx::query_as(
        "SELECT id, volume_id FROM chapters WHERE project_id = ? AND deleted_at IS NULL \
         ORDER BY \"order\" ASC, created_at ASC",
    )
    .bind(project_id)
    .fetch_all(&mut *conn)
    .await?;

    // 归组：卷内章节 → Some(volume_id)，未分卷 / 未知卷 → None。
    let group_of = |volume_id: &Option<String>| -> Option<String> {
        volume_id
            .as_ref()
            .filter(|value| volume_ids.iter().any(|id| id == *value))
            .cloned()
    };
    let moved_group: Option<Option<String>> = place_at_end_of_group.and_then(|moved_id| {
        rows.iter()
            .find(|row| row.id == moved_id)
            .map(|row| group_of(&row.volume_id))
    });

    // 分组顺序：各卷（按卷序）→ 未分卷。
    let groups: Vec<Option<String>> = volume_ids
        .iter()
        .map(|id| Some(id.clone()))
        .chain(std::iter::once(None))
        .collect();
    let mut ordered_ids: Vec<String> = Vec::with_capacity(rows.len());
    for group in &groups {
        for row in &rows {
            if Some(row.id.as_str()) == place_at_end_of_group {
                continue;
            }
            if group_of(&row.volume_id) == *group {
                ordered_ids.push(row.id.clone());
            }
        }
        if let (Some(moved_id), Some(moved_group)) = (place_at_end_of_group, &moved_group) {
            if moved_group == group && rows.iter().any(|row| row.id == moved_id) {
                ordered_ids.push(moved_id.to_string());
            }
        }
    }

    let now = now_sec();
    for (index, id) in ordered_ids.iter().enumerate() {
        let new_order = index as i64 + 1;
        sqlx::query(
            "UPDATE chapters SET \"order\" = ?, updated_at = ? \
             WHERE id = ? AND project_id = ? AND \"order\" != ?",
        )
        .bind(new_order)
        .bind(now)
        .bind(id)
        .bind(project_id)
        .bind(new_order)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

fn internal(err: anyhow::Error) -> AppError {
    AppError::internal(err.to_string())
}

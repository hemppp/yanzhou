use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use novel_core::{AppError, AppResult};
use novel_db::{db_ts_to_ms, now_sec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;
use uuid::Uuid;

use crate::common;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/projects", get(list_projects).post(create_project))
        .route(
            "/api/projects/{id}",
            get(get_project).put(update_project).delete(delete_project),
        )
}

#[derive(Debug, FromRow)]
struct ProjectRow {
    id: String,
    user_id: String,
    name: String,
    description: Option<String>,
    cover_image: Option<String>,
    pen_name: Option<String>,
    genre: Option<String>,
    target_word_count: Option<i64>,
    current_word_count: i64,
    mode: Option<String>,
    brief: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    id: String,
    user_id: String,
    name: String,
    description: Option<String>,
    cover_image: Option<String>,
    pen_name: Option<String>,
    genre: Option<String>,
    target_word_count: Option<i64>,
    current_word_count: i64,
    mode: String,
    // TS `rowToModel` 把 NULL 的 brief 还原为 undefined，所有响应都省略该键；
    // 列表 / 详情 / 更新亦如此，故直接在行类型上统一跳过。
    #[serde(skip_serializing_if = "Option::is_none")]
    brief: Option<Value>,
    created_at: i64,
    updated_at: i64,
}

impl From<ProjectRow> for Project {
    fn from(row: ProjectRow) -> Self {
        Self {
            id: row.id,
            user_id: row.user_id,
            name: row.name,
            description: row.description,
            cover_image: row.cover_image,
            pen_name: row.pen_name,
            genre: row.genre,
            target_word_count: row.target_word_count,
            current_word_count: row.current_word_count,
            mode: row.mode.unwrap_or_else(|| "manual".to_string()),
            brief: row
                .brief
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok()),
            created_at: db_ts_to_ms(row.created_at),
            updated_at: db_ts_to_ms(row.updated_at),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProject {
    pub id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub cover_image: Option<String>,
    pub pen_name: Option<String>,
    pub genre: Option<String>,
    pub target_word_count: Option<i64>,
    pub current_word_count: Option<i64>,
    pub mode: Option<String>,
    pub brief: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProject {
    pub name: Option<String>,
    pub description: Option<String>,
    pub cover_image: Option<String>,
    pub pen_name: Option<String>,
    pub genre: Option<String>,
    pub target_word_count: Option<i64>,
    pub current_word_count: Option<i64>,
    pub mode: Option<String>,
    pub brief: Option<Value>,
}

const SELECT_PROJECT: &str = "SELECT id, user_id, name, description, cover_image, pen_name, genre, \
     target_word_count, current_word_count, mode, brief, created_at, updated_at FROM projects";

async fn list_projects(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let user_id = state.db.ensure_local_user().await.map_err(internal)?;
    let rows = sqlx::query_as::<_, ProjectRow>(&format!(
        "{SELECT_PROJECT} WHERE user_id = ? ORDER BY updated_at DESC"
    ))
    .bind(user_id)
    .fetch_all(state.db.main_pool())
    .await?;
    let data: Vec<Project> = rows.into_iter().map(Project::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn get_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let user_id = state.db.ensure_local_user().await.map_err(internal)?;
    let row = sqlx::query_as::<_, ProjectRow>(&format!(
        "{SELECT_PROJECT} WHERE id = ? AND user_id = ?"
    ))
    .bind(&id)
    .bind(user_id)
    .fetch_optional(state.db.main_pool())
    .await?
    .ok_or_else(|| AppError::not_found("项目不存在"))?;
    Ok(Json(json!({ "data": Project::from(row) })))
}

async fn create_project(
    State(state): State<AppState>,
    Json(body): Json<CreateProject>,
) -> AppResult<(axum::http::StatusCode, Json<Value>)> {
    // 与 TS zod `name: z.string().min(1)` 一致：只拒绝空串，纯空白是合法名称；
    // 名称原样入库（不做 trim），避免与 TS 数据产生差异。
    let name = body.name.as_str();
    if name.is_empty() {
        return Err(AppError::bad_request("项目名称不能为空"));
    }
    let mode = body.mode.as_deref().unwrap_or("manual");
    if mode != "manual" && mode != "auto" {
        return Err(AppError::bad_request("mode 必须是 manual 或 auto"));
    }

    let user_id = state.db.ensure_local_user().await.map_err(internal)?;
    let id = body.id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let now = now_sec();
    let brief = body
        .brief
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;

    sqlx::query(
        "INSERT INTO projects (id, user_id, name, description, cover_image, pen_name, genre, \
         target_word_count, current_word_count, mode, brief, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&user_id)
    .bind(name)
    .bind(&body.description)
    .bind(&body.cover_image)
    .bind(&body.pen_name)
    .bind(&body.genre)
    .bind(body.target_word_count)
    .bind(body.current_word_count.unwrap_or(0))
    .bind(mode)
    .bind(&brief)
    .bind(now)
    .bind(now)
    .execute(state.db.main_pool())
    .await?;

    let row = sqlx::query_as::<_, ProjectRow>(&format!("{SELECT_PROJECT} WHERE id = ?"))
        .bind(&id)
        .fetch_one(state.db.main_pool())
        .await?;
    // TS create 响应的 payload 把 nullish 字段统一 `?? undefined`，
    // 未提供的 description/coverImage/... 会被 JSON 丢弃，这里保持同样语义。
    let data = common::omit_null_keys(
        &Project::from(row),
        &[
            "description",
            "coverImage",
            "penName",
            "genre",
            "targetWordCount",
            "brief",
        ],
    )?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(json!({ "data": data })),
    ))
}

async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProject>,
) -> AppResult<(axum::http::StatusCode, Json<Value>)> {
    // TS updateProjectSchema: `name: z.string().min(1).optional()`。
    if body.name.as_deref().is_some_and(str::is_empty) {
        return Err(AppError::bad_request("项目名称不能为空"));
    }
    if let Some(mode) = body.mode.as_deref() {
        if mode != "manual" && mode != "auto" {
            return Err(AppError::bad_request("mode 必须是 manual 或 auto"));
        }
    }

    let user_id = state.db.ensure_local_user().await.map_err(internal)?;
    let existing = sqlx::query_as::<_, ProjectRow>(&format!(
        "{SELECT_PROJECT} WHERE id = ? AND user_id = ?"
    ))
    .bind(&id)
    .bind(&user_id)
    .fetch_optional(state.db.main_pool())
    .await?;

    // PUT upsert：不存在则按创建处理并返回 201（TS 路由同语义）。
    let Some(existing) = existing else {
        let name = body
            .name
            .ok_or_else(|| AppError::bad_request("项目名称不能为空"))?;
        return create_project(
            State(state),
            Json(CreateProject {
                id: Some(id),
                name,
                description: body.description,
                cover_image: body.cover_image,
                pen_name: body.pen_name,
                genre: body.genre,
                target_word_count: body.target_word_count,
                current_word_count: body.current_word_count,
                mode: body.mode,
                brief: body.brief,
            }),
        )
        .await;
    };

    let now = now_sec();
    // TS 只在 brief 为 truthy 时覆盖（`null`/缺省都表示「不动已有设定」）。
    let brief = match body.brief {
        Some(value) => Some(serde_json::to_string(&value)?),
        None => existing.brief,
    };

    sqlx::query(
        "UPDATE projects SET name = ?, description = ?, cover_image = ?, pen_name = ?, genre = ?, \
         target_word_count = ?, current_word_count = ?, mode = ?, brief = ?, updated_at = ? WHERE id = ?",
    )
    .bind(body.name.unwrap_or(existing.name))
    .bind(body.description.or(existing.description))
    .bind(body.cover_image.or(existing.cover_image))
    .bind(body.pen_name.or(existing.pen_name))
    .bind(body.genre.or(existing.genre))
    .bind(body.target_word_count.or(existing.target_word_count))
    .bind(body.current_word_count.unwrap_or(existing.current_word_count))
    .bind(body.mode.or(existing.mode))
    .bind(brief)
    .bind(now)
    .bind(&id)
    .execute(state.db.main_pool())
    .await?;

    let row = sqlx::query_as::<_, ProjectRow>(&format!("{SELECT_PROJECT} WHERE id = ?"))
        .bind(&id)
        .fetch_one(state.db.main_pool())
        .await?;
    Ok((
        axum::http::StatusCode::OK,
        Json(json!({ "data": Project::from(row) })),
    ))
}

async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let user_id = state.db.ensure_local_user().await.map_err(internal)?;
    let result = sqlx::query("DELETE FROM projects WHERE id = ? AND user_id = ?")
        .bind(&id)
        .bind(user_id)
        .execute(state.db.main_pool())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("项目不存在"));
    }
    // 与 TS `deleteProject` 一致：同步删除项目库文件（失败只告警，不阻塞主库删除）。
    if let Err(err) = state.db.delete_project_db(&id).await {
        tracing::warn!(project_id = %id, "删除项目库文件失败: {err}");
    }
    Ok(Json(json!({ "data": { "success": true } })))
}

fn internal(err: anyhow::Error) -> AppError {
    AppError::internal(err.to_string())
}

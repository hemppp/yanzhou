//! 写作统计（writing_stats）路由：与 TS `modules/stats.ts` + `stats-service.ts` 对齐。
//!
//! 已覆盖：项目列表、创建、删除、汇总（GET `/projects/:projectId/summary`）。
//! 没有更新接口（与 TS 一致）。
//!
//! 与 TS 的已知差异：
//! - zod 校验失败原返回 `VALIDATION_ERROR`，本实现统一 400 `BAD_REQUEST`；
//! - 创建响应对缺省的 `chapterId` / `duration` 予以省略（TS 中序列化为 undefined 被 JSON
//!   丢弃）；列表响应则保留 `null`（TS 从数据库读出的 null）；
//! - `date` 仅做 `YYYY-MM-DD` 字面格式校验（与 TS 正则一致，不校验真实日历日期）。

use std::collections::{BTreeMap, HashSet};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration as ChronoDuration, NaiveDate, Utc};
use novel_core::{AppError, AppResult};
use novel_db::now_sec;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;

use crate::common;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/stats/projects/{project_id}", get(list_stats))
        .route(
            "/api/stats/projects/{project_id}/summary",
            get(stats_summary),
        )
        .route("/api/stats", post(create_stats))
        .route("/api/stats/{id}", axum::routing::delete(delete_stats))
}

#[derive(Debug, FromRow)]
struct StatsRow {
    #[allow(dead_code)]
    id: String,
    project_id: String,
    date: String,
    word_count: i64,
    chapter_id: Option<String>,
    duration: Option<i64>,
    #[allow(dead_code)]
    created_at: i64,
    #[allow(dead_code)]
    updated_at: i64,
}

/// 列表响应：TS `listStats` 去掉 id/createdAt/updatedAt，但保留数据库中的 null。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatsView {
    project_id: String,
    date: String,
    word_count: i64,
    chapter_id: Option<String>,
    duration: Option<i64>,
}

impl From<&StatsRow> for StatsView {
    fn from(row: &StatsRow) -> Self {
        Self {
            project_id: row.project_id.clone(),
            date: row.date.clone(),
            word_count: row.word_count,
            chapter_id: row.chapter_id.clone(),
            duration: row.duration,
        }
    }
}

/// 创建响应：TS `createStats` 返回对象中缺省字段为 undefined，序列化时被省略。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatsCreatedView {
    project_id: String,
    date: String,
    word_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    chapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration: Option<i64>,
}

const SELECT_STATS: &str = "SELECT id, project_id, date, word_count, chapter_id, duration, \
     created_at, updated_at FROM writing_stats";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub date: Option<String>,
    pub word_count: Option<i64>,
    pub chapter_id: Option<String>,
    // None = 字段缺失；Some(None) = 显式 null；Some(Some(v)) = 数值。
    #[serde(default, deserialize_with = "common::double_option")]
    pub duration: Option<Option<i64>>,
}

async fn list_stats(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = fetch_stats_rows(&pool, &project_id).await?;
    let data: Vec<StatsView> = rows.iter().map(StatsView::from).collect();
    Ok(Json(json!({ "data": data })))
}

async fn create_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<StatsInput>,
) -> AppResult<(StatusCode, Json<Value>)> {
    let project_id = common::extract_project_id(&headers, None);
    // TS：body.projectId 由 zod 要求 min(1)，但最终以 URL/header 的 projectId 为准。
    body.project_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("projectId 不能为空"))?;
    let date = body
        .date
        .clone()
        .ok_or_else(|| AppError::bad_request("date 不能为空"))?;
    if !is_date_format(&date) {
        return Err(AppError::bad_request("日期格式必须YYYY-MM-DD"));
    }
    let word_count = body
        .word_count
        .ok_or_else(|| AppError::bad_request("wordCount 不能为空"))?;
    if word_count < 0 {
        return Err(AppError::bad_request("wordCount 不能为负数"));
    }
    // 显式 null 与缺失等价（TS：`data.duration ?? undefined`）。
    let duration = match body.duration {
        Some(Some(value)) => {
            if value < 0 {
                return Err(AppError::bad_request("duration 不能为负数"));
            }
            Some(value)
        }
        Some(None) | None => None,
    };

    let pool = common::open_project(&state, &project_id).await?;
    let id = common::resolve_entity_id(body.id.clone());
    let now = now_sec();
    sqlx::query(
        "INSERT INTO writing_stats (id, project_id, date, word_count, chapter_id, duration, \
         created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&project_id)
    .bind(&date)
    .bind(word_count)
    .bind(&body.chapter_id)
    .bind(duration)
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": StatsCreatedView {
                project_id,
                date,
                word_count,
                chapter_id: body.chapter_id,
                duration,
            }
        })),
    ))
}

async fn delete_stats(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<Value>> {
    let project_id = common::extract_project_id(&headers, None);
    let pool = common::open_project(&state, &project_id).await?;
    let existing = sqlx::query("SELECT 1 FROM writing_stats WHERE id = ?")
        .bind(&id)
        .fetch_optional(&pool)
        .await?;
    if existing.is_none() {
        return Err(AppError::not_found("统计记录不存在"));
    }
    sqlx::query("DELETE FROM writing_stats WHERE id = ?")
        .bind(&id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({ "data": { "success": true } })))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DayWords {
    date: String,
    words: i64,
}

async fn stats_summary(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> AppResult<Json<Value>> {
    let pool = common::open_project(&state, &project_id).await?;
    let rows = fetch_stats_rows(&pool, &project_id).await?;

    let total_words: i64 = rows.iter().map(|r| r.word_count).sum();
    let dates: HashSet<&str> = rows.iter().map(|r| r.date.as_str()).collect();
    let total_days = dates.len() as i64;

    let today = Utc::now().date_naive();
    let today_str = today.format("%Y-%m-%d").to_string();
    let today_words: i64 = rows
        .iter()
        .filter(|r| r.date == today_str)
        .map(|r| r.word_count)
        .sum();

    // 最近 7 天，按从旧到新输出（TS 先构造 last7Days 再映射）。
    let mut last7_days: Vec<DayWords> = Vec::with_capacity(7);
    for offset in (0..=6).rev() {
        let day = (today - ChronoDuration::days(offset))
            .format("%Y-%m-%d")
            .to_string();
        let words: i64 = rows
            .iter()
            .filter(|r| r.date == day)
            .map(|r| r.word_count)
            .sum();
        last7_days.push(DayWords { date: day, words });
    }
    let last7_days_total: i64 = last7_days.iter().map(|d| d.words).sum();

    // 按日期聚合（BTreeMap 天然升序，对应 TS sort()）。
    let mut by_date: BTreeMap<String, i64> = BTreeMap::new();
    for row in &rows {
        *by_date.entry(row.date.clone()).or_insert(0) += row.word_count;
    }
    let mut streak_days: i64 = 0;
    let mut max_streak: i64 = 0;
    let mut prev: Option<NaiveDate> = None;
    for date in by_date.keys() {
        let current = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok();
        let consecutive = match (prev, current) {
            (Some(p), Some(c)) => c.signed_duration_since(p).num_days() == 1,
            _ => false,
        };
        if streak_days == 0 {
            streak_days = 1;
        } else if consecutive {
            streak_days += 1;
        } else {
            max_streak = max_streak.max(streak_days);
            streak_days = 1;
        }
        prev = current;
    }
    max_streak = max_streak.max(streak_days);

    let avg_per_day = if total_days > 0 {
        (total_words as f64 / total_days as f64).round() as i64
    } else {
        0
    };

    Ok(Json(json!({
        "data": {
            "totalWords": total_words,
            "totalDays": total_days,
            "todayWords": today_words,
            "last7Days": last7_days,
            "last7DaysTotal": last7_days_total,
            "maxStreak": max_streak,
            "avgPerDay": avg_per_day,
        }
    })))
}

async fn fetch_stats_rows(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> AppResult<Vec<StatsRow>> {
    let rows = sqlx::query_as::<_, StatsRow>(&format!(
        "{SELECT_STATS} WHERE project_id = ? ORDER BY rowid ASC"
    ))
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// 与 TS 正则 `^\d{4}-\d{2}-\d{2}$` 一致：只校验字面格式，不校验真实日期。
fn is_date_format(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}

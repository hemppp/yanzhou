//! Eight axum endpoints under `/api/fanqie`.

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{FanqieError, FanqieResult};
use crate::jobs::JobRequest;
use crate::parser::{self, MAX_INPUT_LENGTH};
use crate::types::{DownloadResult, JobStatus};
use crate::FanqieState;

pub fn router(state: FanqieState) -> Router {
    Router::new()
        .route("/api/fanqie/health", get(health))
        .route("/api/fanqie/parse", post(parse))
        .route("/api/fanqie/chapters", get(chapters))
        .route("/api/fanqie/chapter", get(chapter))
        .route("/api/fanqie/download", post(download))
        .route("/api/fanqie/progress/{jobId}", get(progress))
        .route("/api/fanqie/result/{jobId}", get(result))
        .route("/api/fanqie/cancel/{jobId}", post(cancel))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(no_store))
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({ "data": { "ok": true } }))
}

async fn parse(
    State(state): State<FanqieState>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(value)) => value,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return rejection.into_response();
            }
            return FanqieError::invalid_input("请求体不是合法 JSON").into_response();
        }
    };
    let input = body
        .get("input")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if input.is_empty() {
        return FanqieError::invalid_input("请输入番茄小说链接、分享文案或书号").into_response();
    }
    if input.encode_utf16().count() > MAX_INPUT_LENGTH {
        return FanqieError::invalid_input(format!(
            "分享文案过长（最多 {MAX_INPUT_LENGTH} 字符）"
        ))
        .into_response();
    }

    let timeout = state.config().parse_timeout;
    let metadata = timed(
        timeout,
        "解析超时，请稍后重试",
        state.crawler().parse_book(input),
    )
    .await;
    api(metadata.map(|metadata| Json(json!({ "data": metadata }))))
}

async fn chapters(
    State(state): State<FanqieState>,
    query: Result<Query<HashMap<String, String>>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let query = match query {
        Ok(Query(query)) => query,
        Err(_) => {
            return FanqieError::invalid_input("请提供番茄小说 bookId").into_response();
        }
    };
    let book_id = match parser::normalize_book_id(query.get("bookId").map(String::as_str)) {
        Ok(book_id) => book_id,
        Err(error) => return error.into_response(),
    };
    let timeout = state.config().chapters_timeout;
    let preview = timed(
        timeout,
        "获取章节目录超时，请稍后重试",
        state
            .crawler()
            .chapter_preview(&book_id, &state.cancel_token()),
    )
    .await;
    api(preview.map(|preview| Json(json!({ "data": preview }))))
}

async fn chapter(
    State(state): State<FanqieState>,
    query: Result<Query<HashMap<String, String>>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let query = match query {
        Ok(Query(query)) => query,
        Err(_) => return FanqieError::invalid_input("章节序号必须是正整数").into_response(),
    };
    let book_id = match parser::normalize_book_id(query.get("bookId").map(String::as_str)) {
        Ok(book_id) => book_id,
        Err(error) => return error.into_response(),
    };
    let index = match positive_index(query.get("index").map(String::as_str)) {
        Ok(index) => index,
        Err(error) => return error.into_response(),
    };
    let timeout = state.config().chapter_timeout;
    let content = timed(
        timeout,
        "获取章节正文超时，请稍后重试",
        state
            .crawler()
            .chapter_content(&book_id, index, &state.cancel_token()),
    )
    .await;
    api(content.map(|content| Json(json!({ "data": content }))))
}

async fn download(
    State(state): State<FanqieState>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(value)) => value,
        Err(rejection) => {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return rejection.into_response();
            }
            return FanqieError::invalid_input("请求体不是合法 JSON").into_response();
        }
    };
    let book_id = match book_id_from_value(body.get("bookId")) {
        Ok(book_id) => book_id,
        Err(error) => return error.into_response(),
    };
    let start_chapter = match int_option(body.get("startChapter"), "startChapter") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let end_chapter = match int_option(body.get("endChapter"), "endChapter") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    if let (Some(start), Some(end)) = (start_chapter, end_chapter) {
        if start > end {
            return FanqieError::invalid_range("起始章节不能大于结束章节").into_response();
        }
    }

    let token = state.cancel_token();
    let timeout = state.config().precheck_timeout;
    let metadata = timed(
        timeout,
        "解析书籍信息超时，请稍后重试",
        state.crawler().metadata(&book_id, &token),
    )
    .await;
    let metadata = match metadata {
        Ok(metadata) => metadata,
        Err(error) => return error.into_response(),
    };

    let chapter_count = metadata.chapter_count;
    let start = start_chapter.unwrap_or(1);
    let mut end = end_chapter.or_else(|| (chapter_count > 0).then_some(chapter_count));
    if chapter_count > 0 {
        if start > chapter_count {
            return FanqieError::invalid_range(format!(
                "起始章节超出范围（共 {chapter_count} 章）"
            ))
            .into_response();
        }
        if end.is_some_and(|end| end > chapter_count) {
            return FanqieError::invalid_range(format!(
                "结束章节超出范围（共 {chapter_count} 章）"
            ))
            .into_response();
        }
        end.get_or_insert(chapter_count);
    }
    if start > 0 && end.is_some_and(|end| start > end) {
        return FanqieError::invalid_range("起始章节不能大于结束章节").into_response();
    }

    match state.jobs().enqueue(JobRequest {
        book_id,
        start_chapter: Some(start as usize),
        end_chapter: end.map(|value| value as usize),
    }) {
        Ok(job_id) => Json(json!({ "data": { "jobId": job_id } })).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn progress(
    State(state): State<FanqieState>,
    Path(job_id): Path<String>,
) -> Response {
    match state.jobs().get(&job_id) {
        Some(progress) => Json(json!({ "data": progress })).into_response(),
        None => job_not_found().into_response(),
    }
}

async fn result(
    State(state): State<FanqieState>,
    Path(job_id): Path<String>,
) -> Response {
    let Some(progress) = state.jobs().get(&job_id) else {
        return job_not_found().into_response();
    };
    if progress.status != JobStatus::Done {
        let reason = progress
            .error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_else(|| format!("当前状态：{}", progress.status.as_str()));
        return FanqieError::new(
            crate::error::ErrorCode::JobNotDone,
            format!("下载尚未完成（{reason}）"),
        )
        .into_response();
    }
    let Some(download) = state.jobs().get_result(&job_id) else {
        return FanqieError::new(
            crate::error::ErrorCode::JobNotDone,
            "下载结果已过期，请重新下载",
        )
        .into_response();
    };
    Json(json!({ "data": JobResultPayload { job_id, result: download.as_ref() } })).into_response()
}

async fn cancel(
    State(state): State<FanqieState>,
    Path(job_id): Path<String>,
) -> Response {
    match state.jobs().cancel(&job_id) {
        Ok(()) => Json(json!({ "data": { "ok": true } })).into_response(),
        Err(error) => error.into_response(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JobResultPayload<'a> {
    job_id: String,
    #[serde(flatten)]
    result: &'a DownloadResult,
}

fn api<T: IntoResponse>(value: FanqieResult<T>) -> Response {
    match value {
        Ok(value) => value.into_response(),
        Err(error) => error.into_response(),
    }
}

fn job_not_found() -> FanqieError {
    FanqieError::new(
        crate::error::ErrorCode::JobNotFound,
        "下载任务不存在或已过期",
    )
}

async fn timed<T>(
    timeout: Duration,
    message: &'static str,
    future: impl std::future::Future<Output = FanqieResult<T>>,
) -> FanqieResult<T> {
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| FanqieError::timeout(message))?
}

fn book_id_from_value(value: Option<&Value>) -> FanqieResult<String> {
    let Some(value) = value else {
        return Err(FanqieError::invalid_input("请提供番茄小说 bookId"));
    };
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                value.to_string()
            } else if let Some(value) = number.as_u64() {
                value.to_string()
            } else {
                return Err(FanqieError::invalid_input("bookId 必须是 10-25 位数字"));
            }
        }
        _ => {
            return Err(FanqieError::invalid_input(
                "bookId 必须是 10-25 位数字",
            ));
        }
    };
    parser::normalize_book_id(Some(&text))
}

fn int_option(value: Option<&Value>, field: &str) -> FanqieResult<Option<i64>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let parsed = match value {
        Value::String(text) if text.trim().is_empty() => return Ok(None),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        Value::Number(number) => number.as_f64(),
        _ => None,
    };
    let Some(parsed) = parsed else {
        return Err(FanqieError::invalid_range(format!("{field} 必须是正整数")));
    };
    if !parsed.is_finite() || parsed.fract() != 0.0 || parsed < 1.0 || parsed > i64::MAX as f64 {
        return Err(FanqieError::invalid_range(format!("{field} 必须是正整数")));
    }
    Ok(Some(parsed as i64))
}

fn positive_index(value: Option<&str>) -> FanqieResult<usize> {
    let value = value.unwrap_or("").trim();
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(FanqieError::invalid_input("章节序号必须是正整数"));
    }
    let parsed = value
        .parse::<usize>()
        .map_err(|_| FanqieError::invalid_input("章节序号必须是正整数"))?;
    if parsed == 0 {
        return Err(FanqieError::invalid_input("章节序号必须是正整数"));
    }
    Ok(parsed)
}

async fn no_store(request: axum::extract::Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn book_id_accepts_twenty_five_digit_string() {
        let book_id = book_id_from_value(Some(&json!("1234567890123456789012345"))).unwrap();
        assert_eq!(book_id, "1234567890123456789012345");
    }

    #[test]
    fn book_id_accepts_exact_integer_number() {
        let book_id = book_id_from_value(Some(&json!(7682836637625093182u64))).unwrap();
        assert_eq!(book_id, "7682836637625093182");
    }

    #[test]
    fn book_id_rejects_lossy_float_number() {
        let value: Value = serde_json::from_str("1234567890123456789012345").unwrap();
        assert!(value.is_number());
        assert!(book_id_from_value(Some(&value)).is_err());
    }
}


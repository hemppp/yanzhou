//! Public error contract for the built-in Fanqie module.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::json;

/// Error code exposed through the HTTP API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidInput,
    InvalidRange,
    BookNotFound,
    JobNotFound,
    JobNotDone,
    Busy,
    RateLimited,
    CaptchaRequired,
    UpstreamError,
    UpstreamTimeout,
    InternalError,
    Canceled,
    JobTimeout,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "INVALID_INPUT",
            Self::InvalidRange => "INVALID_RANGE",
            Self::BookNotFound => "BOOK_NOT_FOUND",
            Self::JobNotFound => "JOB_NOT_FOUND",
            Self::JobNotDone => "JOB_NOT_DONE",
            Self::Busy => "BUSY",
            Self::RateLimited => "RATE_LIMITED",
            Self::CaptchaRequired => "CAPTCHA_REQUIRED",
            Self::UpstreamError => "UPSTREAM_ERROR",
            Self::UpstreamTimeout => "UPSTREAM_TIMEOUT",
            Self::InternalError => "INTERNAL_ERROR",
            Self::Canceled => "CANCELED",
            Self::JobTimeout => "JOB_TIMEOUT",
        }
    }

    pub fn status(self) -> StatusCode {
        match self {
            Self::InvalidInput | Self::InvalidRange => StatusCode::BAD_REQUEST,
            Self::BookNotFound | Self::JobNotFound => StatusCode::NOT_FOUND,
            Self::JobNotDone | Self::Canceled | Self::JobTimeout => StatusCode::CONFLICT,
            Self::Busy | Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::CaptchaRequired | Self::UpstreamError => StatusCode::BAD_GATEWAY,
            Self::UpstreamTimeout => StatusCode::GATEWAY_TIMEOUT,
            Self::InternalError => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// Module error. The message is intentionally user-facing: the web client
/// displays it directly in a toast.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct FanqieError {
    pub code: ErrorCode,
    pub message: String,
}

pub type FanqieResult<T> = Result<T, FanqieError>;

impl FanqieError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn invalid_range(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRange, message)
    }

    pub fn book_not_found() -> Self {
        Self::new(
            ErrorCode::BookNotFound,
            "没有找到这本书，可能已下架或 bookId 不正确",
        )
    }

    pub fn upstream(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UpstreamError, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UpstreamTimeout, message)
    }

    pub fn canceled() -> Self {
        Self::new(ErrorCode::Canceled, "已取消")
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InternalError, message)
    }
}

impl IntoResponse for FanqieError {
    fn into_response(self) -> Response {
        let status = self.code.status();
        let body = Json(json!({
            "error": {
                "code": self.code.as_str(),
                "message": self.message,
            }
        }));
        (status, body).into_response()
    }
}


//! 番茄协议层（净室 Rust 实现）。
//!
//! 本 crate 只承载协议与解析能力，不依赖 HTTP 框架、数据库或业务状态。
//! 当前阶段先提供可接线的公共 API；签名、字体表和 APP 网关实现随后补齐。

#![forbid(unsafe_code)]

pub mod app_api;
pub mod crypto;
pub mod directory;
pub mod font;
pub mod font_map;
pub mod html;
pub mod http;
pub mod landing;
pub mod reader;
pub mod signer;

mod signer_consts;

use std::collections::HashMap;

/// 协议层统一错误。
///
/// 业务层负责把这里的错误映射到 `/api/fanqie` 的公开错误码；协议层不决定
/// HTTP 状态码，也不读取环境变量。
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("book not found")]
    BookNotFound,
    #[error("captcha required")]
    CaptchaRequired,
    #[error("rate limited")]
    RateLimited,
    #[error("upstream timeout")]
    Timeout,
    #[error("upstream error: {0}")]
    Upstream(String),
    #[error("empty response: {0}")]
    EmptyResponse(String),
    #[error("content key invalid")]
    KeyInvalid,
    #[error("font mapping uncovered")]
    FontUncovered,
}

/// 正文 itemId → 解密后的文本。
pub type ChapterTextMap = HashMap<String, String>;

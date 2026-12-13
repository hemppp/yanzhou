//! 共享基础层：配置、错误、通用类型。

pub mod config;
pub mod error;

pub use config::Config;
pub use error::{AppError, AppResult};

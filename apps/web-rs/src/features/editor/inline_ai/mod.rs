//! 内联 AI 前端（P0：Ghost 预判）。
//!
//! 设计稿：`docs/design/ghost-inline-continuation-design.md`。
//! - [`ghost`] 停笔预判组件（光标锚点、前后文、输入即取消、冷却与缓存）；
//! - 设置项读写（`nm:web-rs:ghost-enabled` / `nm:web-rs:ghost-length`）。
//!
//! 内联续写（`Ctrl+Enter` / 选区改写）属于 P1，后续在此模块扩展。

pub mod ghost;

pub use ghost::GhostText;

use crate::features::settings::storage::{storage_get, storage_set};

/// 设置 → 写作辅助：Ghost 预判开关。
pub const GHOST_ENABLED_KEY: &str = "nm:web-rs:ghost-enabled";
/// 设置 → 写作辅助：Ghost 长度档位（short / medium / long）。
pub const GHOST_LENGTH_KEY: &str = "nm:web-rs:ghost-length";

/// Ghost 长度档位（与后端 `maxChars` 8..=40 对应）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostLength {
    Short,
    Medium,
    Long,
}

impl GhostLength {
    pub const ALL: [GhostLength; 3] = [Self::Short, Self::Medium, Self::Long];

    pub fn key(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Medium => "medium",
            Self::Long => "long",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "短（约 12 字）",
            Self::Medium => "中（约 18 字）",
            Self::Long => "长（约 32 字）",
        }
    }

    /// 单次建议的最大字数（后端限制 8..=40）。
    pub fn max_chars(self) -> i64 {
        match self {
            Self::Short => 12,
            Self::Medium => 18,
            Self::Long => 32,
        }
    }

    pub fn from_key(value: &str) -> Self {
        match value.trim() {
            "short" => Self::Short,
            "long" => Self::Long,
            _ => Self::Medium,
        }
    }
}

/// Ghost 预判是否开启（默认开启）。
pub fn ghost_enabled() -> bool {
    match storage_get(GHOST_ENABLED_KEY) {
        Some(value) => value != "0" && value != "false",
        None => true,
    }
}

pub fn set_ghost_enabled(enabled: bool) {
    storage_set(GHOST_ENABLED_KEY, if enabled { "1" } else { "0" });
}

/// 当前长度档位（默认中）。
pub fn ghost_length() -> GhostLength {
    storage_get(GHOST_LENGTH_KEY)
        .map(|value| GhostLength::from_key(&value))
        .unwrap_or(GhostLength::Medium)
}

pub fn set_ghost_length(length: GhostLength) {
    storage_set(GHOST_LENGTH_KEY, length.key());
}

/// 当前档位对应的 `maxChars`。
pub fn ghost_max_chars() -> i64 {
    ghost_length().max_chars()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_presets_stay_in_backend_range() {
        for length in GhostLength::ALL {
            let chars = length.max_chars();
            assert!((8..=40).contains(&chars), "{length:?} -> {chars}");
            assert_eq!(GhostLength::from_key(length.key()), length);
        }
        assert_eq!(GhostLength::from_key("unknown"), GhostLength::Medium);
    }
}

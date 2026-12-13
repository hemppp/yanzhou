//! 插件 Web 面（F8）。
//!
//! 两条路径：
//!
//! 1. **内置迁移**（全 Rust / Leptos）：
//!    - [`types`]    —— 公共描述类型；
//!    - [`registry`] —— Leptos 信号驱动的注册表；
//!    - [`builtin`]  —— 7 个有 Web 入口插件的元数据 + TODO 占位；
//!    - [`host`]     —— [`PluginPanelHost`] 面板宿主组件。
//! 2. **兼容层**（动态第三方插件）：
//!    - [`compat`]   —— iframe 宿主 + postMessage 协议
//!      （hello / register-panel / open-panel / api-fetch）。
//!
//! 对外入口：
//!
//! ```ignore
//! use crate::features::plugins::{use_plugin_registry, PluginPanelHost, PluginRegistry};
//!
//! let registry = use_plugin_registry();
//! crate::features::plugins::register_builtin(&registry);
//! ```
//!
//! 本模块不修改 `app.rs`，由协调者后续接线。

// 骨架阶段：注册表 / 兼容层 / 宿主尚未接进壳层，`dead_code` 警告属预期；
// 接线后应删除本行，让真正未使用的 API 重新暴露出来。
#![allow(dead_code)]

pub mod builtin;
pub mod compat;
pub mod host;
pub mod registry;
pub mod types;

// 本模块尚未接入 app.rs / shell，以下 re-export 是给协调者接线的公开入口；
// 在接线前 crate 内部暂时无人引用，故显式允许未使用导入（与 editor 等迁移中模块一致）。
#[allow(unused_imports)]
pub use builtin::register_builtin;
#[allow(unused_imports)]
pub use compat::{IframePluginHost, PROTOCOL_VERSION};
#[allow(unused_imports)]
pub use host::PluginPanelHost;
#[allow(unused_imports)]
pub use registry::{use_plugin_registry, PluginRegistry, Unregister};
#[allow(unused_imports)]
pub use types::*;

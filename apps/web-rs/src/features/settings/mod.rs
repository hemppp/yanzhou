//! settings 功能域：设置页各分区（对应 `apps/web/src/pages/SettingsPage.tsx`
//! 与 `apps/web/src/components/settings/*`）。
//!
//! - [`general`]    每日目标 / 自动保存间隔 / 快捷键
//! - [`appearance`] 主题 / 明暗 / 字体
//! - [`ai`]         `/ai/config` 提供商与生成参数
//! - [`plugins`]    `/plugin-manager` 插件列表与启停
//! - [`update`]     桌面更新能力探测（浏览器模式提示）
//! - [`storage`]    本地持久化与 `<html>` 主题/字体应用

pub mod ai;
pub mod appearance;
pub mod general;
pub mod plugins;
pub mod security;
pub mod storage;
pub mod update;

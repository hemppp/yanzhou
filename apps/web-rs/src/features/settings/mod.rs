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

/// 进入设置页时记下来源路径的 sessionStorage 键。
const SETTINGS_RETURN_KEY: &str = "nm:settings-return";

/// 在跳转到设置页前调用：把当前页面路径存入 sessionStorage，
/// 供设置页「返回」按钮回到来源页（项目页 / 书架 / 写作壳）。
pub fn remember_settings_return_path() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(Some(storage)) = window.session_storage() else {
        return;
    };
    let loc = window.location();
    let Ok(path) = loc.pathname() else {
        return;
    };
    if path.starts_with("/settings") {
        return;
    }
    let search = loc.search().unwrap_or_default();
    let _ = storage.set_item(SETTINGS_RETURN_KEY, &format!("{path}{search}"));
}

/// 取出并清除已记录的来源路径；只接受站内绝对路径，避免跳回设置页自身。
pub fn take_settings_return_path() -> Option<String> {
    let window = web_sys::window()?;
    let storage = window.session_storage().ok()??;
    let path = storage.get_item(SETTINGS_RETURN_KEY).ok()??;
    let _ = storage.remove_item(SETTINGS_RETURN_KEY);
    let path = path.trim();
    if path.is_empty()
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.starts_with("/settings")
    {
        return None;
    }
    Some(path.to_string())
}

/// 同源 referrer 的路径（无则 `None`）；用于直接输入地址后返回。
pub fn same_origin_referrer_path() -> Option<String> {
    let window = web_sys::window()?;
    let referrer = window.document().map(|d| d.referrer()).unwrap_or_default();
    if referrer.is_empty() {
        return None;
    }
    let url = web_sys::Url::new(&referrer).ok()?;
    if url.origin() != window.location().origin().unwrap_or_default() {
        return None;
    }
    let path = format!("{}{}{}", url.pathname(), url.search(), url.hash());
    if path.starts_with("/settings") {
        return None;
    }
    Some(path)
}

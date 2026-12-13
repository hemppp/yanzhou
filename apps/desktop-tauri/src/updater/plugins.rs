// ============================================================
// apps/desktop-tauri/src/updater/plugins.rs
// 插件目录扫描与定位。逐条移植 Electron `apps/desktop/src/updater/plugins.ts`。
//
// 契约来源：ADR D14.4 ——
//   `updaterGetState().plugins[]`：扫描 `<userData>/plugins/{auto,manual,shared,local}/*/plugin.json`，
//   每项 `{ id, version: string | null, dir }`；无 `plugin.json` ⇒ `version: null`。
// ============================================================

use std::fs;
use std::path::{Path, PathBuf};

use super::types::{InstalledPlugin, PLUGIN_MODES};

fn read_plugin_json(dir: &Path) -> (Option<String>, Option<String>) {
    let raw = match fs::read_to_string(dir.join("plugin.json")) {
        Ok(raw) => raw,
        Err(_) => return (None, None),
    };
    let parsed: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return (None, None),
    };
    let id = parsed
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let version = parsed
        .get("version")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    (id, version)
}

/// 扫描单个模式目录下的插件。
fn scan_mode_dir(plugins_root: &Path, mode: &str) -> Vec<InstalledPlugin> {
    let mode_dir = plugins_root.join(mode);
    let entries = match fs::read_dir(&mode_dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(), // 目录缺失是正常的（如 local/ 首启才创建）
    };

    let mut out = Vec::new();
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "node_modules" || name.starts_with('.') {
            continue;
        }
        let dir = entry.path();
        let (id, version) = read_plugin_json(&dir);
        // 无 plugin.json 时用目录名兜底作为 id（UI 直接展示 id）
        out.push(InstalledPlugin {
            id: id.unwrap_or(name),
            version,
            dir: dir.to_string_lossy().to_string(),
        });
    }

    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// 扫描全部模式目录（auto / manual / shared / local）。
pub fn scan_installed_plugins(plugins_root: &Path) -> Vec<InstalledPlugin> {
    let mut out = Vec::new();
    for mode in PLUGIN_MODES {
        out.extend(scan_mode_dir(plugins_root, mode));
    }
    out
}

/// 已安装插件的位置信息。
pub struct InstalledPluginLocation {
    pub mode: String,
    pub dir: PathBuf,
    pub version: Option<String>,
}

/// 定位某个已安装插件的物理目录（供 `updater_install_plugin` 替换）。`None` 表示未安装。
pub fn find_installed_plugin_dir(
    plugins_root: &Path,
    plugin_id: &str,
) -> Option<InstalledPluginLocation> {
    for mode in PLUGIN_MODES {
        let mode_dir = plugins_root.join(mode);
        let entries = match fs::read_dir(&mode_dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let file_type = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "node_modules" || name.starts_with('.') {
                continue;
            }
            let dir = entry.path();
            let (id, version) = read_plugin_json(&dir);
            if id.as_deref() == Some(plugin_id) {
                return Some(InstalledPluginLocation {
                    mode: mode.to_string(),
                    dir,
                    version,
                });
            }
            // 目录名即 id 的兜底
            if name == plugin_id {
                return Some(InstalledPluginLocation {
                    mode: mode.to_string(),
                    dir,
                    version,
                });
            }
        }
    }
    None
}

/// 把解压出的插件包根定位到真正含 `plugin.json` 的目录。
///
/// 插件 zip 以包根相对路径产出；为容忍「多套了一层目录」，这里向下探一层。
pub fn locate_plugin_root(extract_dir: &Path, plugin_id: &str) -> Result<PathBuf, String> {
    if extract_dir.join("plugin.json").is_file() {
        return Ok(extract_dir.to_path_buf());
    }
    if let Ok(entries) = fs::read_dir(extract_dir) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let nested = entry.path();
            if nested.join("plugin.json").is_file() {
                return Ok(nested);
            }
        }
    }
    Err(format!("解压结果中未找到 plugin.json（插件 {plugin_id}）"))
}

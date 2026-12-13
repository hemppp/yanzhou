// ============================================================
// apps/desktop-tauri/src/updater/manifest.rs
// `manifest.json` 的解析、校验与「已安装 vs 清单」比对。
// 逐条移植 Electron `apps/desktop/src/updater-manifest.ts`。
//
// 契约来源（只读）：
//   ADR D14.2 —— manifest 字段冻结
//   apps/web/src/components/settings/UpdateSection.tsx:18-25 —— PluginUpdateInfo
//     `{ id, name, version, url, sha256, notes? }`（UI 直接读这 6 个字段）
//   ADR D14.3-1 —— sha256 为 **64 位小写十六进制**
//
// 任何不合规都返回 `Err(String)`，**不 panic**。
// ============================================================

use super::semver::compare_versions;
use super::types::{InstalledPlugin, ManifestPluginEntry, UpdaterManifest};

/// 解析结果：`manifest` 已收窄为 `UpdaterManifest`。
pub type ParseManifestResult = Result<UpdaterManifest, String>;

/// D14.3-1 冻结：sha256 必须是 64 位**小写**十六进制。
fn is_lower_hex_sha256(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// 人类可读的取值描述，用于错误信息（绝不回显整个大对象）。
fn describe(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::String(s) => {
            let clipped: String = s.chars().take(60).collect();
            let suffix = if s.chars().count() > 60 { "…" } else { "" };
            format!("字符串 {}{}", serde_json::to_string(&clipped).unwrap_or_default(), suffix)
        }
        serde_json::Value::Number(n) => format!("number {n}"),
        serde_json::Value::Bool(b) => format!("boolean {b}"),
        serde_json::Value::Array(a) => format!("数组（长度 {}）", a.len()),
        serde_json::Value::Object(_) => "类型 object".to_string(),
    }
}

fn read_non_empty_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
    where_: &str,
) -> Result<String, String> {
    let value = match obj.get(field) {
        Some(v) => v,
        None => return Err(format!("manifest 缺少必填字段 {where_}.{field}")),
    };
    let s = match value.as_str() {
        Some(s) => s,
        None => {
            return Err(format!(
                "manifest 字段 {where_}.{field} 必须是字符串（实际 {}）",
                describe(value)
            ))
        }
    };
    if s.trim().is_empty() {
        return Err(format!("manifest 字段 {where_}.{field} 不能为空字符串"));
    }
    Ok(s.to_string())
}

fn read_optional_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
    where_: &str,
) -> Result<Option<String>, String> {
    match obj.get(field) {
        None => Ok(None),
        Some(v) => match v.as_str() {
            Some(s) => Ok(Some(s.to_string())),
            None => Err(format!(
                "manifest 字段 {where_}.{field} 若存在必须是字符串（实际 {}）",
                describe(v)
            )),
        },
    }
}

fn read_sha256(
    obj: &serde_json::Map<String, serde_json::Value>,
    where_: &str,
) -> Result<String, String> {
    let value = match obj.get("sha256") {
        Some(v) => v,
        None => return Err(format!("manifest 缺少必填字段 {where_}.sha256")),
    };
    let s = match value.as_str() {
        Some(s) => s,
        None => {
            return Err(format!(
                "manifest 字段 {where_}.sha256 必须是字符串（实际 {}）",
                describe(value)
            ))
        }
    };
    if !is_lower_hex_sha256(s) {
        let reason = if s.len() != 64 {
            format!("长度应为 64（实际 {}）", s.len())
        } else {
            "含非 [0-9a-f] 字符（大写或非法字符均不接受）".to_string()
        };
        return Err(format!(
            "manifest 字段 {where_}.sha256 必须为 64 位小写十六进制：{reason}（实际 {}）",
            describe(value)
        ));
    }
    Ok(s.to_string())
}

/// 解析并校验 `manifest.json`（ADR D14.2 冻结结构）。
///
/// 冻结字段：
/// ```text
/// { version, notes?, publishedAt?, app: { url, sha256 }, plugins: [{ id, name, version, url, sha256, notes? }] }
/// ```
pub fn parse_manifest(raw: &serde_json::Value) -> ParseManifestResult {
    let top = match raw.as_object() {
        Some(obj) => obj,
        None => {
            return Err(format!(
                "manifest 顶层必须是 JSON 对象（实际 {}）",
                describe(raw)
            ))
        }
    };

    let version = read_non_empty_string(top, "version", "manifest")?;
    let notes = read_optional_string(top, "notes", "manifest")?;
    let published_at = read_optional_string(top, "publishedAt", "manifest")?;

    // ---- app ----
    let app_value = match top.get("app") {
        Some(v) => v,
        None => return Err("manifest 缺少必填字段 app".to_string()),
    };
    let app = match app_value.as_object() {
        Some(obj) => obj,
        None => {
            return Err(format!(
                "manifest 字段 app 必须是对象（实际 {}）",
                describe(app_value)
            ))
        }
    };
    let app_url = read_non_empty_string(app, "url", "app")?;
    let app_sha = read_sha256(app, "app")?;

    // ---- plugins（可缺省 ⇒ []）----
    let mut plugins: Vec<ManifestPluginEntry> = Vec::new();
    if let Some(raw_plugins) = top.get("plugins") {
        let arr = match raw_plugins.as_array() {
            Some(a) => a,
            None => {
                return Err(format!(
                    "manifest 字段 plugins 必须是数组（实际 {}）",
                    describe(raw_plugins)
                ))
            }
        };
        for (i, item) in arr.iter().enumerate() {
            let where_ = format!("plugins[{i}]");
            let obj = match item.as_object() {
                Some(o) => o,
                None => {
                    return Err(format!(
                        "manifest 字段 {where_} 必须是对象（实际 {}）",
                        describe(item)
                    ))
                }
            };
            // 字段名逐字来自 ADR D14.2 / UpdateSection.tsx:18-25，**不得改名**。
            let id = read_non_empty_string(obj, "id", &where_)?;
            let name = read_non_empty_string(obj, "name", &where_)?;
            let plugin_version = read_non_empty_string(obj, "version", &where_)?;
            let url = read_non_empty_string(obj, "url", &where_)?;
            let sha256 = read_sha256(obj, &where_)?;
            let entry_notes = read_optional_string(obj, "notes", &where_)?;
            plugins.push(ManifestPluginEntry {
                id,
                name,
                version: plugin_version,
                url,
                sha256,
                notes: entry_notes,
            });
        }
    }

    Ok(UpdaterManifest {
        version,
        notes,
        published_at,
        app: super::types::ManifestAppEntry {
            url: app_url,
            sha256: app_sha,
        },
        plugins,
    })
}

/// 同一 id 可能在多个模式目录下各有一份，取版本最高的那份作为「本地生效版本」；
/// `version == None`（无 plugin.json）视为最低优先级。
fn pick_highest_version<'a>(list: &[&'a InstalledPlugin]) -> &'a InstalledPlugin {
    let mut best: &'a InstalledPlugin = list[0];
    for candidate in &list[1..] {
        let candidate: &InstalledPlugin = candidate;
        match (&best.version, &candidate.version) {
            (None, _) => best = candidate,
            (_, None) => continue,
            (Some(best_v), Some(cand_v)) => {
                if compare_versions(cand_v, best_v) > 0 {
                    best = candidate;
                }
            }
        }
    }
    best
}

/// 产出 `updaterCheck().pluginUpdates[]`（`manifest.plugins` 的子集）。
///
/// 判定规则（ADR D14.2 + 任务书）：
///  1. 已安装且 `version == None` ⇒ 可安装，纳入；
///  2. 已安装且有版本 ⇒ 仅当 `compare_versions(entry.version, installed.version) > 0` 才纳入；
///  3. 未安装 ⇒ 视为可安装，纳入。
pub fn select_plugin_updates(
    entries: &[ManifestPluginEntry],
    installed: &[InstalledPlugin],
) -> Vec<ManifestPluginEntry> {
    use std::collections::HashMap;
    let mut by_id: HashMap<&str, Vec<&InstalledPlugin>> = HashMap::new();
    for plugin in installed {
        by_id.entry(plugin.id.as_str()).or_default().push(plugin);
    }

    let mut updates = Vec::new();
    for entry in entries {
        let matches = match by_id.get(entry.id.as_str()) {
            Some(list) if !list.is_empty() => list,
            _ => {
                updates.push(entry.clone()); // 未安装 ⇒ 可安装
                continue;
            }
        };
        let local = pick_highest_version(matches);
        match &local.version {
            None => updates.push(entry.clone()),
            Some(local_v) => {
                if compare_versions(&entry.version, local_v) > 0 {
                    updates.push(entry.clone());
                }
            }
        }
    }
    updates
}

/// `select_plugin_updates` 的单 id 查询（供 `install_plugin()` 用）。
pub fn find_plugin_update(
    entries: &[ManifestPluginEntry],
    installed: &[InstalledPlugin],
    plugin_id: &str,
) -> Option<ManifestPluginEntry> {
    select_plugin_updates(entries, installed)
        .into_iter()
        .find(|p| p.id == plugin_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(id: &str, version: Option<&str>) -> InstalledPlugin {
        InstalledPlugin {
            id: id.to_string(),
            version: version.map(|v| v.to_string()),
            dir: format!("/plugins/{id}"),
        }
    }

    #[test]
    fn rejects_uppercase_sha() {
        let raw = serde_json::json!({
            "version": "1.0.0",
            "app": { "url": "a.zip", "sha256": "A".repeat(64) },
        });
        assert!(parse_manifest(&raw).is_err());
    }

    #[test]
    fn parses_minimal_manifest() {
        let raw = serde_json::json!({
            "version": "1.2.3",
            "app": { "url": "app.zip", "sha256": "a".repeat(64) },
        });
        let m = parse_manifest(&raw).expect("should parse");
        assert_eq!(m.version, "1.2.3");
        assert!(m.plugins.is_empty());
    }

    #[test]
    fn plugin_update_rules() {
        let entries = vec![
            ManifestPluginEntry {
                id: "a".into(),
                name: "A".into(),
                version: "2.0.0".into(),
                url: "a.zip".into(),
                sha256: "a".repeat(64),
                notes: None,
            },
            ManifestPluginEntry {
                id: "b".into(),
                name: "B".into(),
                version: "1.0.0".into(),
                url: "b.zip".into(),
                sha256: "b".repeat(64),
                notes: None,
            },
        ];
        let installed = vec![installed("a", Some("1.9.9")), installed("b", Some("1.0.0"))];
        let updates = select_plugin_updates(&entries, &installed);
        // a 有新版本；b 已是最新 ⇒ 不纳入
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].id, "a");
    }

    #[test]
    fn uninstalled_plugin_is_update() {
        let entries = vec![ManifestPluginEntry {
            id: "c".into(),
            name: "C".into(),
            version: "1.0.0".into(),
            url: "c.zip".into(),
            sha256: "c".repeat(64),
            notes: None,
        }];
        let updates = select_plugin_updates(&entries, &[]);
        assert_eq!(updates.len(), 1);
    }
}

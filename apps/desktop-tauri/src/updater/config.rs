// ============================================================
// apps/desktop-tauri/src/updater/config.rs
// 更新源地址（baseUrl）的持久化与 URL 解析。
// 逐条移植 Electron `apps/desktop/src/updater/config.ts`。
//
// 契约来源：ADR D14.1 ——
//   持久化位置：`<userData>/updates/config.json`，`{ "baseUrl": "…" }`。
//   配置为空 ⇒ 使用内置更新源；显式填非法值才会被拒绝。
// ============================================================

use std::path::Path;

use url::Url;

/// 内置更新源（GitHub Release 的 latest/download 别名，永远解析到最新正式版）。
pub const DEFAULT_UPDATE_BASE_URL: &str =
    "https://github.com/hemppp/yanzhou/releases/latest/download";

/// 读取配置；文件缺失 / 损坏 / 非法一律回落到内置更新源（不抛）。
pub fn read_base_url(config_path: &Path) -> String {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(raw) => raw,
        Err(_) => return DEFAULT_UPDATE_BASE_URL.to_string(),
    };
    let parsed: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return DEFAULT_UPDATE_BASE_URL.to_string(),
    };
    match parsed.get("baseUrl").and_then(|v| v.as_str()) {
        // 空串沿用内置源：配置为空意味着「用户没改过」，不是「关掉更新」。
        Some(configured) if configured.trim().is_empty() => DEFAULT_UPDATE_BASE_URL.to_string(),
        Some(configured) => configured.to_string(),
        None => DEFAULT_UPDATE_BASE_URL.to_string(),
    }
}

/// 写入配置（原子写：先写 `.tmp` 再 rename，避免半截文件）。目录不存在时自动创建。
pub fn write_base_url(config_path: &Path, base_url: &str) -> std::io::Result<()> {
    if let Some(dir) = config_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let payload = serde_json::json!({ "baseUrl": base_url });
    let body = format!(
        "{}\n",
        serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{\"baseUrl\":\"\"}".to_string())
    );
    let tmp = config_path.with_extension("json.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, config_path)?;
    Ok(())
}

/// 规范化 baseUrl：去掉首尾空白与尾随 `/`，允许空串。
pub fn normalize_base_url(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

/// 校验更新源协议：必须是 `http:` 或 `https:`（ADR D14.2 冻结）。空串视为「关闭」，合法。
pub fn validate_base_url(base_url: &str) -> Result<(), String> {
    let normalized = normalize_base_url(base_url);
    if normalized.is_empty() {
        return Ok(());
    }
    let parsed = Url::parse(&normalized)
        .map_err(|_| format!("更新源地址不是合法 URL: {normalized}"))?;
    match parsed.scheme() {
        "http" | "https" => Ok(()),
        other => Err(format!("更新源地址协议不被支持（仅允许 http: / https:）: {other}:")),
    }
}

/// `${baseUrl}/manifest.json`（ADR D14.1：清单地址 = `${baseUrl}/manifest.json`）。
pub fn manifest_url_of(base_url: &str) -> String {
    format!("{}/manifest.json", normalize_base_url(base_url))
}

/// 解析清单里的 `url` 字段：允许**相对路径**（相对 baseUrl）或绝对 `http(s):` URL。
/// 其他协议拒绝（ADR D14.2 冻结）。
pub fn resolve_artifact_url(base_url: &str, artifact_url: &str) -> Result<Url, String> {
    let raw = artifact_url.trim();
    if raw.is_empty() {
        return Err("manifest 中的 url 为空".to_string());
    }
    // 绝对 URL（含 scheme）
    if let Ok(parsed) = Url::parse(raw) {
        return match parsed.scheme() {
            "http" | "https" => Ok(parsed),
            other => Err(format!("url 协议不被支持（仅允许 http: / https:）: {other}:")),
        };
    }
    // 相对路径：去掉前导 `/`，相对 baseUrl 解析
    let base = format!("{}/", normalize_base_url(base_url));
    let base_url = Url::parse(&base).map_err(|err| format!("更新源地址不是合法 URL: {base}（{err}）"))?;
    let relative = raw.trim_start_matches('/');
    let resolved = base_url
        .join(relative)
        .map_err(|err| format!("manifest url 无法相对更新源解析：{raw}（{err}）"))?;
    match resolved.scheme() {
        "http" | "https" => Ok(resolved),
        other => Err(format!("url 协议不被支持（仅允许 http: / https:）: {other}:")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_url() {
        let url = resolve_artifact_url("https://example.com/updates/", "app.zip").unwrap();
        assert_eq!(url.as_str(), "https://example.com/updates/app.zip");
    }

    #[test]
    fn resolves_absolute_url() {
        let url = resolve_artifact_url("https://example.com", "https://cdn.example.com/a.zip").unwrap();
        assert_eq!(url.as_str(), "https://cdn.example.com/a.zip");
    }

    #[test]
    fn rejects_non_http_scheme() {
        assert!(resolve_artifact_url("https://example.com", "ftp://x/a.zip").is_err());
        assert!(validate_base_url("file:///tmp").is_err());
    }

    #[test]
    fn empty_base_url_is_allowed() {
        assert!(validate_base_url("").is_ok());
    }
}

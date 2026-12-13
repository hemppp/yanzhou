// ============================================================
// apps/desktop-tauri/src/updater/zip_safe.rs
// 安全解压（防路径穿越）。逐条移植 Electron `apps/desktop/src/updater/zip.ts`
// 的校验语义（ADR D14.3-2 冻结，强制验收项）：
//
//   1. 逐个 entry 名规范化：`path.resolve(destRoot, name)` 必须仍在 `destRoot` 之内；
//   2. 拒绝绝对路径（`/x`、`C:\x`、URL 形态）；
//   3. 拒绝含 `..` / `.` 的路径段；
//   4. 拒绝 Windows 保留名（`CON`、`PRN`、`AUX`、`NUL`、`COM1..9`、`LPT1..9`）；
//   5. 拒绝 NUL / 控制字符；
//   6. 拒绝符号链接 / 硬链接 entry；
//   7. 拒绝加密 entry；
//   8. 拒绝不支持的压缩方式（仅 store / deflate）；
//   9. 每个文件解压后校验 CRC-32（由 zip crate 的 Crc32Reader 在读到末尾时校验）。
//
// 任一不合规 ⇒ **整包拒绝**（在写出任何文件之前完成全部命名校验），并清理目标根。
// 支持：store / deflate（与本仓库 `build-update.mjs` 用 adm-zip 产出的形态一致）。
// ============================================================

use std::fs;
use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};

use zip::read::ZipArchive;
use zip::CompressionMethod;

/// Windows 保留设备名（含带扩展名形态，如 `CON.txt`）。
const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// 解压统计。
pub struct ExtractResult {
    /// 写出的文件数
    pub files: usize,
    /// 跳过的目录 entry 数
    pub directories: usize,
    /// 解压出的总字节数
    pub bytes: u64,
}

/// 校验单个 entry 名是否安全；不安全返回 `Err(原因)`。
///
/// 逐条实现 ADR D14.3-2 的拒绝清单，返回规范化后的安全相对路径（POSIX 段）。
pub fn assert_safe_entry_name(entry_name: &str, dest_root: &Path) -> Result<PathBuf, String> {
    let name = entry_name;

    // 1. 空名
    if name.is_empty() {
        return Err("条目名为空".to_string());
    }

    // 5. NUL / 控制字符
    if name.chars().any(|c| c.is_control() || c == '\u{7f}') {
        return Err(format!("条目名含 NUL 或控制字符: {name}"));
    }

    // 统一分隔符后再判断
    let posix = name.replace('\\', "/");

    // 2. 绝对路径
    if posix.starts_with('/') {
        return Err(format!("绝对路径（前导 /）: {name}"));
    }
    let bytes = posix.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(format!("绝对路径（盘符）: {name}"));
    }
    if looks_like_url(&posix) {
        return Err(format!("URL 形态条目名: {name}"));
    }

    // 3. `..` / `.` 段
    let segments: Vec<&str> = posix.split('/').filter(|s| !s.is_empty()).collect();
    if segments.iter().any(|s| *s == "..") {
        return Err(format!("含 `..` 路径段: {name}"));
    }
    if segments.iter().any(|s| *s == ".") {
        return Err(format!("含 `.` 路径段: {name}"));
    }

    // 4. Windows 保留名（取 basename 去扩展名）
    for seg in &segments {
        let base = seg.split('.').next().unwrap_or("").to_ascii_uppercase();
        if WINDOWS_RESERVED.contains(&base.as_str()) {
            return Err(format!("Windows 保留名 {base}: {name}"));
        }
    }

    // 6. 兜底终检：拼接后必须仍在 destRoot 之内
    let mut target = dest_root.to_path_buf();
    for seg in &segments {
        target.push(seg);
    }
    let target_norm = normalize_path(&target);
    let root_norm = normalize_path(dest_root);
    if target_norm != root_norm && !target_norm.starts_with(&root_norm) {
        return Err(format!("resolve 后逃出目标根目录: {name}"));
    }
    Ok(target)
}

fn looks_like_url(value: &str) -> bool {
    // 形如 `scheme://...`
    if let Some(idx) = value.find("://") {
        let scheme = &value[..idx];
        let mut chars = scheme.chars();
        if let Some(first) = chars.next() {
            return first.is_ascii_alphabetic()
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
        }
    }
    false
}

/// 路径规范化：消解 `.` 与 `..`（不触碰磁盘、不跟随链接），返回绝对路径。
fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_symlink_mode(mode: u32) -> bool {
    const S_IFMT: u32 = 0o170000;
    const S_IFLNK: u32 = 0o120000;
    (mode & S_IFMT) == S_IFLNK
}

/// 安全解压 ZIP 到 `dest_root`（不存在则创建）。
pub fn extract_zip_securely(zip_path: &Path, dest_root: &Path) -> Result<ExtractResult, String> {
    let root = normalize_path(&dest_root.to_path_buf());
    let file = fs::File::open(zip_path)
        .map_err(|err| format!("无法打开 ZIP 文件（{}）：{err}", zip_path.display()))?;
    let mut archive =
        ZipArchive::new(file).map_err(|err| format!("ZIP 解析失败（{}）：{err}", zip_path.display()))?;

    let count = archive.len();
    if count == 0 {
        return Err("ZIP 内没有任何条目".to_string());
    }

    // ---- 阶段 1：全量安全校验（写盘之前）----
    // 记录 (index, target, rel_posix)
    let mut planned: Vec<(usize, PathBuf, String)> = Vec::new();
    for i in 0..count {
        let entry = archive
            .by_index_raw(i)
            .map_err(|err| format!("读取 ZIP 条目 {i} 失败：{err}"))?;

        let name = entry.name().to_string();

        // 符号链接 / 硬链接
        if let Some(mode) = entry.unix_mode() {
            if is_symlink_mode(mode) {
                return Err(format!("ZIP 条目被拒绝（符号链接 entry）: {name}"));
            }
        }
        // 加密
        if entry.encrypted() {
            return Err(format!("ZIP 条目被拒绝（加密 entry）: {name}"));
        }
        // 压缩方式
        match entry.compression() {
            CompressionMethod::Stored | CompressionMethod::Deflated => {}
            other => {
                return Err(format!(
                    "ZIP 条目被拒绝（不支持的压缩方式 {other:?}）: {name}"
                ))
            }
        }
        // 路径穿越 —— 真实校验
        let target = assert_safe_entry_name(&name, &root)?;
        if !entry.is_dir() {
            let rel_posix = name.replace('\\', "/").trim_end_matches('/').to_string();
            planned.push((i, target, rel_posix));
        }
    }

    // ---- 阶段 2：写盘 ----
    fs::create_dir_all(&root)
        .map_err(|err| format!("创建解压目标目录失败（{}）：{err}", root.display()))?;

    let mut files = 0usize;
    let mut bytes = 0u64;
    let outcome = (|| -> Result<(), String> {
        for (index, target, _rel) in &planned {
            // 逐文件再终检（纵深防御：目标必须是 root 的后代）
            let target_norm = normalize_path(target);
            if !target_norm.starts_with(&root) || target_norm == root {
                return Err(format!("目标路径逃出目标根目录: {}", target.display()));
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("创建目录失败（{}）：{err}", parent.display()))?;
            }

            let mut entry = archive
                .by_index(*index)
                .map_err(|err| format!("读取 ZIP 条目 {index} 失败：{err}"))?;

            // 边读边写；读到末尾时 zip crate 的 Crc32Reader 会校验 CRC-32。
            let mut out = fs::File::create(target)
                .map_err(|err| format!("写出文件失败（{}）：{err}", target.display()))?;
            let written = std::io::copy(&mut entry, &mut out)
                .map_err(|err| format!("解压条目失败（{}）：{err}", target.display()))?;
            bytes += written;
            files += 1;
        }
        Ok(())
    })();

    if let Err(err) = outcome {
        // 整包拒绝 ⇒ 清理已写出的内容
        let _ = fs::remove_dir_all(&root);
        return Err(err);
    }

    if files == 0 {
        let _ = fs::remove_dir_all(&root);
        return Err("ZIP 内没有任何文件条目".to_string());
    }

    Ok(ExtractResult {
        files,
        directories: count - planned.len(),
        bytes,
    })
}

/// 便利：只读列出 ZIP 内的条目名（自检用）。
pub fn list_zip_entries<R: Read + Seek>(reader: R) -> Result<Vec<String>, String> {
    let mut archive = ZipArchive::new(reader).map_err(|err| format!("ZIP 解析失败：{err}"))?;
    let mut names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index_raw(i)
            .map_err(|err| format!("读取 ZIP 条目 {i} 失败：{err}"))?;
        names.push(entry.name().to_string());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from("/tmp/dest")
    }

    #[test]
    fn rejects_traversal() {
        assert!(assert_safe_entry_name("../evil.txt", &root()).is_err());
        assert!(assert_safe_entry_name("a/../../evil.txt", &root()).is_err());
        assert!(assert_safe_entry_name("a/./b.txt", &root()).is_err());
    }

    #[test]
    fn rejects_absolute_and_drive() {
        assert!(assert_safe_entry_name("/etc/passwd", &root()).is_err());
        assert!(assert_safe_entry_name("C:\\Windows\\x", &root()).is_err());
        assert!(assert_safe_entry_name("https://evil/x", &root()).is_err());
    }

    #[test]
    fn rejects_reserved_names() {
        assert!(assert_safe_entry_name("CON", &root()).is_err());
        assert!(assert_safe_entry_name("dir/NUL.txt", &root()).is_err());
    }

    #[test]
    fn accepts_normal_paths() {
        assert!(assert_safe_entry_name("apps/server/index.ts", &root()).is_ok());
        assert!(assert_safe_entry_name("web-dist/index.html", &root()).is_ok());
        assert!(assert_safe_entry_name("a\\b\\c.txt", &root()).is_ok());
    }
}

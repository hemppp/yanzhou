// ============================================================
// apps/desktop-tauri/src/updater/fs_util.rs
// 更新器的文件系统底座（**数据安全红线所在**）。
//
// 对应 Electron `apps/desktop/src/updater/{backup,index}.ts` 的删除/复制/junction
// 语义。核心不变量（ADR D7.3 / D14.3）：
//   · 递归删除**绝不穿越链接**：遇到 junction / 符号链接只摘除链接本身，
//     绝不递归进入其目标目录。`data` 是 junction → `<userData>/data`
//     （用户全部项目库），依赖这一点。
//   · 替换目标目录时先落到同级临时路径再 rename，消除「删除旧 + 写入新」的半成品窗口。
//   · junction 只对「不存在 / 是链接 / 是空目录」的位置建立；**真实非空目录拒绝销毁**。
// ============================================================

use std::fs;
use std::path::{Path, PathBuf};

/// 路径规范化（去尾随分隔符、Windows 去 `\\?\` 前缀、小写以便比较）。
fn norm_path(path: &Path) -> String {
    let resolved = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf());
    let mut s = resolved.to_string_lossy().to_string();
    // 去 Windows 扩展长度前缀
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    // 去尾随分隔符
    while s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// 两个路径是否指向同一处（Windows 大小写不敏感）。
pub fn same_path(a: &Path, b: &Path) -> bool {
    norm_path(a) == norm_path(b)
}

/// 路径是否存在（**跟随** junction / 符号链接）。
pub fn exists_follow(path: &Path) -> bool {
    fs::metadata(path).is_ok()
}

/// 路径自身是否为链接（Windows 目录 junction 在 symlink_metadata 下即 symbolic link）。
pub fn is_link_path(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink(),
        Err(_) => false,
    }
}

/// 读链接目标（失败返回 None）。
pub fn read_link_target(path: &Path) -> Option<PathBuf> {
    fs::read_link(path).ok()
}

/// 摘除一个链接（**绝不递归**）。
fn remove_link(link: &Path) -> std::io::Result<()> {
    // Windows 上 junction 用 remove_dir 摘除；文件符号链接用 remove_file。
    match fs::remove_file(link) {
        Ok(()) => Ok(()),
        Err(_) => fs::remove_dir(link),
    }
}

/// 目录是否为空（仅用于「非链接的真实空目录」判定）。
fn is_empty_dir(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => false,
    }
}

/// 递归删除一棵树，**绝不穿越链接**。
pub fn remove_tree_safely(target: &Path) -> std::io::Result<()> {
    let meta = match fs::symlink_metadata(target) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };

    if meta.file_type().is_symlink() {
        return remove_link(target);
    }
    if !meta.is_dir() {
        return fs::remove_file(target);
    }

    for entry in fs::read_dir(target)? {
        let entry = entry?;
        remove_tree_safely(&entry.path())?;
    }
    fs::remove_dir(target)
}

/// 递归复制普通文件/目录（源来自我们自己解压出的目录，不含链接）。
pub fn copy_tree(src: &Path, dest: &Path) -> std::io::Result<()> {
    let meta = fs::metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if meta.is_file() {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dest)?;
    }
    Ok(())
}

/// 用 `src` 整体替换 `dest_path`：先复制到同级临时路径，再删旧、rename 换入。
pub fn replace_path_safely(src: &Path, dest_path: &Path) -> std::io::Result<()> {
    let stamp = format!(
        "{}.nmnew-{}-{}",
        dest_path.display(),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let tmp = PathBuf::from(stamp);

    let _ = remove_tree_safely(&tmp);
    let outcome = (|| -> std::io::Result<()> {
        copy_tree(src, &tmp)?;
        remove_tree_safely(dest_path)?;
        fs::rename(&tmp, dest_path)?;
        Ok(())
    })();

    if outcome.is_err() {
        // 复制中途失败：清掉临时树，避免在目标目录旁无限堆积。
        let _ = remove_tree_safely(&tmp);
    }
    outcome
}

/// 幂等确保 `link` 是指向 `target` 的**目录 junction / 符号链接**。
///
/// | 现状 | 动作 |
/// |---|---|
/// | 不存在 | 建目标目录 → 建链接 |
/// | 已是链接且指向 target（目标存在） | 无操作 |
/// | 已是链接但指向别处 / 悬空 | 摘除链接（不递归）→ 重建 |
/// | 是真实**空**目录 | 删除该空目录（不递归）→ 重建 |
/// | 是真实**非空**目录 | **拒绝操作**（绝不销毁数据），返回 false |
pub fn ensure_junction(link: &Path, target: &Path) -> bool {
    if fs::create_dir_all(target).is_err() {
        return false;
    }

    if let Ok(meta) = fs::symlink_metadata(link) {
        if meta.file_type().is_symlink() {
            let current = read_link_target(link);
            if let Some(current) = current {
                if same_path(&current, target) && exists_follow(link) {
                    return true;
                }
            }
            if remove_link(link).is_err() {
                return false;
            }
        } else if meta.is_dir() && is_empty_dir(link) {
            if fs::remove_dir(link).is_err() {
                return false;
            }
        } else {
            return false; // 真实非空目录占用 —— 拒绝删除以免销毁数据
        }
    }

    create_dir_link(target, link).is_ok()
}

#[cfg(windows)]
fn create_dir_link(target: &Path, link: &Path) -> std::io::Result<()> {
    junction::create(target, link)
}

#[cfg(not(windows))]
fn create_dir_link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// 目录体积（粗略统计，仅用于日志）。
pub fn dir_size_of(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let entries = match fs::read_dir(&cur) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match fs::metadata(&path) {
                Ok(meta) if meta.is_dir() => stack.push(path),
                Ok(meta) if meta.is_file() => total += meta.len(),
                _ => {}
            }
        }
    }
    total
}

/// 备份单个目录到 `<backups_dir>/<old_version>/<label>/`（失败 ⇒ Err）。
///
/// `exclude_names` 中的条目名不参与备份（`app-server` 必须排除 `data`，见 D7.3）。
/// 源目录不存在 ⇒ 视为无需备份，返回空备份而不失败（首启未播种场景）。
pub fn backup_dir(
    backups_dir: &Path,
    old_version: &str,
    label: &str,
    src_dir: &Path,
    exclude_names: &[&str],
) -> Result<(PathBuf, u64), String> {
    let safe_version: String = {
        let raw = if old_version.is_empty() { "unknown" } else { old_version };
        raw.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let backup_path = backups_dir.join(&safe_version).join(label);

    match fs::metadata(src_dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(format!("备份源不是目录: {}", src_dir.display())),
        Err(_) => return Ok((backup_path, 0)),
    }

    // 备份前清掉同名旧备份，保证可复现（幂等）
    remove_tree_safely(&backup_path)
        .map_err(|err| format!("清理旧备份失败（{}）：{err}", backup_path.display()))?;

    let copy_result = copy_dir_filtered(src_dir, &backup_path, exclude_names);
    if let Err(err) = copy_result {
        // 复制中途失败会留下半棵树：清掉再报错。
        let _ = remove_tree_safely(&backup_path);
        return Err(format!(
            "备份失败: {} → {}：{err}",
            src_dir.display(),
            backup_path.display()
        ));
    }

    let bytes = dir_size_of(&backup_path);
    Ok((backup_path, bytes))
}

fn copy_dir_filtered(src: &Path, dest: &Path, exclude_names: &[&str]) -> std::io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if exclude_names.iter().any(|ex| *ex == name_str) {
            continue;
        }
        let s = entry.path();
        let d = dest.join(&name);
        // 用 metadata（跟随链接）判定；junction 的 symlink_metadata 不可靠。
        let meta = match fs::metadata(&s) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if meta.is_dir() {
            copy_dir_filtered(&s, &d, exclude_names)?;
        } else if meta.is_file() {
            fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

/// 目录是否包含指定条目（存在性跟随链接）。
pub fn has_entry(dir: &Path, name: &str) -> bool {
    exists_follow(&dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "nm-tauri-fs-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&base).unwrap();
        base
    }

    #[test]
    fn remove_tree_does_not_follow_links() {
        let base = temp_dir("remove");
        let target = base.join("target");
        fs::create_dir_all(target.join("keep")).unwrap();
        fs::write(target.join("keep/data.txt"), b"important").unwrap();
        let link = base.join("link");
        ensure_junction(&link, &target);
        assert!(exists_follow(&link));

        remove_tree_safely(&base.join("tree")).ok();
        // 直接删链接：不得删到 target
        remove_tree_safely(&link).unwrap();
        assert!(!link.exists());
        assert!(target.join("keep/data.txt").exists());

        remove_tree_safely(&base).ok();
    }

    #[test]
    fn replace_path_swaps_content() {
        let base = temp_dir("replace");
        let src = base.join("src");
        let dest = base.join("dest");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), b"new").unwrap();
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("old.txt"), b"old").unwrap();

        replace_path_safely(&src, &dest).unwrap();
        assert!(dest.join("a.txt").exists());
        assert!(!dest.join("old.txt").exists());
        remove_tree_safely(&base).ok();
    }
}

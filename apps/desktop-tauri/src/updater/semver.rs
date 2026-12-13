// ============================================================
// apps/desktop-tauri/src/updater/semver.rs
// 语义化版本比较（逐条移植 Electron `apps/desktop/src/updater/semver.ts`）。
//
// 契约来源：ADR D14.2 ——
//   `appOutdated = compare_versions(manifest.version, appVersion) > 0`
//   （纯数字段比较；预发布后缀按 semver 2.0.0 §11 规则处理：
//    数字标识符 < 字母数字标识符，段数少者优先级低，无预发布 > 有预发布）
//
// 行为与 TS 版**逐条对齐**，含容错口径：非法输入不抛错，非数字段按 0 处理。
// ============================================================

struct ParsedVersion {
    core: Vec<u64>,
    pre: Vec<String>,
}

fn parse(version: &str) -> ParsedVersion {
    let raw = version.trim();
    let stripped = raw
        .strip_prefix('v')
        .or_else(|| raw.strip_prefix('V'))
        .unwrap_or(raw);
    let without_build = stripped.split('+').next().unwrap_or(stripped);
    let (core_str, pre_str) = match without_build.split_once('-') {
        Some((core, pre)) => (core, pre),
        None => (without_build, ""),
    };

    let core = core_str
        .split('.')
        .map(|seg| {
            // 与 TS 的 /^(\d+)/ 对齐：取前导数字，否则按 0。
            let digits: String = seg.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect();

    let pre = if pre_str.is_empty() {
        Vec::new()
    } else {
        pre_str
            .split('.')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect()
    };

    ParsedVersion { core, pre }
}

fn compare_pre(a: &[String], b: &[String]) -> i32 {
    // semver 2.0.0 §11：无预发布后缀 > 有预发布后缀
    if a.is_empty() && b.is_empty() {
        return 0;
    }
    if a.is_empty() {
        return 1;
    }
    if b.is_empty() {
        return -1;
    }
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = match a.get(i) {
            Some(v) => v,
            None => return -1, // 段数少者优先级低
        };
        let y = match b.get(i) {
            Some(v) => v,
            None => return 1,
        };
        let x_num = x.chars().all(|c| c.is_ascii_digit());
        let y_num = y.chars().all(|c| c.is_ascii_digit());
        if x_num && y_num {
            let xn = x.parse::<u64>().unwrap_or(0);
            let yn = y.parse::<u64>().unwrap_or(0);
            if xn != yn {
                return if xn < yn { -1 } else { 1 };
            }
            continue;
        }
        if x_num {
            return -1; // 数字标识符优先级低于字母数字标识符
        }
        if y_num {
            return 1;
        }
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    0
}

/// 比较两个版本号：`a > b` ⇒ 正数；`a < b` ⇒ 负数；相等 ⇒ 0。
pub fn compare_versions(a: &str, b: &str) -> i32 {
    let pa = parse(a);
    let pb = parse(b);
    let n = pa.core.len().max(pb.core.len());
    for i in 0..n {
        let x = *pa.core.get(i).unwrap_or(&0);
        let y = *pb.core.get(i).unwrap_or(&0);
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    compare_pre(&pa.pre, &pb.pre)
}

/// `a` 是否严格高于 `b`。
pub fn is_newer(a: &str, b: &str) -> bool {
    compare_versions(a, b) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_ordering() {
        assert!(is_newer("1.2.4", "1.2.3"));
        assert!(!is_newer("1.2.3", "1.2.3"));
        assert!(is_newer("v2.0.0", "1.9.9"));
        assert!(is_newer("1.10.0", "1.9.0"));
    }

    #[test]
    fn prerelease_rules() {
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0-beta", "1.0.0-alpha"));
        // 数字标识符 < 字母数字标识符
        assert!(is_newer("1.0.0-alpha", "1.0.0-1"));
        assert!(!is_newer("1.0.0-1", "1.0.0-alpha"));
    }

    #[test]
    fn build_metadata_ignored() {
        assert_eq!(compare_versions("1.2.3+build.9", "1.2.3"), 0);
    }
}

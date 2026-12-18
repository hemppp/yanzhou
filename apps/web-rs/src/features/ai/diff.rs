//! 段落 + 字级文本对比（双页修改对比用）。
//!
//! 与 React 版 `apps/plugins/manual/workbench/web/ai/textDiff.ts` 同一算法：
//! 1. 段落级 LCS 找出「相同 / 替换 / 仅删 / 仅增」的块；
//! 2. 被替换的段落对再做字级 LCS，标出具体增删的字。
//!
//! 纯函数、无外部依赖；超大文本有规模上限兜底（退化为整段标红/标绿）。

/// 单段对比片段的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    Equal,
    /// 左栏（原稿）被删掉的字
    Del,
    /// 右栏（修改稿）新增的字
    Ins,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSegment {
    pub kind: SegmentKind,
    pub text: String,
}

/// 对齐块：左右两栏各一份片段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffBlock {
    pub left: Vec<DiffSegment>,
    pub right: Vec<DiffSegment>,
}

/// 段落级 LCS 的规模上限（段落数乘积）；超过后整篇按「替换」处理
const MAX_PARAGRAPH_CELLS: usize = 4_000_000;
/// 字级 LCS 的规模上限（字符数乘积）；超过后退化为整段删 + 整段增
const MAX_CHAR_CELLS: usize = 1_000_000;

/// 按行切段：统一换行、去掉首尾空白、丢弃空行。
pub fn split_paragraphs(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

enum Op<T> {
    Eq(T, T),
    Del(T),
    Ins(T),
}

/// 通用 LCS 操作序列；超过 `max_cells` 返回 `None`。
fn lcs_ops<T: Clone + PartialEq>(a: &[T], b: &[T], max_cells: usize) -> Option<Vec<Op<T>>> {
    let m = a.len();
    let n = b.len();
    if m == 0 {
        return Some(b.iter().cloned().map(Op::Ins).collect());
    }
    if n == 0 {
        return Some(a.iter().cloned().map(Op::Del).collect());
    }
    if m.saturating_mul(n) > max_cells {
        return None;
    }
    // dp[i][j] = a[i..] 与 b[j..] 的 LCS 长度（u16 足够：段落/字符数远小于 65535）
    let width = n + 1;
    let mut dp = vec![0u16; (m + 1) * width];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * width + j] = if a[i] == b[j] {
                dp[(i + 1) * width + j + 1] + 1
            } else {
                dp[(i + 1) * width + j].max(dp[i * width + j + 1])
            };
        }
    }
    let mut ops = Vec::with_capacity(m + n);
    let mut i = 0;
    let mut j = 0;
    while i < m && j < n {
        if a[i] == b[j] {
            ops.push(Op::Eq(a[i].clone(), b[j].clone()));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * width + j] >= dp[i * width + j + 1] {
            ops.push(Op::Del(a[i].clone()));
            i += 1;
        } else {
            ops.push(Op::Ins(b[j].clone()));
            j += 1;
        }
    }
    while i < m {
        ops.push(Op::Del(a[i].clone()));
        i += 1;
    }
    while j < n {
        ops.push(Op::Ins(b[j].clone()));
        j += 1;
    }
    Some(ops)
}

fn push_segment(list: &mut Vec<DiffSegment>, kind: SegmentKind, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = list.last_mut() {
        if last.kind == kind {
            last.text.push_str(text);
            return;
        }
    }
    list.push(DiffSegment { kind, text: text.to_string() });
}

/// 单段字级对比：左 = 相同 + 删除，右 = 相同 + 新增。
pub fn diff_inline(old_text: &str, new_text: &str) -> (Vec<DiffSegment>, Vec<DiffSegment>) {
    let a: Vec<char> = old_text.chars().collect();
    let b: Vec<char> = new_text.chars().collect();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let Some(ops) = lcs_ops(&a, &b, MAX_CHAR_CELLS) else {
        push_segment(&mut left, SegmentKind::Del, old_text);
        push_segment(&mut right, SegmentKind::Ins, new_text);
        return (left, right);
    };
    for op in ops {
        match op {
            Op::Eq(x, y) => {
                let s: String = std::iter::once(x).collect();
                let t: String = std::iter::once(y).collect();
                push_segment(&mut left, SegmentKind::Equal, &s);
                push_segment(&mut right, SegmentKind::Equal, &t);
            }
            Op::Del(x) => {
                let s: String = std::iter::once(x).collect();
                push_segment(&mut left, SegmentKind::Del, &s);
            }
            Op::Ins(y) => {
                let s: String = std::iter::once(y).collect();
                push_segment(&mut right, SegmentKind::Ins, &s);
            }
        }
    }
    (left, right)
}

/// 对比两段纯文本，输出对齐块（相同段 / 替换段 / 仅删 / 仅增）。
pub fn diff_paragraphs(old_text: &str, new_text: &str) -> Vec<DiffBlock> {
    let owned_a = split_paragraphs(old_text);
    let owned_b = split_paragraphs(new_text);
    let Some(ops) = lcs_ops(&owned_a, &owned_b, MAX_PARAGRAPH_CELLS) else {
        let (left, right) = diff_inline(old_text, new_text);
        return vec![DiffBlock { left, right }];
    };

    let mut blocks: Vec<DiffBlock> = Vec::new();
    let mut pending_del: Vec<String> = Vec::new();
    let mut pending_ins: Vec<String> = Vec::new();

    let flush = |blocks: &mut Vec<DiffBlock>, pending_del: &mut Vec<String>, pending_ins: &mut Vec<String>| {
        let pairs = pending_del.len().min(pending_ins.len());
        for k in 0..pairs {
            let (left, right) = diff_inline(&pending_del[k], &pending_ins[k]);
            blocks.push(DiffBlock { left, right });
        }
        for item in pending_del.iter().skip(pairs) {
            blocks.push(DiffBlock {
                left: vec![DiffSegment { kind: SegmentKind::Del, text: item.clone() }],
                right: Vec::new(),
            });
        }
        for item in pending_ins.iter().skip(pairs) {
            blocks.push(DiffBlock {
                left: Vec::new(),
                right: vec![DiffSegment { kind: SegmentKind::Ins, text: item.clone() }],
            });
        }
        pending_del.clear();
        pending_ins.clear();
    };

    for op in ops {
        match op {
            Op::Eq(x, y) => {
                flush(&mut blocks, &mut pending_del, &mut pending_ins);
                blocks.push(DiffBlock {
                    left: vec![DiffSegment { kind: SegmentKind::Equal, text: x }],
                    right: vec![DiffSegment { kind: SegmentKind::Equal, text: y }],
                });
            }
            Op::Del(x) => pending_del.push(x),
            Op::Ins(y) => pending_ins.push(y),
        }
    }
    flush(&mut blocks, &mut pending_del, &mut pending_ins);
    blocks
}

/// 统计增删字数（按字符计）。
pub fn count_changes(blocks: &[DiffBlock]) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for block in blocks {
        for seg in &block.right {
            if seg.kind == SegmentKind::Ins {
                added += seg.text.chars().count();
            }
        }
        for seg in &block.left {
            if seg.kind == SegmentKind::Del {
                removed += seg.text.chars().count();
            }
        }
    }
    (added, removed)
}

/// 章节「修改对比」快照（localStorage `nm:chapter-diff:<chapterId>`）。
///
/// 对应 React 版 `editor/chapterDiffSnapshot.ts`：在作者点「确认替换 / 确认追加」时
/// 记录「修改前 + 修改后」纯文本，供章节标题行的「修改对比」之后回看。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DiffSnapshot {
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
    #[serde(default)]
    pub at: f64,
}

pub const SNAPSHOT_PREFIX: &str = "nm:chapter-diff:";

/// 该章快照的 localStorage 键。
pub fn snapshot_key(chapter_id: &str) -> String {
    format!("{SNAPSHOT_PREFIX}{chapter_id}")
}

/// 解析快照 JSON；损坏 / 形状不符 / 前后都为空时返回 `None`。
pub fn parse_snapshot(raw: &str) -> Option<DiffSnapshot> {
    let snapshot: DiffSnapshot = serde_json::from_str(raw).ok()?;
    if snapshot.before.is_empty() && snapshot.after.is_empty() {
        return None;
    }
    Some(snapshot)
}

/// 序列化快照（纯函数，便于 host 单测）。
pub fn serialize_snapshot(before: &str, after: &str, at: f64) -> Option<String> {
    serde_json::to_string(&DiffSnapshot {
        before: before.to_string(),
        after: after.to_string(),
        at,
    })
    .ok()
}

#[cfg(target_arch = "wasm32")]
pub fn save_chapter_diff_snapshot(chapter_id: &str, before: &str, after: &str) {
    if chapter_id.is_empty() {
        return;
    }
    let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
        return;
    };
    let Some(raw) = serialize_snapshot(before, after, js_sys::Date::now()) else {
        return;
    };
    let _ = storage.set_item(&snapshot_key(chapter_id), &raw);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_chapter_diff_snapshot(_chapter_id: &str, _before: &str, _after: &str) {}

#[cfg(target_arch = "wasm32")]
pub fn load_chapter_diff_snapshot(chapter_id: &str) -> Option<DiffSnapshot> {
    if chapter_id.is_empty() {
        return None;
    }
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(&snapshot_key(chapter_id)).ok()??;
    parse_snapshot(&raw)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_chapter_diff_snapshot(_chapter_id: &str) -> Option<DiffSnapshot> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_text_has_no_changes() {
        let blocks = diff_paragraphs("第一段。\n第二段。", "第一段。\n第二段。");
        assert_eq!(blocks.len(), 2);
        assert_eq!(count_changes(&blocks), (0, 0));
    }

    #[test]
    fn inline_marks_inserted_chars() {
        let (left, right) = diff_inline("他慢慢地走过来。", "他走过来。");
        let left_text: String = left.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(left_text, "他慢慢地走过来。");
        let right_text: String = right.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(right_text, "他走过来。");
        let deleted: String = left
            .iter()
            .filter(|s| s.kind == SegmentKind::Del)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(deleted, "慢慢地");
        assert!(right.iter().all(|s| s.kind == SegmentKind::Equal));
    }

    #[test]
    fn added_paragraph_is_ins_block() {
        let blocks = diff_paragraphs("第一段。", "第一段。\n新增段落。");
        assert_eq!(blocks.len(), 2);
        assert!(blocks[1].left.is_empty());
        assert_eq!(blocks[1].right[0].kind, SegmentKind::Ins);
        let (added, removed) = count_changes(&blocks);
        assert_eq!((added, removed), ("新增段落。".chars().count(), 0));
    }

    #[test]
    fn snapshot_roundtrip_and_validation() {
        assert_eq!(snapshot_key("c1"), "nm:chapter-diff:c1");
        let raw = serialize_snapshot("旧句子。", "新句子。", 1234.0).expect("serialize");
        let parsed = parse_snapshot(&raw).expect("parse");
        assert_eq!(parsed.before, "旧句子。");
        assert_eq!(parsed.after, "新句子。");
        assert_eq!(parsed.at, 1234.0);
        assert!(parse_snapshot("{bad").is_none());
        assert!(parse_snapshot(r#"{"before":1}"#).is_none());
        assert!(parse_snapshot(r#"{"before":"","after":""}"#).is_none());
    }

    #[test]
    fn removed_paragraph_is_del_block() {
        let blocks = diff_paragraphs("第一段。\n删掉的段落。", "第一段。");
        assert_eq!(blocks.len(), 2);
        assert!(blocks[1].right.is_empty());
        assert_eq!(blocks[1].left[0].kind, SegmentKind::Del);
    }
}

// ============================================================
// 段落 + 字词级文本对比（双页修改对比用）
//
// 两段纯文本 → 对齐的块列表（每块左右两栏各一份片段）：
//   - 段落级 LCS 先找出「相同 / 替换 / 仅删 / 仅增」的块；
//   - 被替换的段落对再做字级 LCS，标出具体增删的字。
//
// 纯函数、无依赖；超大文本有规模上限兜底（超过上限退化为整段标红/标绿，
// 不卡死界面）。
// ============================================================

export type DiffSegmentKind = 'equal' | 'del' | 'ins';

export interface DiffSegment {
  kind: DiffSegmentKind;
  text: string;
}

export interface DiffBlock {
  kind: 'equal' | 'change' | 'del' | 'ins';
  /** 左栏（原稿）片段；仅增块为空数组 */
  left: DiffSegment[];
  /** 右栏（修改稿）片段；仅删块为空数组 */
  right: DiffSegment[];
}

/** 段落级 LCS 的规模上限（段落数乘积）；超过后整篇按「替换」处理 */
const MAX_PARAGRAPH_CELLS = 4_000_000;
/** 字级 LCS 的规模上限（字符数乘积）；超过后退化为整段删 + 整段增 */
const MAX_CHAR_CELLS = 1_000_000;

/** 按行切段：统一换行、去掉首尾空白、丢弃空行 */
export function splitParagraphs(text: string): string[] {
  return (text ?? '')
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

/** 通用 LCS 操作序列：返回 'eq' | 'del'(仅 a) | 'ins'(仅 b) 的逐项操作 */
function lcsOps<T>(
  a: T[],
  b: T[],
  equals: (x: T, y: T) => boolean,
  maxCells: number,
): Array<{ op: 'eq' | 'del' | 'ins'; a?: T; b?: T }> | null {
  const m = a.length;
  const n = b.length;
  if (m === 0) return b.map((value) => ({ op: 'ins' as const, b: value }));
  if (n === 0) return a.map((value) => ({ op: 'del' as const, a: value }));
  if (m * n > maxCells) return null;

  // dp[i][j] = a[i..] 与 b[j..] 的 LCS 长度（Uint16 足够：段落/字符数远小于 65535）
  const dp: Uint16Array[] = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));
  for (let i = m - 1; i >= 0; i -= 1) {
    const row = dp[i]!;
    const next = dp[i + 1]!;
    for (let j = n - 1; j >= 0; j -= 1) {
      row[j] = equals(a[i]!, b[j]!)
        ? next[j + 1]! + 1
        : Math.max(next[j]!, row[j + 1]!);
    }
  }

  const ops: Array<{ op: 'eq' | 'del' | 'ins'; a?: T; b?: T }> = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (equals(a[i]!, b[j]!)) {
      ops.push({ op: 'eq', a: a[i], b: b[j] });
      i += 1;
      j += 1;
    } else if (dp[i + 1]![j]! >= dp[i]![j + 1]!) {
      ops.push({ op: 'del', a: a[i] });
      i += 1;
    } else {
      ops.push({ op: 'ins', b: b[j] });
      j += 1;
    }
  }
  while (i < m) {
    ops.push({ op: 'del', a: a[i] });
    i += 1;
  }
  while (j < n) {
    ops.push({ op: 'ins', b: b[j] });
    j += 1;
  }
  return ops;
}

/** 合并相邻同类片段（避免一个词被拆成多个同色 span） */
function pushSegment(list: DiffSegment[], kind: DiffSegmentKind, text: string): void {
  if (!text) return;
  const last = list[list.length - 1];
  if (last && last.kind === kind) last.text += text;
  else list.push({ kind, text });
}

/** 单段字级对比：返回左右两栏片段（左 = 相同 + 删除，右 = 相同 + 新增） */
export function diffInline(oldText: string, newText: string): { left: DiffSegment[]; right: DiffSegment[] } {
  const a = Array.from(oldText);
  const b = Array.from(newText);
  const ops = lcsOps(a, b, (x, y) => x === y, MAX_CHAR_CELLS);
  const left: DiffSegment[] = [];
  const right: DiffSegment[] = [];
  if (!ops) {
    pushSegment(left, 'del', oldText);
    pushSegment(right, 'ins', newText);
    return { left, right };
  }
  for (const op of ops) {
    if (op.op === 'eq') {
      pushSegment(left, 'equal', op.a!);
      pushSegment(right, 'equal', op.b!);
    } else if (op.op === 'del') {
      pushSegment(left, 'del', op.a!);
    } else {
      pushSegment(right, 'ins', op.b!);
    }
  }
  return { left, right };
}

/**
 * 对比两段纯文本，输出对齐块。
 *
 * 块顺序：相同段 → 替换段（左右都有内容，内部再标字级增删）→ 仅删 → 仅增。
 */
export function diffParagraphs(oldText: string, newText: string): DiffBlock[] {
  const a = splitParagraphs(oldText);
  const b = splitParagraphs(newText);
  const ops = lcsOps(a, b, (x, y) => x === y, MAX_PARAGRAPH_CELLS);
  if (!ops) {
    const inline = diffInline(oldText, newText);
    return [{ kind: 'change', left: inline.left, right: inline.right }];
  }

  const blocks: DiffBlock[] = [];
  let pendingDel: string[] = [];
  let pendingIns: string[] = [];

  const flushPending = () => {
    const pairs = Math.min(pendingDel.length, pendingIns.length);
    for (let k = 0; k < pairs; k += 1) {
      const inline = diffInline(pendingDel[k]!, pendingIns[k]!);
      blocks.push({ kind: 'change', left: inline.left, right: inline.right });
    }
    for (let k = pairs; k < pendingDel.length; k += 1) {
      blocks.push({ kind: 'del', left: [{ kind: 'del', text: pendingDel[k]! }], right: [] });
    }
    for (let k = pairs; k < pendingIns.length; k += 1) {
      blocks.push({ kind: 'ins', left: [], right: [{ kind: 'ins', text: pendingIns[k]! }] });
    }
    pendingDel = [];
    pendingIns = [];
  };

  for (const op of ops) {
    if (op.op === 'eq') {
      flushPending();
      blocks.push({
        kind: 'equal',
        left: [{ kind: 'equal', text: op.a! }],
        right: [{ kind: 'equal', text: op.b! }],
      });
    } else if (op.op === 'del') {
      pendingDel.push(op.a!);
    } else {
      pendingIns.push(op.b!);
    }
  }
  flushPending();
  return blocks;
}

/** 统计增删字数（按字符计，供界面显示「+X / −Y 字」） */
export function countDiffChanges(blocks: DiffBlock[]): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const block of blocks) {
    for (const seg of block.right) if (seg.kind === 'ins') added += Array.from(seg.text).length;
    for (const seg of block.left) if (seg.kind === 'del') removed += Array.from(seg.text).length;
  }
  return { added, removed };
}

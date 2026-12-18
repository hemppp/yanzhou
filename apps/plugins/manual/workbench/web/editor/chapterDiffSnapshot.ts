// ============================================================
// 章节「修改对比」快照 —— 本地持久化（按章节存最近一次 AI 确认写入前的内容）
// ------------------------------------------------------------
// 背景：AI 确认替换/追加正文后，提案确认框会关闭；作者之后想回看「这次改了什么」
// 时，原稿已经不在界面上了。服务端没有章节版本历史表，故在作者点「确认」那一刻
// 把「修改前纯文本 + 修改后纯文本」存到 localStorage。
//
// 存储键：`nm:chapter-diff:<chapterId>`，JSON `{ before, after, at }`
//   · before / after：纯文本（段落以换行分隔），与 diffParagraphs 口径一致
//   · at：记录时间戳（ms）
//   · 只保留**最近一次**快照：每次确认覆盖写，不无限增长
//
// 与 chatHistoryCache / chapterLocalCache 同一套纪律：同步写入、失败静默降级、
// 读取时校验形状（损坏 / 字段类型不对一律当作没有）。
// ============================================================

const PREFIX = 'nm:chapter-diff:';

export interface ChapterDiffSnapshot {
  /** AI 修改前的正文纯文本 */
  before: string;
  /** AI 修改后的正文纯文本（确认那一刻的定稿） */
  after: string;
  /** 记录时间戳（ms） */
  at: number;
}

function keyOf(chapterId: string): string {
  return `${PREFIX}${chapterId}`;
}

/** 记录一次 AI 确认写入的修改前后快照；失败静默（隐私模式 / 配额满不阻塞写入正文） */
export function saveChapterDiffSnapshot(chapterId: string, before: string, after: string): void {
  if (!chapterId) return;
  try {
    if (typeof localStorage === 'undefined') return;
    const snapshot: ChapterDiffSnapshot = { before, after, at: Date.now() };
    localStorage.setItem(keyOf(chapterId), JSON.stringify(snapshot));
  } catch {
    /* 配额满 / 隐私模式：静默降级 */
  }
}

/** 读取该章最近一次修改前快照；没有 / 损坏 / 形状不符时返回 null（绝不抛） */
export function readChapterDiffSnapshot(chapterId: string | null | undefined): ChapterDiffSnapshot | null {
  if (!chapterId) return null;
  try {
    if (typeof localStorage === 'undefined') return null;
    const raw = localStorage.getItem(keyOf(chapterId));
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') return null;
    const o = parsed as Record<string, unknown>;
    if (typeof o.before !== 'string' || typeof o.after !== 'string') return null;
    if (!o.before && !o.after) return null;
    return {
      before: o.before,
      after: o.after,
      at: typeof o.at === 'number' && Number.isFinite(o.at) ? o.at : 0,
    };
  } catch {
    return null;
  }
}

/** 清除该章快照（测试 / 清理用） */
export function clearChapterDiffSnapshot(chapterId: string): void {
  if (!chapterId) return;
  try {
    if (typeof localStorage === 'undefined') return;
    localStorage.removeItem(keyOf(chapterId));
  } catch {
    /* 忽略 */
  }
}

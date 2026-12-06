// ============================================================
// Ghost Text 预判 Agent —— 停笔时给出 10–25 字的续写提示
//
// 与「智能续写」（一次 200 字）的区别：
//   · 只输出一小段，像输入法的候选，不是一段正文
//   · 上下文是**故事笔记 + 光标前局部原文**，不重复整章
//   · 失败必须静默：不能打断写作
//
// 笔记由调用方（前端）按章节内容缓存，这里只负责拼 prompt 与清洗输出。
// ============================================================

import type { ChatMessage } from '../providers/provider-factory.js';

export interface GhostInput {
  /** 故事笔记（人物/剧情/伏笔/文风），可为空 */
  storyNote?: string;
  /** 光标前的局部原文 */
  beforeText: string;
  /** 光标后的原文（用于避免与下文重复），可为空 */
  afterText?: string;
  /** 书名，可选 */
  projectName?: string;
  /** 当前章节标题，可选 */
  chapterTitle?: string;
  /** 期望字数上限（10–25） */
  maxChars?: number;
}

const SYSTEM_PROMPT = `你是小说写作的内联续写助手。作者停笔时，你要给出紧接着的一小段文字，像输入法候选一样短。

硬性要求：
1. 只输出续写文字本身。不要解释、不要引号、不要 Markdown、不要「续写：」之类的引导词。
2. 长度不超过给定上限（汉字计数），宁可更短；遇到句号、问号、叹号、换行就停。
3. 必须能直接接在「光标前文本」的末尾，读起来是一句话的自然延续。
4. 不要重复光标前最后一句的内容，不要复述已经发生的事。
5. 人物、称呼、世界观设定以【故事笔记】为准；**情节走向以【光标前文本】为准**。
6. **不要用【故事笔记】里的旧情节来接续**。如果光标前文本已经进入新场景、新时间（如「第二天清晨」），
   就按当前场景继续，不要倒回上一段发生过的事；故事笔记只用于保证人物与设定不出错。
7. 如果确实没有合适的续写，输出空字符串。`;

/** 中文按字计，英文/数字按词粗算 */
export function countChars(text: string): number {
  return Array.from(text).length;
}

function clampLimit(raw: number | undefined): number {
  if (!Number.isFinite(raw ?? NaN)) return 18;
  const n = Math.floor(raw as number);
  return Math.min(25, Math.max(8, n));
}

export function buildGhostMessages(input: GhostInput): ChatMessage[] {
  const limit = clampLimit(input.maxChars);
  const parts: string[] = [];
  if (input.projectName) parts.push(`【书名】${input.projectName}`);
  if (input.chapterTitle) parts.push(`【本章】${input.chapterTitle}`);
  if (input.storyNote?.trim()) {
    // 标签本身就是约束：笔记只负责「人物/设定一致性」，不负责续接情节
    parts.push('【故事笔记（仅用于人物与设定一致性，不要据此续接旧情节）】', input.storyNote.trim());
  }
  parts.push('【光标前文本（情节以它为准）】', input.beforeText.trim() || '（本章开头，尚无正文）');
  if (input.afterText?.trim()) {
    parts.push('【光标后文本（不要与之重复）】', input.afterText.trim().slice(0, 300));
  }
  parts.push('', `续写，最多 ${limit} 个汉字。只输出续写文字。`);

  return [
    { role: 'system', content: SYSTEM_PROMPT },
    { role: 'user', content: parts.join('\n') },
  ];
}

/**
 * 清洗模型输出：去掉包裹引号、前缀说明、Markdown 痕迹，并截断到上限。
 * 输出不可用时返回空串（调用方据此不显示 ghost）。
 */
export function sanitizeGhost(raw: string, maxChars?: number): string {
  const limit = clampLimit(maxChars);
  let text = String(raw ?? '').trim();
  if (!text) return '';

  // 只取第一行（模型偶尔会附解释）
  const firstLine = text.split(/\r?\n/).find((line) => line.trim().length > 0) ?? '';
  text = firstLine.trim();

  // 去掉常见引导词
  text = text.replace(/^(续写|接下来|下一句|接续)[:：]\s*/u, '');

  // 去掉成对包裹的引号 / 书名号
  const pairs: Array<[string, string]> = [
    ['"', '"'],
    ['“', '”'],
    ['「', '」'],
    ['『', '』'],
    ["'", "'"],
  ];
  for (const [open, close] of pairs) {
    if (text.length > 1 && text.startsWith(open) && text.endsWith(close)) {
      text = text.slice(open.length, text.length - close.length).trim();
    }
  }

  // 去掉 Markdown 强调符号
  text = text.replace(/^\*\*|\*\*$/g, '').replace(/^[*_`]+|[*_`]+$/g, '').trim();

  // 去掉开头的标点：ghost 是**接在光标后**的续写，前置逗号/句号会与已输入的标点重复
  // （实测模型给出「，他拐进无灯的小巷…」）
  text = text.replace(/^[\s，。、；：！？,.;:!?…—]+/u, '').trim();

  if (!text) return '';

  const chars = Array.from(text);
  if (chars.length > limit) {
    text = chars.slice(0, limit).join('');
  }

  // 句末标点之后的部分丢弃（一句就够）
  const stopMatch = /[。！？!?…]/.exec(text);
  if (stopMatch) {
    text = text.slice(0, stopMatch.index + stopMatch[0].length);
  }

  return text.trim();
}

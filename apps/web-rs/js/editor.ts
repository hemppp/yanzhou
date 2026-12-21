import { clearEncryption, testEncryption } from './security';
import { createDock } from './dock';
import { downloadZip } from './download';
// 正文编辑器 JS 引擎桥接（TipTap vanilla，无 React）。
//
// 由 `apps/web-rs/build-engine.mjs` 用 esbuild 打成 IIFE：
//   apps/web-rs/dist/assets/nm-engine.js
// 加载后同步挂到 `window.__nmEngine`，Rust/Leptos 通过 js_sys 调用：
//   window.__nmEngine.mountEditor(element, { content, onChange, onSelection })
//
// 约束：
// - 不 import 任何 React / zustand / @novel-plugins，不直接访问业务 API。
// - Rust 是业务状态真源；JS 只负责 ProseMirror 文档模型、IME、撤销与 DOM。
// - Rust → JS 的 setContent 一律 emitUpdate=false，避免内容回环。
// - 组合态（IME）期间禁止 setContent；update 回调带 composing 标志。

import { Editor, Extension } from '@tiptap/core';
import { Plugin, PluginKey, TextSelection } from '@tiptap/pm/state';
import { Decoration, DecorationSet } from '@tiptap/pm/view';
import type { Node as PMNode } from '@tiptap/pm/model';
import StarterKit from '@tiptap/starter-kit';
import Placeholder from '@tiptap/extension-placeholder';
import Underline from '@tiptap/extension-underline';
import Highlight from '@tiptap/extension-highlight';
import CharacterCount from '@tiptap/extension-character-count';
import { ensureHtmlContent, htmlToText } from './content';

export interface EditorUpdatePayload {
  chapterId: string;
  html: string;
  /** 与旧版一致：htmlToText(html).length */
  textLength: number;
  composing: boolean;
  /** 每次派发单调递增，Rust 用它丢弃过期更新 */
  revision: number;
}

export interface EditorSelectionRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export interface EditorSelectionPayload {
  chapterId: string;
  /** ProseMirror 文档位置（不是字符串下标） */
  from: number;
  to: number;
  empty: boolean;
  text: string;
  /** 视口坐标；collapsed 或不可测量时为 null */
  rect: EditorSelectionRect | null;
}

/** 查找结果区间（ProseMirror 文档位置）。 */
export interface SearchMatch {
  from: number;
  to: number;
}

/**
 * 批注高亮区间。
 *
 * `from` / `to` 是 **ProseMirror 文档位置**（与选区快照的 from/to 一致），
 * 不是正文纯文本的字符下标。后端 `startOffset` / `endOffset` 创建时即取自
 * `getSelection()` 的 ProseMirror 位置，因此这里原样接收。
 */
export interface AnnotationRange {
  id: string;
  from: number;
  to: number;
  /**
   * 创建批注时选中的原文（后端 `selectedText`）。
   * 编辑导致 `from` / `to` 漂移后，用它重新定位；缺省时保持原有区间行为。
   */
  text?: string;
  /** 背景色（任意合法 CSS 颜色）；缺省用琥珀色。 */
  color?: string;
  /** 悬停提示（批注说明）。 */
  description?: string;
}

/** 最近一次 `setAnnotations` 的重锚定统计。 */
export interface AnnotationAnchorDrift {
  /** 原文比对失败后通过搜索重新定位的条数。 */
  reanchored: number;
  /** 搜索不到原文而被跳过（不渲染）的条数。 */
  dropped: number;
}

/** 内联草稿类型：ghost 灰色占位；insert 光标处插入；replace 覆盖选区（改写）。 */
export type InlineDraftKind = 'ghost' | 'insert' | 'replace';
export type InlineDraftStatus = 'streaming' | 'ready';

export interface InlineDraftInput {
  id: string;
  kind: InlineDraftKind;
  from: number;
  to?: number;
  text: string;
  status?: InlineDraftStatus;
}

export interface InlineDraft {
  id: string;
  kind: InlineDraftKind;
  from: number;
  to: number;
  text: string;
  status: InlineDraftStatus;
}

export interface EditorMountOptions {
  chapterId?: string;
  content?: string;
  editable?: boolean;
  placeholder?: string | { heading?: string; body?: string };
  /** onChange 的 JS 侧防抖，默认 120ms */
  updateDebounceMs?: number;
  /** 防抖后的内容变更回调（Rust 侧挂 onUpdate） */
  onChange?: (payload: EditorUpdatePayload) => void;
  /** 选区变更回调 */
  onSelection?: (payload: EditorSelectionPayload) => void;
  /** onSelection 的兼容别名 */
  onSelectionChange?: (payload: EditorSelectionPayload) => void;
  onFocus?: () => void;
  onBlur?: () => void;
  onCompositionChange?: (composing: boolean) => void;
}

export interface EditorHandle {
  readonly chapterId: string;

  // ---- 任务要求的最小接口 ----
  getHTML(): string;
  /** 默认 emitUpdate=false；组合态期间忽略 */
  setContent(html: string, emitUpdate?: boolean): void;
  focus(): void;
  /** 注册防抖后的变更回调，返回取消函数 */
  onChange(cb: (payload: EditorUpdatePayload) => void): () => void;
  destroy(): void;

  // ---- 状态 / 同步 ----
  getJSON(): unknown;
  getText(): string;
  /** 在光标处插入纯文本（快捷短语等）。 */
  insertText(text: string): boolean;
  getWordCount(): number;
  getCharacterCount(): number;
  isComposing(): boolean;
  setEditable(editable: boolean): void;
  isEditable(): boolean;
  getSelection(): EditorSelectionPayload;

  // ---- 撤销 ----
  undo(): boolean;
  redo(): boolean;
  canUndo(): boolean;
  canRedo(): boolean;

  // ---- 查找替换 ----
  /** 全文扫描匹配数（基于全文纯文本，可跨文本节点 / 段落；忽略大小写） */
  findMatches(query: string): number;
  /** 选中第 index 个匹配并滚动到视图（index 自动取模）；返回实际索引，无匹配返回 -1 */
  focusMatch(query: string, index: number): number;
  /** 替换一个或全部匹配，返回替换次数 */
  replaceMatch(query: string, replacement: string, all: boolean): number;
  /** 清除搜索状态（当前实现只折叠搜索留下的选区，不维护持久 Decoration） */
  clearSearch(): void;

  // ---- 批注高亮 ----
  /**
   * 以 Decoration.inline 渲染批注（不写入文档、不进 undo、不触发 onChange）。
   * 若条目带 `text`，会先校验原文；偏移漂移时在附近 / 全文搜索重锚定，
   * 找不到原文的条目会被跳过。越界 / 非法区间会被夹紧或跳过，不会抛错。
   */
  setAnnotations(list: AnnotationRange[]): void;
  /** 最近一次 `setAnnotations` 的重锚 / 丢弃统计。 */
  getAnnotationAnchorDrift(): AnnotationAnchorDrift;
  /** 移除全部批注高亮。 */
  clearAnnotations(): void;

  // ---- 选区格式化（供气泡菜单调用） ----
  toggleBold(): boolean;
  toggleItalic(): boolean;
  toggleUnderline(): boolean;
  toggleHighlight(color?: string): boolean;

  // ---- 内联草稿（Ghost / 内联续写共用；不写入文档、不进 undo 栈、不触发 onChange） ----
  /** 设置 / 替换当前草稿（锚定在 from，可带替换区间 from..to） */
  setInlineDraft(draft: InlineDraftInput): void;
  /** 流式更新草稿文本；id 不匹配返回 false */
  updateInlineDraft(id: string, text: string, status?: InlineDraftStatus): boolean;
  /** 采纳草稿（写入文档，单步可撤销）；id 不匹配返回 false */
  commitInlineDraft(id?: string): boolean;
  /** 清除草稿；给了 id 时只清除匹配的草稿 */
  clearInlineDraft(id?: string): void;
  /** 读取当前草稿（无则 null） */
  getInlineDraft(): InlineDraft | null;
  /** 光标 / 选区锚点（与 getSelection 同形，不含 rect） */
  getAnchor(): { from: number; to: number; empty: boolean; text: string };
  /** 按光标 / 选区截取上下文：before 取末 maxBefore 字、after 取前 maxAfter 字 */
  getContext(maxBefore?: number, maxAfter?: number): {
    before: string;
    after: string;
    paragraph: string;
  };

  // ---- Ghost Text（兼容旧接口，等价于 kind='ghost' 的草稿） ----
  /** 在光标处（无选区时）显示灰色占位 */
  insertGhostText(text: string): void;
  /** 把当前占位文本写入文档并清除（Tab 也走同一逻辑） */
  acceptGhostText(): boolean;
  clearGhostText(): void;
  hasGhostText(): boolean;

  /** 立即把防抖中的变更派发出去（失焦/切章/卸载前用） */
  flush(): void;
}

const COLOR_CLASS_MAP: Record<string, string> = {
  'rgba(59, 130, 246, 0.12)': 'highlight-blue',
  'rgba(34, 197, 94, 0.12)': 'highlight-green',
  'rgba(168, 85, 247, 0.12)': 'highlight-purple',
  'rgba(245, 158, 11, 0.12)': 'highlight-amber',
  'rgba(239, 68, 68, 0.12)': 'highlight-red',
  'rgba(236, 72, 153, 0.12)': 'highlight-pink',
};

/** 与旧版 CustomHighlight 对齐：用 data-color + class 渲染，避免内联背景色。 */
const CustomHighlight = Highlight.extend({
  addAttributes() {
    return {
      color: {
        default: null,
        parseHTML: (element: HTMLElement) =>
          element.getAttribute('data-color') ||
          element.style.backgroundColor ||
          undefined,
        renderHTML: (attributes: { color?: string }) => {
          if (!attributes.color) return {};
          return {
            'data-color': attributes.color,
            class: COLOR_CLASS_MAP[attributes.color] || null,
          };
        },
      },
    };
  },
});

const BASE_CSS = `
.nm-editor-host { position: relative; min-height: 0; }
.nm-editor-surface { height: 100%; }
.nm-editor-surface .ProseMirror {
  min-height: 100%;
  outline: none;
  white-space: pre-wrap;
  word-break: break-word;
  line-height: 1.85;
}
.nm-editor-surface .ProseMirror p { margin: 0 0 0.75em; }
.nm-editor-surface .ProseMirror h1 { font-size: 1.6em; font-weight: 700; margin: 0.8em 0 0.5em; }
.nm-editor-surface .ProseMirror h2 { font-size: 1.35em; font-weight: 700; margin: 0.8em 0 0.5em; }
.nm-editor-surface .ProseMirror h3 { font-size: 1.15em; font-weight: 600; margin: 0.8em 0 0.5em; }
.nm-editor-surface .ProseMirror ul,
.nm-editor-surface .ProseMirror ol { padding-left: 1.4em; margin: 0 0 0.75em; }
.nm-editor-surface .ProseMirror blockquote {
  border-left: 3px solid rgba(127, 127, 127, 0.35);
  margin: 0 0 0.75em; padding-left: 0.8em; color: rgba(127, 127, 127, 0.95);
}
.nm-editor-surface .ProseMirror pre {
  background: rgba(127, 127, 127, 0.12);
  border-radius: 6px; padding: 0.65em 0.8em; overflow-x: auto;
}
.nm-editor-surface .ProseMirror code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
.nm-editor-surface .ProseMirror .is-editor-empty:first-child::before {
  content: attr(data-placeholder);
  float: left; height: 0; pointer-events: none;
  color: rgba(127, 127, 127, 0.7);
}
.nm-editor-surface .ProseMirror mark.highlight-blue { background: rgba(59, 130, 246, 0.18); }
.nm-editor-surface .ProseMirror mark.highlight-green { background: rgba(34, 197, 94, 0.18); }
.nm-editor-surface .ProseMirror mark.highlight-purple { background: rgba(168, 85, 247, 0.18); }
.nm-editor-surface .ProseMirror mark.highlight-amber { background: rgba(245, 158, 11, 0.2); }
.nm-editor-surface .ProseMirror mark.highlight-red { background: rgba(239, 68, 68, 0.18); }
.nm-editor-surface .ProseMirror mark.highlight-pink { background: rgba(236, 72, 153, 0.18); }
.nm-editor-surface .ProseMirror .nm-ghost-text {
  color: rgba(127, 127, 127, 0.55);
  pointer-events: none;
  user-select: none;
}
.nm-editor-surface .ProseMirror .nm-ai-draft {
  color: rgba(127, 127, 127, 0.72);
  text-decoration: underline dotted;
  text-underline-offset: 3px;
  pointer-events: none;
  user-select: none;
}
.nm-editor-surface .ProseMirror .nm-ai-new {
  color: inherit;
  background: rgba(34, 197, 94, 0.12);
  text-decoration: underline dotted;
  text-underline-offset: 3px;
  pointer-events: none;
  user-select: none;
}
.nm-editor-surface .ProseMirror .nm-ai-old {
  text-decoration: line-through;
  opacity: 0.45;
}
.nm-editor-surface .ProseMirror .nm-annotation {
  border-radius: 2px;
  /* 背景色由装饰层写进 --nm-annotation-color：批注存储的是 #fef3c7 这类
     浅色实心值，夜间直接铺浅底会把浅色正文压在上面，整段发白看不清。 */
  background-color: var(--nm-annotation-color, rgba(245, 158, 11, 0.28));
  box-shadow: inset 0 -1px 0 rgba(0, 0, 0, 0.18);
  cursor: help;
}
/* 夜间：同色相压成半透明色晕（--nm-annotation-dark 由装饰层算好），
   正文继续继承主题前景色。 */
html.dark .nm-editor-surface .ProseMirror .nm-annotation {
  background-color: var(--nm-annotation-dark, rgba(245, 158, 11, 0.3));
  box-shadow: inset 0 -1px 0 rgba(255, 255, 255, 0.14);
}
`;

const STYLE_ID = 'nm-engine-editor-base-css';

function ensureBaseCss(doc: Document): void {
  if (doc.getElementById(STYLE_ID)) return;
  const style = doc.createElement('style');
  style.id = STYLE_ID;
  style.textContent = BASE_CSS;
  doc.head.appendChild(style);
}

function resolvePlaceholder(
  input: EditorMountOptions['placeholder'],
): { heading: string; body: string } {
  if (typeof input === 'string') {
    return { heading: input, body: input };
  }
  return {
    heading: input?.heading ?? '章节标题...',
    body: input?.body ?? '开始写作...',
  };
}

function toRect(range: Range): EditorSelectionRect {
  const r = range.getBoundingClientRect();
  return {
    left: r.left,
    top: r.top,
    right: r.right,
    bottom: r.bottom,
    width: r.width,
    height: r.height,
  };
}

/**
 * 文档纯文本 ↔ ProseMirror 位置的映射表。
 *
 * - `text` 与 `doc.textBetween(0, doc.content.size, '\n', '\n')` 逐字符一致：
 *   每个 textblock 的文字按顺序拼接，块与块之间插入 1 个 `\n`
 *   （blockSeparator）；leaf 节点按 leafText=`\n` 计。
 * - `spaced` 与 `text` 等长，只把 `\n` 换成空格。旧选区快照用的是
 *   `textBetween(from, to, ' ')`（见 `readSelection`），用它兜底搜索时字符
 *   下标仍与 `segments` 一一对应。
 * - `segments` 记录每个文本节点的 `[flatStart, flatEnd) ↔ [pmStart, pmEnd)`；
 *   段落分隔符等结构字符不落在任何 segment 内，映射时按 start/end 偏向处理。
 */
interface TextSegment {
  flatStart: number;
  flatEnd: number;
  pmStart: number;
  pmEnd: number;
}

interface DocTextMap {
  text: string;
  spaced: string;
  segments: TextSegment[];
}

const BLOCK_SEPARATOR = '\n';

/** 复刻 `doc.textBetween(0, doc.content.size, '\n', '\n')`，同时记录位置映射。 */
function buildDocTextMap(doc: PMNode): DocTextMap {
  let text = '';
  let firstTextblock = true;
  const segments: TextSegment[] = [];
  doc.descendants((node: PMNode, pos: number) => {
    if (node.isText) {
      const nodeText = node.text ?? '';
      const flatStart = text.length;
      segments.push({
        flatStart,
        flatEnd: flatStart + nodeText.length,
        pmStart: pos,
        pmEnd: pos + nodeText.length,
      });
      text += nodeText;
      return false;
    }
    // textBetween(..., '\n', '\n') 对 leaf 节点使用 leafText='\n'。
    const nodeText = node.isLeaf ? BLOCK_SEPARATOR : '';
    const blockWithText =
      node.isBlock && ((node.isLeaf && !!nodeText) || node.isTextblock);
    if (blockWithText) {
      if (firstTextblock) firstTextblock = false;
      else text += BLOCK_SEPARATOR;
    }
    if (node.isLeaf) {
      text += nodeText;
      return false;
    }
    return true;
  });
  return { text, spaced: text.replace(/\n/g, ' '), segments };
}

/** 字符下标 → 文档位置（start 偏向：落到该下标所在文本节点的起点侧）。 */
function flatToPmStart(map: DocTextMap, flat: number): number {
  const { segments } = map;
  if (segments.length === 0) return 0;
  if (flat <= segments[0].flatStart) return segments[0].pmStart;
  for (const segment of segments) {
    if (flat < segment.flatEnd) {
      return segment.pmStart + Math.max(0, flat - segment.flatStart);
    }
  }
  return segments[segments.length - 1].pmEnd;
}

/** 字符下标 → 文档位置（end 偏向：结束于该下标之前的字符）。 */
function flatToPmEnd(map: DocTextMap, flat: number): number {
  const { segments } = map;
  if (segments.length === 0) return 0;
  let result = segments[0].pmStart;
  for (const segment of segments) {
    if (flat <= segment.flatStart) break;
    if (flat < segment.flatEnd) {
      return segment.pmStart + (flat - segment.flatStart);
    }
    result = segment.pmEnd;
  }
  return result;
}

/** 文档位置 → 字符下标（start 偏向）。仅用于估算附近搜索窗口。 */
function pmToFlatStart(map: DocTextMap, pm: number): number {
  const { segments } = map;
  if (segments.length === 0) return 0;
  if (pm <= segments[0].pmStart) return segments[0].flatStart;
  for (const segment of segments) {
    if (pm <= segment.pmEnd) {
      const offset = Math.max(
        0,
        Math.min(segment.flatEnd - segment.flatStart, pm - segment.pmStart),
      );
      return segment.flatStart + offset;
    }
  }
  return segments[segments.length - 1].flatEnd;
}

/** 文档位置 → 字符下标（end 偏向）。 */
function pmToFlatEnd(map: DocTextMap, pm: number): number {
  const { segments } = map;
  if (segments.length === 0) return 0;
  let result = 0;
  for (const segment of segments) {
    if (pm <= segment.pmStart) break;
    if (pm < segment.pmEnd) {
      return segment.flatStart + (pm - segment.pmStart);
    }
    result = segment.flatEnd;
  }
  return result;
}

/** 纯文本里的匹配区间（字符下标）。 */
interface FlatMatch {
  start: number;
  end: number;
  /** true 表示起点与终点不在同一个文本节点内（可能跨 mark / 段落）。 */
  crossNode: boolean;
}

function isInsideSingleSegment(map: DocTextMap, start: number, end: number): boolean {
  for (const segment of map.segments) {
    if (segment.flatStart >= end) break;
    if (segment.flatStart <= start && end <= segment.flatEnd) return true;
  }
  return false;
}

/**
 * 扫描全文里与 query 匹配的区间（字符下标）。
 *
 * 实现说明：
 * - 先按 [`buildDocTextMap`] 得到全文纯文本，再用 `String#indexOf` 查找，
 *   因此可以命中跨文本节点的内容（例如「加**粗**体」被 mark 拆成多个
 *   text 节点，或跨段落）。匹配不重叠，从左到右推进。
 * - 与旧实现一致：默认不区分大小写；中文正文不受影响。
 */
function collectTextMatches(
  editor: Editor,
  query: string,
): { map: DocTextMap; matches: FlatMatch[] } {
  const map = buildDocTextMap(editor.state.doc);
  const needle = (query ?? '').toLowerCase();
  if (!needle) return { map, matches: [] };
  const hay = map.text.toLowerCase();
  const matches: FlatMatch[] = [];
  let index = 0;
  while (index <= hay.length - needle.length) {
    const found = hay.indexOf(needle, index);
    if (found === -1) break;
    const end = found + needle.length;
    matches.push({
      start: found,
      end,
      crossNode: !isInsideSingleSegment(map, found, end),
    });
    index = end;
  }
  return { map, matches };
}

/** 字符区间 → PM 选区区间。 */
function flatMatchToPm(map: DocTextMap, match: FlatMatch): SearchMatch {
  return { from: flatToPmStart(map, match.start), to: flatToPmEnd(map, match.end) };
}

// ---------------------------------------------------------------------------
// 内联草稿（Ghost 预判 / 内联续写共用）：用 ProseMirror Decoration 渲染 AI 文本。
//
// 为什么用 Decoration 而不是插入文档：
//   插入文本会进 undo 栈、触发 update / onChange / 自动保存；用户按 Esc 取消
//   还得再删一遍。Decoration 只影响渲染，文档本身不变；采纳时一次性写入
//   文档（单步 undo）。
//
// 三种 kind：
//   ghost   —— 光标处灰色占位（.nm-ghost-text）
//   insert  —— 光标处流式草稿（.nm-ai-draft）
//   replace —— 原区间划线变淡（.nm-ai-old）+ 新文绿底（.nm-ai-new）
//
// 外部通过 transaction meta 驱动：
//   tr.setMeta(INLINE_DRAFT_META, draft)  // 设置 / 替换草稿
//   tr.setMeta(INLINE_DRAFT_META, null)   // 清除
// ---------------------------------------------------------------------------
const INLINE_DRAFT_META = 'nmInlineDraft';

const inlineDraftPluginKey = new PluginKey<InlineDraft | null>('nmInlineDraftEngine');

function normalizeDraft(doc: PMNode, raw: InlineDraftInput | null | undefined): InlineDraft | null {
  if (!raw) return null;
  const id = typeof raw.id === 'string' ? raw.id : '';
  const text = typeof raw.text === 'string' ? raw.text : '';
  if (!id) return null;
  const max = doc.content.size;
  const kind: InlineDraftKind =
    raw.kind === 'insert' || raw.kind === 'replace' ? raw.kind : 'ghost';
  let from = Number.isFinite(raw.from) ? Math.trunc(raw.from) : 0;
  from = Math.min(Math.max(from, 0), max);
  let to = Number.isFinite(raw.to) ? Math.trunc(raw.to as number) : from;
  to = Math.min(Math.max(to, from), max);
  if (kind !== 'replace') to = from;
  if (kind === 'replace' && to <= from) return null;
  const status: InlineDraftStatus = raw.status === 'streaming' ? 'streaming' : 'ready';
  return { id, kind, from, to, text, status };
}

function buildInlineDraftDecorations(
  doc: PMNode,
  draft: InlineDraft | null | undefined,
): DecorationSet {
  if (!draft) return DecorationSet.empty;
  const max = doc.content.size;
  if (!Number.isFinite(draft.from) || draft.from < 0 || draft.from > max) {
    return DecorationSet.empty;
  }
  if (draft.kind === 'replace' && (draft.to <= draft.from || draft.to > max)) {
    return DecorationSet.empty;
  }
  const decorations: Decoration[] = [];
  if (draft.kind === 'replace') {
    decorations.push(
      Decoration.inline(draft.from, draft.to, { class: 'nm-ai-old' }),
    );
  }
  if (draft.text) {
    const baseClass =
      draft.kind === 'ghost'
        ? 'nm-ghost-text'
        : draft.kind === 'insert'
          ? 'nm-ai-draft'
          : 'nm-ai-new';
    const widgetPos = draft.kind === 'replace' ? draft.to : draft.from;
    decorations.push(
      Decoration.widget(
        widgetPos,
        () => {
          const span = document.createElement('span');
          span.className = baseClass;
          span.setAttribute('data-nm-draft', draft.kind);
          span.setAttribute('data-nm-draft-id', draft.id);
          span.setAttribute('aria-hidden', 'true');
          span.textContent = draft.text;
          return span;
        },
        { side: 1, ignoreSelection: true },
      ),
    );
  }
  if (decorations.length === 0) return DecorationSet.empty;
  return DecorationSet.create(doc, decorations);
}

/** 采纳当前草稿：写入文档、光标移到插入内容之后、清掉草稿（同一事务 = 单步 undo）。 */
function commitInlineDraftInEditor(editor: Editor, id?: string): boolean {
  const draft = inlineDraftPluginKey.getState(editor.state);
  if (!draft || !draft.text) return false;
  if (id !== undefined && draft.id !== id) return false;
  const { from, to, text, kind } = draft;
  const tr = editor.state.tr;
  if (kind === 'replace') {
    tr.insertText(text, from, to);
  } else {
    tr.insertText(text, from, from);
  }
  const caret = Math.min(from + text.length, tr.doc.content.size);
  tr.setSelection(TextSelection.create(tr.doc, caret));
  tr.setMeta(INLINE_DRAFT_META, null);
  editor.view.dispatch(tr);
  editor.commands.focus();
  return true;
}

const InlineDraftExtension = Extension.create({
  name: 'nmInlineDraft',

  addKeyboardShortcuts() {
    return {
      // Tab 接受草稿：光标必须正好在草稿锚点（ghost / insert）或选区就是替换区间（replace）。
      Tab: () => {
        const state = this.editor.state;
        const draft = inlineDraftPluginKey.getState(state);
        if (!draft || !draft.text) return false;
        const { selection } = state;
        if (draft.kind === 'replace') {
          if (selection.from !== draft.from || selection.to !== draft.to) return false;
        } else {
          if (!selection.empty) return false;
          if (selection.from !== draft.from) return false;
        }
        return commitInlineDraftInEditor(this.editor, draft.id);
      },
    };
  },

  addProseMirrorPlugins() {
    return [
      new Plugin<InlineDraft | null>({
        key: inlineDraftPluginKey,
        state: {
          init: () => null,
          apply(tr, previous) {
            const meta = tr.getMeta(INLINE_DRAFT_META) as
              | InlineDraftInput
              | null
              | undefined;
            if (meta === null) return null;
            if (meta) return normalizeDraft(tr.doc, meta);
            if (!previous) return null;
            // 用户一动文档草稿立即失效（「动笔就消失」）。
            if (tr.docChanged) return null;
            // 选区/光标变化同样失效（点击别处、方向键移动）。
            return tr.selectionSet ? null : previous;
          },
        },
        props: {
          decorations(state) {
            return buildInlineDraftDecorations(
              state.doc,
              inlineDraftPluginKey.getState(state),
            );
          },
        },
      }),
    ];
  },
});

// ---------------------------------------------------------------------------
// 批注高亮：用 ProseMirror Decoration.inline 给已存批注的区间上底色。
//
// 为什么用 Decoration 而不是 mark / 写入文档：
//   mark 会改文档、进 undo 栈并触发 update / onChange；Decoration.inline 只影响
//   渲染，`docChanged === false` 的事务不会触发 TipTap onUpdate，也不进历史栈。
//
// 外部通过 transaction meta 驱动（meta 值为 JSON 数组）：
//   tr.setMeta(annotationPluginKey, [{ id, from, to, color, description }, ...])
//   tr.setMeta(annotationPluginKey, [])   // 清除
//
// 位置语义：`from` / `to` 是 ProseMirror 文档位置（创建批注时取自选区快照），
// 不是纯文本字符下标。越界值会被夹到 [1, doc.content.size - 1]；夹紧后长度为
// 0 的区间直接跳过，因此旧数据 / 空文档不会抛错。
//
// 重锚定：传入选中的原文（`text`，后端 `selectedText`）。每次渲染前先用
// `doc.textBetween(from, to, '\n', '\n')` 校验；编辑导致 offset 漂移时，先在
// 原区间附近的纯文本窗口内搜索原文，再退回全文搜索，命中后用字符下标反推
// ProseMirror 位置；仍找不到则跳过该条（不渲染）。搜索是旁路能力：任何失败
// 都不抛错，只通过 `getAnnotationAnchorDrift()` 暴露统计。
// ---------------------------------------------------------------------------
const ANNOTATION_DEFAULT_COLOR = 'rgba(245, 158, 11, 0.28)';

/** 重锚定附近搜索的半窗口宽度（纯文本字符数）。 */
const ANNOTATION_NEARBY_RADIUS = 200;

interface AnnotationState {
  decorations: DecorationSet;
}

const annotationPluginKey = new PluginKey<AnnotationState>('nmAnnotations');

/** 把任意数值夹到合法 inline 区间；非法 / 空区间返回 null。 */
function clampAnnotationRange(
  doc: PMNode,
  from: number,
  to: number,
): SearchMatch | null {
  if (!Number.isFinite(from) || !Number.isFinite(to)) return null;
  const max = doc.content.size - 1;
  if (max < 1) return null;
  const start = Math.min(Math.max(Math.trunc(from), 1), max);
  const end = Math.min(Math.max(Math.trunc(to), 1), max);
  if (end <= start) return null;
  return { from: start, to: end };
}

/** 取 [from,to) 的纯文本；越界夹紧，永不抛错。 */
function annotationTextAt(doc: PMNode, from: number, to: number): string {
  const size = doc.content.size;
  const start = Math.max(0, Math.min(Math.trunc(from), size));
  const end = Math.max(0, Math.min(Math.trunc(to), size));
  if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) return '';
  try {
    return doc.textBetween(start, end, BLOCK_SEPARATOR, BLOCK_SEPARATOR);
  } catch {
    return '';
  }
}

/** 选区快照口径（`readSelection` 用 `' '` 作为 blockSeparator）。 */
function annotationTextAtSpaced(doc: PMNode, from: number, to: number): string {
  const size = doc.content.size;
  const start = Math.max(0, Math.min(Math.trunc(from), size));
  const end = Math.max(0, Math.min(Math.trunc(to), size));
  if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) return '';
  try {
    return doc.textBetween(start, end, ' ');
  } catch {
    return '';
  }
}

/** 原文是否仍与 [from,to) 处一致（忽略首尾空白）。 */
function annotationTextMatches(
  doc: PMNode,
  from: number,
  to: number,
  needle: string,
): boolean {
  if (annotationTextAt(doc, from, to).trim() === needle) return true;
  // 跨块选区在旧快照里用空格连接，这里兼容一下，避免误判为漂移。
  return annotationTextAtSpaced(doc, from, to).trim() === needle;
}

/** 在 hay[start,end) 内找 needle 的第一次出现，返回绝对下标。 */
function indexOfWithin(
  hay: string,
  needle: string,
  start: number,
  end: number,
): number {
  if (!needle) return -1;
  const from = Math.max(0, Math.min(Math.trunc(start), hay.length));
  const to = Math.max(from, Math.min(Math.trunc(end), hay.length));
  const found = hay.slice(from, to).indexOf(needle);
  return found === -1 ? -1 : from + found;
}

/**
 * 附近优先、全文兜底的原文搜索。
 *
 * `flatFrom` / `flatTo` 是批注原区间的纯文本下标；先在 ±200 字符窗口内找，
 * 找不到再全文找第一次出现。`\n` 分隔符版本失败时，用等长的空格版本兜底
 *（兼容旧快照保存的 `selectedText`）。
 */
function findAnnotationText(
  map: DocTextMap,
  needle: string,
  flatFrom: number,
  flatTo: number,
): FlatMatch | null {
  const windowStart = Math.max(0, flatFrom - ANNOTATION_NEARBY_RADIUS);
  const windowEnd = Math.min(map.text.length, flatTo + ANNOTATION_NEARBY_RADIUS);

  let index = indexOfWithin(map.text, needle, windowStart, windowEnd);
  if (index < 0) index = indexOfWithin(map.spaced, needle, windowStart, windowEnd);
  if (index < 0) index = map.text.indexOf(needle);
  if (index < 0) index = map.spaced.indexOf(needle);
  if (index < 0) return null;
  return {
    start: index,
    end: index + needle.length,
    crossNode: !isInsideSingleSegment(map, index, index + needle.length),
  };
}

interface ReanchorResult {
  list: AnnotationRange[];
  reanchored: number;
  dropped: number;
}

/** 校验 / 重锚定一批批注，返回可渲染的区间与统计。 */
function reanchorAnnotations(
  doc: PMNode,
  list: AnnotationRange[],
  map: DocTextMap,
): ReanchorResult {
  const resolved: AnnotationRange[] = [];
  let reanchored = 0;
  let dropped = 0;

  for (const item of list) {
    if (!item || typeof item !== 'object') continue;
    const rawFrom = Number(item.from);
    const rawTo = Number(item.to);
    const clamped = clampAnnotationRange(doc, rawFrom, rawTo);
    if (!clamped) continue;

    const needle =
      typeof item.text === 'string' ? item.text.trim() : '';
    if (!needle) {
      // 没有原文：保持旧行为，只夹紧区间。
      resolved.push({ ...item, from: clamped.from, to: clamped.to });
      continue;
    }

    if (annotationTextMatches(doc, rawFrom, rawTo, needle)) {
      resolved.push({ ...item, from: clamped.from, to: clamped.to });
      continue;
    }

    // offset 已漂移：先附近、后全文搜索原文。
    const flatFrom = pmToFlatStart(
      map,
      Number.isFinite(rawFrom) ? rawFrom : clamped.from,
    );
    const flatTo = pmToFlatEnd(
      map,
      Number.isFinite(rawTo) ? rawTo : clamped.to,
    );
    const found = findAnnotationText(map, needle, flatFrom, flatTo);
    if (!found) {
      dropped += 1;
      continue;
    }
    const anchored = clampAnnotationRange(
      doc,
      flatToPmStart(map, found.start),
      flatToPmEnd(map, found.end),
    );
    if (!anchored) {
      dropped += 1;
      continue;
    }
    reanchored += 1;
    resolved.push({ ...item, from: anchored.from, to: anchored.to });
  }

  return { list: resolved, reanchored, dropped };
}

/**
 * 批注底色 → 夜间版本：保留色相、统一压到 ~30% 透明度。
 * 批注存的颜色是给亮色纸面配的实心浅色（#fef3c7 等）；夜间若照搬，
 * 浅底叠浅字等于看不见。认不出的颜色原样返回。
 */
function annotationDarkColor(color: string): string {
  let rgb: [number, number, number] | null = null;
  const hex = color.trim().match(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i);
  if (hex) {
    const body =
      hex[1].length === 3
        ? hex[1].split('').map((ch) => ch + ch).join('')
        : hex[1];
    rgb = [
      parseInt(body.slice(0, 2), 16),
      parseInt(body.slice(2, 4), 16),
      parseInt(body.slice(4, 6), 16),
    ];
  } else {
    const fn = color.match(/rgba?\(([^)]+)\)/i);
    if (fn) {
      const parts = fn[1].split(',').map((part) => parseFloat(part));
      if (parts.length >= 3 && parts.slice(0, 3).every(Number.isFinite)) {
        rgb = [parts[0], parts[1], parts[2]];
      }
    }
  }
  if (!rgb) return color;
  const clamp = (n: number) => Math.round(Math.max(0, Math.min(255, n)));
  return `rgba(${clamp(rgb[0])}, ${clamp(rgb[1])}, ${clamp(rgb[2])}, 0.3)`;
}

function buildAnnotationDecorations(doc: PMNode, list: unknown): DecorationSet {
  if (!Array.isArray(list) || list.length === 0) return DecorationSet.empty;
  const decorations: Decoration[] = [];
  for (const raw of list) {
    if (!raw || typeof raw !== 'object') continue;
    const item = raw as Partial<AnnotationRange>;
    const range = clampAnnotationRange(doc, Number(item.from), Number(item.to));
    if (!range) continue;
    const color =
      typeof item.color === 'string' && item.color.trim()
        ? item.color.trim()
        : ANNOTATION_DEFAULT_COLOR;
    const description =
      typeof item.description === 'string' ? item.description : '';
    const attrs: Record<string, string> = {
      class: 'nm-annotation',
      // 不直接写 background-color：交给主题 CSS 决定亮/暗两套底色
      // （见 BASE_CSS 的 .nm-annotation 与 html.dark 规则）。
      style: `--nm-annotation-color:${color};--nm-annotation-dark:${annotationDarkColor(color)}`,
      title: description,
    };
    if (item.id !== undefined && item.id !== null) {
      attrs['data-annotation-id'] = String(item.id);
    }
    decorations.push(Decoration.inline(range.from, range.to, attrs));
  }
  return DecorationSet.create(doc, decorations);
}

const AnnotationHighlights = Extension.create({
  name: 'nmAnnotationHighlights',

  addProseMirrorPlugins() {
    return [
      new Plugin<AnnotationState>({
        key: annotationPluginKey,
        state: {
          init: () => ({ decorations: DecorationSet.empty }),
          apply(tr, previous) {
            const meta = tr.getMeta(annotationPluginKey) as unknown;
            if (meta !== undefined) {
              return { decorations: buildAnnotationDecorations(tr.doc, meta) };
            }
            // 用户编辑时跟随 mapping 平移，避免批注位置漂移。
            if (tr.docChanged) {
              return {
                decorations: previous.decorations.map(tr.mapping, tr.doc),
              };
            }
            return previous;
          },
        },
        props: {
          decorations(state) {
            return (
              annotationPluginKey.getState(state)?.decorations ??
              DecorationSet.empty
            );
          },
        },
      }),
    ];
  },
});

/**
 * 在给定容器上挂载一个 TipTap 编辑器。
 *
 * 容器由 Rust/Leptos 提供；本函数会创建一个 `.nm-editor-surface` 子节点作为
 * ProseMirror 挂载点，destroy 时移除（不清理父容器里的其它内容）。
 */
export function mountEditor(
  element: HTMLElement,
  options: EditorMountOptions = {},
): EditorHandle {
  const doc = element.ownerDocument;
  ensureBaseCss(doc);

  element.classList.add('nm-editor-host');
  const existing = element.querySelector<HTMLElement>(':scope > .nm-editor-surface');
  const surface = existing ?? doc.createElement('div');
  if (!existing) {
    surface.className = 'nm-editor-surface';
    element.appendChild(surface);
  }

  const chapterId = options.chapterId ?? '';
  const placeholder = resolvePlaceholder(options.placeholder);
  const listeners = new Set<(payload: EditorUpdatePayload) => void>();

  let composing = false;
  let revision = 0;
  let pending = false;
  let timer: number | undefined;
  let destroyed = false;
  // 最近一次 setAnnotations 的重锚定统计（Rust 侧可读，不弹错）。
  let annotationDrift: AnnotationAnchorDrift = { reanchored: 0, dropped: 0 };

  const readSelection = (editor: Editor): EditorSelectionPayload => {
    const { from, to, empty } = editor.state.selection;
    let text = '';
    try {
      text = editor.state.doc.textBetween(from, to, ' ');
    } catch {
      text = '';
    }
    let rect: EditorSelectionRect | null = null;
    if (!empty) {
      const sel = doc.defaultView?.getSelection();
      if (sel && sel.rangeCount > 0) {
        try {
          rect = toRect(sel.getRangeAt(0));
        } catch {
          rect = null;
        }
      }
    }
    return { chapterId, from, to, empty, text, rect };
  };

  const buildPayload = (editor: Editor): EditorUpdatePayload => {
    const html = editor.getHTML();
    return {
      chapterId,
      html,
      textLength: htmlToText(html).length,
      composing,
      revision: ++revision,
    };
  };

  const dispatch = (editor: Editor): void => {
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    if (!pending || destroyed) return;
    pending = false;
    const payload = buildPayload(editor);
    try {
      options.onChange?.(payload);
    } catch (err) {
      console.error('[nm-engine] onChange 回调失败', err);
    }
    for (const cb of Array.from(listeners)) {
      try {
        cb(payload);
      } catch (err) {
        console.error('[nm-engine] onChange 监听器失败', err);
      }
    }
  };

  const schedule = (editor: Editor): void => {
    if (destroyed) return;
    pending = true;
    if (timer !== undefined) clearTimeout(timer);
    const delay = options.updateDebounceMs ?? 120;
    timer = doc.defaultView?.setTimeout(() => dispatch(editor), delay) as
      | number
      | undefined;
  };

  const editor = new Editor({
    element: surface,
    extensions: [
      StarterKit.configure({
        heading: { levels: [1, 2, 3] },
        codeBlock: { HTMLAttributes: { class: 'code-block' } },
        // 与旧版一致：禁用 <hr>，避免正文误插分隔线
        horizontalRule: false,
      }),
      Placeholder.configure({
        placeholder: ({ node }: { node: { type: { name: string } } }) =>
          node.type.name === 'heading' ? placeholder.heading : placeholder.body,
      }),
      CustomHighlight.configure({ multicolor: true }),
      Underline,
      CharacterCount,
      InlineDraftExtension,
      AnnotationHighlights,
    ],
    content: ensureHtmlContent(options.content ?? ''),
    editable: options.editable ?? true,
    // 基础样式由 BASE_CSS 提供，禁止 TipTap 注入 <style>
    injectCSS: false,
    editorProps: {
      attributes: { class: 'ProseMirror' },
    },
    onUpdate: ({ editor: instance }) => schedule(instance),
    onSelectionUpdate: ({ editor: instance }) => {
      const payload = readSelection(instance);
      const cb = options.onSelection ?? options.onSelectionChange;
      if (cb) {
        try {
          cb(payload);
        } catch (err) {
          console.error('[nm-engine] onSelection 回调失败', err);
        }
      }
    },
    onFocus: () => options.onFocus?.(),
    onBlur: () => {
      // 失焦强制落一次，避免快速切章丢字
      dispatch(editor);
      options.onBlur?.();
    },
  });

  const onCompositionStart = (): void => {
    composing = true;
    options.onCompositionChange?.(true);
  };
  const onCompositionEnd = (): void => {
    composing = false;
    options.onCompositionChange?.(false);
    // 组合结束后补一次更新
    schedule(editor);
  };
  element.addEventListener('compositionstart', onCompositionStart);
  element.addEventListener('compositionend', onCompositionEnd);

  const handle: EditorHandle = {
    chapterId,

    getHTML: () => editor.getHTML(),

    setContent: (html, emitUpdate = false) => {
      if (destroyed) return;
      if (composing) return; // IME 组合态禁止替换文档
      const next = ensureHtmlContent(html ?? '');
      if (editor.getHTML() === next) return; // 避免无意义事务
      editor.commands.setContent(next, emitUpdate);
    },

    focus: () => {
      if (!destroyed) editor.commands.focus();
    },

    onChange: (cb) => {
      listeners.add(cb);
      return () => {
        listeners.delete(cb);
      };
    },

    getJSON: () => editor.getJSON(),
    getText: () => editor.getText(),
    insertText: (text: string) => {
      if (destroyed) return false;
      return editor.chain().focus().insertContent(text).run();
    },
    getWordCount: () => htmlToText(editor.getHTML()).length,
    getCharacterCount: () => {
      const storage = editor.storage as {
        characterCount?: { characters?: () => number };
      };
      return storage.characterCount?.characters?.() ?? 0;
    },
    isComposing: () => composing,
    setEditable: (editable) => {
      if (!destroyed) editor.setEditable(editable);
    },
    isEditable: () => editor.isEditable,
    getSelection: () => readSelection(editor),

    undo: () => (destroyed ? false : editor.commands.undo()),
    redo: () => (destroyed ? false : editor.commands.redo()),
    canUndo: () => (destroyed ? false : editor.can().undo()),
    canRedo: () => (destroyed ? false : editor.can().redo()),

    // ---- 查找替换 ----
    findMatches: (query) =>
      destroyed ? 0 : collectTextMatches(editor, query).matches.length,

    focusMatch: (query, index) => {
      if (destroyed) return -1;
      const { map, matches } = collectTextMatches(editor, query);
      if (matches.length === 0) return -1;
      const raw = Math.trunc(Number(index) || 0);
      const safe = ((raw % matches.length) + matches.length) % matches.length;
      const range = flatMatchToPm(map, matches[safe]);
      if (range.to <= range.from) return -1;
      // 用原生选区高亮当前匹配并滚动到视图；不额外维护 Decoration。
      editor.commands.setTextSelection({ from: range.from, to: range.to });
      editor.commands.scrollIntoView();
      return safe;
    },

    replaceMatch: (query, replacement, all) => {
      if (destroyed) return 0;
      const { map, matches } = collectTextMatches(editor, query);
      if (matches.length === 0) return 0;
      const text = replacement ?? '';
      const tr = editor.state.tr;
      const schema = editor.state.schema;

      const replaceOne = (match: FlatMatch): boolean => {
        const range = flatMatchToPm(map, match);
        if (range.to <= range.from) return false;
        if (match.crossNode) {
          // 跨文本节点 / 段落：replaceWith 会丢掉被替换区间内的 marks，
          // 且段落边界会被合并；这是跨节点替换已知的语义损失。
          if (text) {
            tr.replaceWith(range.from, range.to, schema.text(text));
          } else {
            tr.delete(range.from, range.to);
          }
        } else {
          // 同一文本节点：insertText 保留原区间前后的 marks。
          tr.insertText(text, range.from, range.to);
        }
        return true;
      };

      if (all) {
        let count = 0;
        // 从后往前替换，避免前面的替换导致后面的字符下标 / PM 位置偏移。
        for (let i = matches.length - 1; i >= 0; i -= 1) {
          if (replaceOne(matches[i])) count += 1;
        }
        if (count > 0) editor.view.dispatch(tr);
        return count;
      }

      // 单次替换：优先替换当前选区所在的匹配，否则替换光标后的第一个（末尾回绕）。
      const selection = editor.state.selection;
      let targetIndex = -1;
      for (let i = 0; i < matches.length; i += 1) {
        const range = flatMatchToPm(map, matches[i]);
        if (range.from === selection.from && range.to === selection.to) {
          targetIndex = i;
          break;
        }
      }
      if (targetIndex === -1) {
        for (let i = 0; i < matches.length; i += 1) {
          if (flatMatchToPm(map, matches[i]).from >= selection.from) {
            targetIndex = i;
            break;
          }
        }
      }
      if (targetIndex === -1) targetIndex = 0;

      if (!replaceOne(matches[targetIndex])) return 0;
      editor.view.dispatch(tr);
      return 1;
    },

    clearSearch: () => {
      if (destroyed) return;
      // 当前实现没有持久 Decoration：搜索高亮就是原生选区。
      // 关闭查找条时把选区折叠到末尾，避免整段文字一直处于选中态。
      const { empty, to } = editor.state.selection;
      if (!empty) editor.commands.setTextSelection(to);
    },

    // ---- 批注高亮 ----
    setAnnotations: (list) => {
      if (destroyed) return;
      const doc = editor.state.doc;
      const rawList = (Array.isArray(list) ? list : []) as AnnotationRange[];
      const result = reanchorAnnotations(doc, rawList, buildDocTextMap(doc));
      annotationDrift = {
        reanchored: result.reanchored,
        dropped: result.dropped,
      };
      // 供其它 JS / Rust（通过 window）读取；Rust 侧只记录，不弹错。
      if (typeof window !== 'undefined') {
        window.__nmAnnotationDrift = { ...annotationDrift };
      }
      if (annotationDrift.reanchored > 0 || annotationDrift.dropped > 0) {
        console.info('[nm-engine] 批注重锚定', annotationDrift);
      }
      // meta-only 事务：docChanged=false，不触发 onUpdate / 自动保存 / undo。
      editor.view.dispatch(
        editor.state.tr.setMeta(annotationPluginKey, result.list),
      );
    },

    getAnnotationAnchorDrift: () => ({ ...annotationDrift }),

    clearAnnotations: () => {
      if (destroyed) return;
      if (!annotationPluginKey.getState(editor.state)) return;
      editor.view.dispatch(
        editor.state.tr.setMeta(annotationPluginKey, []),
      );
    },

    // ---- 选区格式化 ----
    toggleBold: () => (destroyed ? false : editor.chain().focus().toggleBold().run()),
    toggleItalic: () => (destroyed ? false : editor.chain().focus().toggleItalic().run()),
    toggleUnderline: () => (destroyed ? false : editor.chain().focus().toggleUnderline().run()),
    toggleHighlight: (color = 'rgba(245, 158, 11, 0.12)') =>
      destroyed ? false : editor.chain().focus().toggleHighlight({ color }).run(),

    // ---- 内联草稿（Ghost / 内联续写） ----
    setInlineDraft: (draft) => {
      if (destroyed) return;
      const normalized = normalizeDraft(editor.state.doc, draft);
      editor.view.dispatch(
        editor.state.tr.setMeta(INLINE_DRAFT_META, normalized),
      );
    },

    updateInlineDraft: (id, text, status) => {
      if (destroyed) return false;
      const current = inlineDraftPluginKey.getState(editor.state);
      if (!current || current.id !== id) return false;
      const next: InlineDraft = {
        ...current,
        text: typeof text === 'string' ? text : current.text,
        status: status === 'streaming' || status === 'ready' ? status : current.status,
      };
      editor.view.dispatch(editor.state.tr.setMeta(INLINE_DRAFT_META, next));
      return true;
    },

    commitInlineDraft: (id) =>
      destroyed ? false : commitInlineDraftInEditor(editor, id),

    clearInlineDraft: (id) => {
      if (destroyed) return;
      const current = inlineDraftPluginKey.getState(editor.state);
      if (!current) return;
      if (id !== undefined && current.id !== id) return;
      editor.view.dispatch(editor.state.tr.setMeta(INLINE_DRAFT_META, null));
    },

    getInlineDraft: () => {
      if (destroyed) return null;
      const draft = inlineDraftPluginKey.getState(editor.state);
      return draft ? { ...draft } : null;
    },

    getAnchor: () => {
      const sel = readSelection(editor);
      return { from: sel.from, to: sel.to, empty: sel.empty, text: sel.text };
    },

    getContext: (maxBefore = 800, maxAfter = 400) => {
      if (destroyed) return { before: '', after: '', paragraph: '' };
      const state = editor.state;
      const doc = state.doc;
      const { from, to } = state.selection;
      const beforeAll = doc.textBetween(0, from, '\n', '\n');
      const afterAll = doc.textBetween(to, doc.content.size, '\n', '\n');
      const beforeChars = Array.from(beforeAll);
      const beforeLimit = Math.max(0, Math.trunc(Number(maxBefore) || 0));
      const before = beforeChars
        .slice(Math.max(0, beforeChars.length - beforeLimit))
        .join('');
      const afterChars = Array.from(afterAll);
      const afterLimit = Math.max(0, Math.trunc(Number(maxAfter) || 0));
      const after = afterChars.slice(0, afterLimit).join('');
      let paragraph = '';
      try {
        const $from = doc.resolve(from);
        const parent = $from.parent;
        if (parent && parent.isTextblock) {
          paragraph = doc.textBetween($from.start(), $from.end(), '\n', '\n');
        }
      } catch {
        /* 位置越界时忽略，只返回 before/after */
      }
      return { before, after, paragraph };
    },

    // ---- Ghost Text（兼容旧接口，等价于 kind='ghost' 的草稿） ----
    insertGhostText: (text) => {
      if (destroyed) return;
      const value = (text ?? '').trim();
      if (!value) {
        const current = inlineDraftPluginKey.getState(editor.state);
        if (current && current.kind === 'ghost') {
          editor.view.dispatch(editor.state.tr.setMeta(INLINE_DRAFT_META, null));
        }
        return;
      }
      const selection = editor.state.selection;
      const from = selection.empty
        ? Math.min(selection.from, editor.state.doc.content.size)
        : Math.max(1, editor.state.doc.content.size - 1);
      editor.view.dispatch(
        editor.state.tr.setMeta(INLINE_DRAFT_META, {
          id: 'legacy-ghost',
          kind: 'ghost',
          from,
          to: from,
          text: value,
          status: 'ready',
        }),
      );
    },

    acceptGhostText: () => (destroyed ? false : commitInlineDraftInEditor(editor)),

    clearGhostText: () => {
      if (destroyed) return;
      const current = inlineDraftPluginKey.getState(editor.state);
      if (!current || current.kind !== 'ghost') return;
      editor.view.dispatch(editor.state.tr.setMeta(INLINE_DRAFT_META, null));
    },

    hasGhostText: () => {
      const draft = inlineDraftPluginKey.getState(editor.state);
      return !!draft && draft.kind === 'ghost' && !!draft.text;
    },

    flush: () => {
      if (!destroyed) dispatch(editor);
    },

    destroy: () => {
      if (destroyed) return;
      destroyed = true;
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      pending = false;
      element.removeEventListener('compositionstart', onCompositionStart);
      element.removeEventListener('compositionend', onCompositionEnd);
      listeners.clear();
      editor.destroy();
      if (surface.parentNode) surface.parentNode.removeChild(surface);
    },
  };

  return handle;
}

/** 旧版字数口径的独立工具（Rust 可直接调用）。 */
export function htmlToTextLength(html: string): number {
  return htmlToText(html).length;
}

/** 纯文本 → 段落 HTML；已是 HTML 原样返回。 */
export function normalizeContent(raw: string): string {
  return ensureHtmlContent(raw ?? '');
}

export { ensureHtmlContent, htmlToText };



// ---------------------------------------------------------------------------
// 全局挂载：IIFE 加载后立即可用，Rust 不需要 import map / 动态 import。
// ---------------------------------------------------------------------------
interface NmEngineNamespace {
  version?: number;
  mountEditor?: typeof mountEditor;
  normalizeContent?: typeof normalizeContent;
  htmlToTextLength?: typeof htmlToTextLength;
  ensureHtmlContent?: typeof ensureHtmlContent;
  htmlToText?: typeof htmlToText;
  testEncryption?: typeof testEncryption;
  createDock?: typeof createDock;
  clearEncryption?: typeof clearEncryption;
  downloadZip?: typeof downloadZip;
}

declare global {
  interface Window {
    __nmEngine?: NmEngineNamespace;
    /** 最近一次 `setAnnotations` 的重锚定统计（Rust 侧按需读取）。 */
    __nmAnnotationDrift?: AnnotationAnchorDrift;
  }
}

if (typeof window !== 'undefined') {
  const ns: NmEngineNamespace = window.__nmEngine ?? {};
  ns.version = 1;
  ns.mountEditor = mountEditor;
  ns.normalizeContent = normalizeContent;
  ns.htmlToTextLength = htmlToTextLength;
  ns.ensureHtmlContent = ensureHtmlContent;
  ns.htmlToText = htmlToText;
  ns.testEncryption = testEncryption;
  ns.clearEncryption = clearEncryption;
  ns.createDock = createDock;
  ns.downloadZip = downloadZip;
  window.__nmEngine = ns;
}

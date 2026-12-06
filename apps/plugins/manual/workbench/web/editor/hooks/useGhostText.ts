import { useCallback, useEffect, useRef } from 'react';
import type { Editor } from '@tiptap/react';
import { GHOST_ACCEPT_EVENT, GHOST_TEXT_META } from '../extensions/GhostTextExtension';
import { getCurrentProjectId, resolveApiUrl } from '@novel-plugins/data-core/api/apiClient';
import { useChapterStore } from '@novel-plugins/data-core/stores';

// ============================================================
// Ghost Text 预判驱动 —— 「停笔出提示，动笔就消失」
//
// 触发条件（全部满足才请求）：
//   · 编辑器聚焦、无选区、光标在行内文本块
//   · **光标必须在正文末尾**（光标后没有正文）—— 只预测「接下来写什么」，
//     回改中间段落时不出提示（2026-12-05：此前任意位置都会弹，干扰改稿）
//   · 光标前有足够上下文（≥ 12 字），否则开头的提示没有意义
//   · 停笔 1500ms（防抖；输入法组合态期间不触发）
//   · 上一次 ghost 已被用户接受/丢弃（同一时刻只保留一个在途请求）
//
// 消失条件：
//   · 用户任何编辑（docChanged）→ 扩展内部自动清除
//   · 光标移动 / 失焦 / 切换章节 → 这里主动清除
//   · 再次停笔时会重新请求
//
// 成本控制：故事笔记按章节内容哈希缓存，命中则只发「笔记 + 局部原文」。
// ============================================================

const IDLE_MS = 1500;
const MIN_CONTEXT_CHARS = 12;
const BEFORE_MAX_CHARS = 600;
const AFTER_MAX_CHARS = 200;
const NOTE_MAX_CHARS = 1500;
/** 同一章节笔记缓存：章节内容变了才重建（原型用，进程内即可） */
const noteCache = new Map<string, { hash: string; note: string }>();

interface GhostResponse {
  success?: boolean;
  data?: { ghost?: string };
}

export interface UseGhostTextOptions {
  /** 总开关（用户设置 / 红石开关） */
  enabled: boolean;
  /** 单次预判最长字数 */
  maxChars?: number;
}

/**
 * 光标是否在**正文末尾**：光标之后不再有任何文字（允许末尾是空段落）。
 *
 * 实现：从光标到文档末尾取文本，去掉空白后必须为空。
 * 这样「最后一段里光标停在中间」也算不在末尾 —— 那时后面已有内容，不该再预测。
 */
function isCursorAtDocumentEnd(editor: Editor): boolean {
  const { state } = editor;
  const { selection } = state;
  if (!selection.empty) return false;
  const tail = state.doc.textBetween(selection.from, state.doc.content.size, '\n', ' ');
  return tail.trim().length === 0;
}

/** 取光标前/后文本（只取当前文本块所在的局部，避免整章序列化） */
function readAroundCursor(editor: Editor): { before: string; after: string; pos: number } | null {
  const { state } = editor;
  const { selection } = state;
  if (!selection.empty) return null;
  if (!isCursorAtDocumentEnd(editor)) return null;
  const pos = selection.from;
  const $pos = state.doc.resolve(pos);
  const parent = $pos.parent;
  if (!parent.isTextblock) return null;
  // ★ parent.textBetween 的入参是**相对该节点**的偏移，不是文档绝对位置。
  //   传绝对位置会越界，ProseMirror 抛 `Cannot read properties of undefined (reading 'nodeSize')`
  //   （实测踩到：浏览器控制台报在 _Fragment.nodesBetween）。
  const blockStart = $pos.start();
  const offset = pos - blockStart;
  let before = parent.textBetween(0, offset, '\n', ' ');
  const after = parent.textBetween(offset, parent.content.size, '\n', ' ');

  /**
   * 末尾新起一段时，当前段落是空的 —— 这时只用本段文字做上下文等于没有上下文。
   * 补上前面几段（最多 600 字），保证「回车另起一段继续写」也能出提示。
   */
  if (before.trim().length < MIN_CONTEXT_CHARS) {
    const prevStart = Math.max(0, blockStart - BEFORE_MAX_CHARS * 2);
    const prev = state.doc.textBetween(prevStart, Math.max(prevStart, blockStart - 1), '\n', ' ');
    before = `${prev}\n${before}`;
  }
  return { before, after, pos };
}

/** 用当前章节正文生成/复用故事笔记（原型：本地规则式提取，不额外调用模型） */
function buildStoryNote(editor: Editor, chapterId: string): string {
  const fullText = editor.getText();
  const hash = `${chapterId}:${fullText.length}:${fullText.slice(0, 80)}`;
  const cached = noteCache.get(chapterId);
  if (cached && cached.hash === hash) return cached.note;

  const chapters = useChapterStore.getState().chapters;
  const idx = chapters.findIndex((c) => c.id === chapterId);
  const prevTitles = chapters
    .slice(Math.max(0, idx - 3), Math.max(0, idx))
    .map((c) => `第 ${c.order} 章 ${c.title}（${c.wordCount ?? 0} 字）`);

  /**
   * ★ 2026-12-06：笔记改成「只做背景」。
   *   对照实验里，旧进度（上一晚的事件）会把新场景开头的预判拉回去；
   *   这里减少尾部段落（6 → 3），并明确标注它只用于人物/设定一致性 ——
   *   情节推进交给【光标前文本】。
   */
  const paragraphs = fullText.split(/\n+/).map((s) => s.trim()).filter(Boolean);
  const tail = paragraphs.slice(-3).join('\n');
  const note = [
    prevTitles.length ? `【前情章节（仅背景）】\n${prevTitles.join('\n')}` : '',
    tail ? `【本章已写内容（末尾，仅背景）】\n${tail.slice(-NOTE_MAX_CHARS)}` : '',
  ]
    .filter(Boolean)
    .join('\n\n');

  noteCache.set(chapterId, { hash, note });
  return note;
}

export function useGhostText(editor: Editor | null, options: UseGhostTextOptions): void {
  const { enabled, maxChars = 18 } = options;
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  /** 最近一次请求时光标位置：返回后若光标已移动，丢弃结果 */
  const requestedPosRef = useRef<number | null>(null);
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;

  const clearGhost = useCallback(() => {
    if (!editor || editor.isDestroyed) return;
    editor.view.dispatch(editor.state.tr.setMeta(GHOST_TEXT_META, null));
  }, [editor]);

  const cancelPending = useCallback(() => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
    requestedPosRef.current = null;
  }, []);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;

    const requestGhost = async () => {
      if (!enabledRef.current) return;
      if (!editor.isEditable || !editor.isFocused) return;
      // 预判是旁路能力：任何内部异常都必须吞掉，绝不能冒泡成未捕获的 Promise 拒绝
      let around: ReturnType<typeof readAroundCursor>;
      try {
        around = readAroundCursor(editor);
      } catch (e) {
        console.warn('[ghost] 读取光标上下文失败（已跳过）:', e);
        return;
      }
      if (!around) return;
      const before = around.before.slice(-BEFORE_MAX_CHARS);
      if (Array.from(before.trim()).length < MIN_CONTEXT_CHARS) return;

      const chapterId = useChapterStore.getState().currentChapterId;
      if (!chapterId) return;

      const controller = new AbortController();
      abortRef.current = controller;
      requestedPosRef.current = around.pos;
      // 客户端兜底超时：比服务端 10s 略长，避免两端同时掐断时把错误当成网络失败
      const timeout = setTimeout(() => controller.abort(), 12000);

      try {
        const res = await fetch(
          resolveApiUrl('ai/ghost'),
          {
            method: 'POST',
            credentials: 'include',
            signal: controller.signal,
            headers: {
              'Content-Type': 'application/json',
              'X-Project-Id': getCurrentProjectId() ?? '',
            },
            body: JSON.stringify({
              beforeText: before,
              afterText: around.after.slice(0, AFTER_MAX_CHARS),
              storyNote: buildStoryNote(editor, chapterId),
              chapterTitle: useChapterStore.getState().chapters.find((c) => c.id === chapterId)?.title,
              maxChars,
            }),
          },
        );
        if (!res.ok) return;
        const json = (await res.json().catch(() => null)) as GhostResponse | null;
        const ghost = json?.data?.ghost?.trim();
        if (!ghost) return;

        // 结果回来时：编辑器还在、仍是同一光标、无选区、聚焦 —— 才显示
        if (editor.isDestroyed || !editor.isFocused) return;
        if (requestedPosRef.current !== editor.state.selection.from) return;
        if (!editor.state.selection.empty) return;
        editor.view.dispatch(
          editor.state.tr.setMeta(GHOST_TEXT_META, {
            pos: editor.state.selection.from,
            text: ghost,
          }),
        );
      } catch {
        // 预判是旁路：网络错误 / 超时 / abort 一律静默
      } finally {
        clearTimeout(timeout);
        if (abortRef.current === controller) abortRef.current = null;
      }
    };

    const schedule = () => {
      if (!enabledRef.current) return;
      cancelPending();
      clearGhost();
      timerRef.current = setTimeout(() => {
        timerRef.current = null;
        void requestGhost();
      }, IDLE_MS);
    };

    const onUpdate = ({ transaction }: { transaction: unknown }) => {
      // 任何文档变化都会让 ghost 失效（扩展内已清除），这里只重置计时
      const tr = transaction as { docChanged?: boolean };
      if (tr?.docChanged) schedule();
    };
    const onSelectionUpdate = () => {
      cancelPending();
      clearGhost();
      schedule();
    };
    const onBlur = () => {
      cancelPending();
      clearGhost();
    };
    const onFocus = () => schedule();
    const onCompositionStart = () => cancelPending();
    const onCompositionEnd = () => schedule();

    editor.on('update', onUpdate);
    editor.on('selectionUpdate', onSelectionUpdate);
    editor.on('blur', onBlur);
    editor.on('focus', onFocus);

    /** Tab 接受：把 ghost 文本插入文档，并把光标移到插入内容之后 */
    const onAccept = (event: Event) => {
      const detail = (event as CustomEvent<{ pos: number; text: string }>).detail;
      if (!detail?.text) return;
      const { state } = editor;
      // 位置必须仍与显示时一致，否则放弃（用户可能在这期间移动了光标）
      if (!state.selection.empty || state.selection.from !== detail.pos) return;
      editor
        .chain()
        .focus()
        .insertContentAt(detail.pos, detail.text)
        .setTextSelection(detail.pos + detail.text.length)
        .run();
      // ★ 这里**不要** cancelPending()：插入文本会同步触发 'update'，
      //   onUpdate 已经排好了下一次预判的计时器；再取消一次会把刚排的计时清掉，
      //   表现为「接受一次后再也不出提示」（实测踩到）。
    };

    const dom = editor.view.dom;
    dom.addEventListener('compositionstart', onCompositionStart);
    dom.addEventListener('compositionend', onCompositionEnd);
    dom.addEventListener(GHOST_ACCEPT_EVENT, onAccept);

    schedule();

    return () => {
      cancelPending();
      editor.off('update', onUpdate);
      editor.off('selectionUpdate', onSelectionUpdate);
      editor.off('blur', onBlur);
      editor.off('focus', onFocus);
      dom.removeEventListener('compositionstart', onCompositionStart);
      dom.removeEventListener('compositionend', onCompositionEnd);
      dom.removeEventListener(GHOST_ACCEPT_EVENT, onAccept);
    };
  }, [editor, maxChars, cancelPending, clearGhost]);

  // 关闭开关时立即清掉现有 ghost
  useEffect(() => {
    if (!enabled) {
      cancelPending();
      clearGhost();
    }
  }, [enabled, cancelPending, clearGhost]);
}

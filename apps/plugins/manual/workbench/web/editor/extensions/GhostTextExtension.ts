import { Extension } from '@tiptap/core';
import { Plugin, PluginKey } from '@tiptap/pm/state';
import { Decoration, DecorationSet } from '@tiptap/pm/view';
import type { Node as PMNode } from '@tiptap/pm/model';

// Ghost Text 预判：在光标处渲染一段灰色「虚拟续写」。
//
// 为什么用 Decoration 而不是往文档里插入文本：
//   插入文本会进 undo 栈、触发 update 事件（进而触发落盘与字数统计），
//   用户按 Esc 取消还得再删一遍 —— Decoration 只影响渲染，文档本身不变。
//
// 与 JumpHighlightExtension 同构：外部通过 transaction meta 驱动。
//   tr.setMeta(GHOST_TEXT_META, { pos, text })   // 显示
//   tr.setMeta(GHOST_TEXT_META, null)            // 清除
//
// 只接受**行内**插入点（parent 必须是 paragraph / heading 等文本块），
// 且光标必须处于选区起点（有选区时不显示，避免遮住用户选中的内容）。

export const GHOST_TEXT_META = 'nmGhostText';

/** Tab 接受 ghost 时派发的 DOM 事件（由 useGhostText 监听后写回文档） */
export const GHOST_ACCEPT_EVENT = 'nm:ghost-accept';

export interface GhostTextPayload {
  /** 文档位置（绝对 pos） */
  pos: number;
  /** 预览文本 */
  text: string;
}

interface GhostState {
  pos: number;
  text: string;
}

const pluginKey = new PluginKey<GhostState | null>('nmGhostText');

/** 用 widget decoration 渲染：不进入文档模型，不产生 contenteditable 文本节点 */
const GHOST_ATTR = 'data-nm-ghost';

function buildDecoration(doc: PMNode, state: GhostState | null | undefined): DecorationSet {
  if (!state || !state.text) return DecorationSet.empty;
  const { pos, text } = state;
  if (!Number.isFinite(pos) || pos < 0 || pos > doc.content.size) return DecorationSet.empty;
  return DecorationSet.create(doc, [
    Decoration.widget(pos, () => {
      const span = document.createElement('span');
      span.className = 'nm-ghost-text';
      span.setAttribute(GHOST_ATTR, '1');
      span.setAttribute('aria-hidden', 'true');
      span.textContent = text;
      return span;
    }, { side: 1, ignoreSelection: true }),
  ]);
}

export const GhostTextExtension = Extension.create({
  name: 'nmGhostText',

  addKeyboardShortcuts() {
    return {
      /**
       * Tab 接受 ghost。
       *
       * 只在「有 ghost 且光标正好在它前面」时拦截；其余情况返回 false，
       * 让 Tab 保持原有语义（ProseMirror 的默认 Tab 会插入缩进/跳焦点）。
       *
       * 真正的写入由 useGhostText 监听 GHOST_ACCEPT_EVENT 完成 ——
       * 那里同时掌握 chapterId 与「是否仍在同一位置」的判定，避免在这里重复一遍。
       */
      Tab: () => {
        const state = this.editor.state;
        const ghost = pluginKey.getState(state);
        if (!ghost || !ghost.text) return false;
        if (!state.selection.empty) return false;
        if (state.selection.from !== ghost.pos) return false;
        this.editor.view.dom.dispatchEvent(
          new CustomEvent(GHOST_ACCEPT_EVENT, { detail: { pos: ghost.pos, text: ghost.text } }),
        );
        return true;
      },
    };
  },

  addProseMirrorPlugins() {
    return [
      new Plugin<GhostState | null>({
        key: pluginKey,
        state: {
          init: () => null,
          apply(tr, old) {
            const meta = tr.getMeta(GHOST_TEXT_META) as GhostTextPayload | null | undefined;
            if (meta === null) return null;
            if (meta) return { pos: meta.pos, text: meta.text };
            // 用户一旦编辑文档，ghost 立即失效（这是「一动笔就消失」的实现点）
            if (tr.docChanged) return null;
            if (!old) return null;
            // 选区移动也清掉：光标换位置后旧预览没有意义
            return tr.selectionSet ? null : old;
          },
        },
        props: {
          decorations(state) {
            return buildDecoration(state.doc, pluginKey.getState(state));
          },
        },
      }),
    ];
  },
});

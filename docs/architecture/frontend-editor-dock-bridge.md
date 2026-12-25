# 前端富文本编辑器与停靠布局桥接设计

> 状态：已实施（dockview-core 桥接 + Rust DockHost）
> 日期：2026-12-09
> 关联：`docs/architecture/frontend-rust-rewrite.md`（F1 壳层 / F3 编辑器）
> 范围：`apps/web-rs`（Leptos 0.8 CSR）接入 TipTap 与 dockview-core
> 约束：Rust 拥有页面、状态、布局与业务数据；JS 仅作为引擎库桥接；不改 `apps/web`、不提交

---

## 0. 结论（TL;DR）

1. **编辑器不用 `@tiptap/react`**。`@tiptap/core` 本身与框架无关，直接
   `new Editor({ element, extensions, content, ... })` 挂到普通 `div` 即可。
   旧代码中的 `EditorContent` / `useEditor` 只是 React 适配层，全部丢弃。
2. **停靠布局用 `dockview-core`（vanilla）可行**。本仓库已安装
   `dockview-core@8.4.0`，其 `dist/cjs/api/entryPoints.d.ts` 明确导出
   `createDockview(element, options): DockviewApi`；面板内容通过
   `options.createComponent({ id, name }) => IContentRenderer` 注入，
   `IContentRenderer` 只要求 `{ element: HTMLElement, init(params), dispose? }`。
   这正好是 Leptos `mount_to` 的落点。
3. **边界**：Rust 负责「打开哪些面板、当前章节、保存、业务数据、选区菜单 UI、
   面板内容」；JS 负责「ProseMirror 文档模型/命令/IME/撤销、dockview 的几何与拖拽」。
4. **推荐落法**：编辑器和停靠引擎打成一个独立 ESM bundle
   `apps/web-rs/dist/assets/nm-engine.js`，由一个几 KB 的 `nm-loader.js`
   在进入项目页时动态 `import()` 懒加载；Rust 通过 `wasm-bindgen` 调用
   `window.__nmEngine.editor.mount(...)` / `window.__nmEngine.dock.create(...)`。
   这样 landing / bookshelf 不加载 TipTap + dockview，也避免 import map 的 CSP 成本。
   若必须使用 `#[wasm_bindgen(module = "...")]` 静态导入，也可切到
   `module = "nm-engine"` + import map（见 §3.3、§5.4）。
5. **必须处理的三件事**：IME 组合态期间禁止 `setContent`/保存；内容回环用
   `setContent(..., false)` + `chapterId/epoch` 守卫；面板 `mount_to` 必须捕获
   外层 Leptos `Owner` 并保存 `UnmountHandle`，关闭时对称卸载。

---

## 1. 已核对的事实与现状

### 1.1 旧实现（只作为参考，不修改）

| 项 | 事实 | 位置 |
|---|---|---|
| TipTap 版本 | `@tiptap/core` / `react` / `starter-kit` 声明 `^2.11.0`，实际安装 `2.27.2` | `apps/web/package.json`、`node_modules/@tiptap/core/package.json` |
| TipTap 挂载 | `useEditor({...})` + `<EditorContent editor={editor}/>` | `apps/plugins/manual/workbench/web/editor/hooks/useEditorInstance.ts`、`editor/EditorPage.tsx` |
| 扩展清单 | StarterKit、Placeholder、CustomHighlight、AnnotationExtension、AnnotationBlockExtension、Underline、CharacterCount、LeadCharacterHighlight、JumpHighlightExtension、GhostTextExtension + 插件扩展 | `useEditorInstance.ts:207-242` |
| 字数口径 | `htmlToText(editor.getHTML()).length` | `useEditorInstance.ts:310`、`EditorPage.tsx:541` |
| 保存防抖 | 100ms 落 store；200ms 下发字数；页面隐藏时 keepalive PUT | `useEditorInstance.ts:146-185, 457-535` |
| 停靠库 | `dockview@8.4.0` + `dockview-react@8.4.0` | `apps/web/package.json` |
| 停靠形态 | 全部面板作为中心组标签堆叠；组头隐藏；文档标签栏自绘 | `components/shell/DockShell.tsx` |
| 面板打开状态 | `keys`（打开顺序）+ `activeKey` + `previewKey` + `baseOpen`；上限 5；LRU 淘汰 | `stores/panelOpenStore.ts` |
| 面板定义 | 13 个内置面板，按 `modes: ['manual']` 过滤 | `apps/plugins/manual/workbench/web/panels.tsx` |

### 1.2 新前端现状

- `apps/web-rs` 是 Leptos 0.8 CSR；`src/lib.rs` 只做 `mount_to_body(app::App)`。
- `src/pages/project.rs` 当前只有项目头 + 章节列表 + 「编辑器迁移中」占位。
- `Cargo.toml` 已启用 `wasm-bindgen = 0.2.130`、`wasm-bindgen-futures`、`js-sys`、
  `web-sys`（含 `Window/Document/Element/HtmlElement/Storage/...`）、`serde/serde_json`、
  `gloo-net`。**尚未启用** `DomRect`、`HtmlDivElement`、`Node` 等编辑器/布局桥接需要的
  feature。
- `apps/web-rs/build.mjs` 的流程是：`cargo build` → `fs.rmSync(dist)` →
  `wasm-bindgen --target web --out-dir dist/pkg` → 复制 `index.html` / 旧 CSS。
  **注意**：`fs.rmSync(dist)` 会清空 `dist`，因此 JS 引擎 bundle 必须放在这一步之后产
  出，或先输出到临时目录再复制（见 §5.2）。
- `apps/web-rs/index.html` 当前**没有 CSP meta**；`apps/server-rs` 用
  `tower_http::services::ServeDir` 托管 `WEB_DIST_PATH`，**没有设置 CSP 响应头**。
  加 CSP 时需同时考虑 wasm 编译与内联脚本（§5.5）。

### 1.3 本次验证过的引擎 API（写代码时可依赖）

- `dockview-core@8.4.0` 导出 `createDockview(element: HTMLElement, options: DockviewComponentOptions): DockviewApi`。
- `DockviewFrameworkOptions` 的关键字段：
  `createComponent: (options: { id: string; name: string }) => IContentRenderer`、
  `createTabComponent?`、`createWatermarkComponent?`、`defaultTabComponent?`。
- `IContentRenderer`：`{ readonly element: HTMLElement; init(params: GroupPanelPartInitParameters): void; dispose?(): void; onShow?(): void; onHide?(): void }`。
  `params` 含 `api: DockviewPanelApi`、`containerApi: DockviewApi`、自定义 `params`。
- `DockviewApi` 提供 `addPanel/removePanel/addGroup/addFloatingGroup/getPanel/panels/groups/activeGroup/fromJSON/toJSON/dispose`，
  事件 `onDidAddPanel/onDidRemovePanel/onDidActivePanelChange/onDidLayoutChange`（返回可 `dispose()` 的订阅对象）。
- TipTap `Editor` 提供 `getHTML()/getJSON()/getText()/commands.setContent(content, emitUpdate?, parseOptions?, options?)/commands.focus()/chain()/on()/off()/destroy()`。
- TipTap `setContent` 的实现是 `tr.replaceWith(0, doc.content.size, document)`（`node_modules/@tiptap/core/dist/index.js:2505`），
  即它是一次**普通文档替换事务**。切章后能否撤销回上一章，取决于 history 插件，
  必须在实现时实测（见 §7「撤销」）。

---

## 2. 总体架构与职责边界

```
┌──────────────────────────────────────────────────────────────┐
│ Rust / Leptos（apps/web-rs）                                  │
│  - 路由、页面、章节/项目状态（RwSignal）                      │
│  - API、保存防抖、本地缓存、字数显示                          │
│  - 面板注册表、openKeys/active/preview/LRU                    │
│  - 面板内容组件（Leptos view!）                               │
│  - 选区菜单 UI、批注/伏笔等业务数据                           │
└───────────────▲───────────────────────────┬──────────────────┘
                │ wasm-bindgen 调用          │ JS 回调（Closure）
                │ mount/getHTML/setContent   │ onUpdate/onSelection...
                │ createDock/addPanel...     │ onOpenChange/onLayout...
┌───────────────┴───────────────────────────▼──────────────────┐
│ JS 引擎 bundle（apps/web-rs/js/engine，esbuild 打包）          │
│  editor: @tiptap/core + @tiptap/pm + 自定义扩展                │
│  dock:   dockview-core（vanilla，无 React）                    │
│  util:   htmlToText / ensureHtmlContent / keepalive PUT        │
│  只做引擎与 DOM，不读业务 store、不直接调 API（keepalive 除外）│
└──────────────────────────────────────────────────────────────┘
```

### 2.1 职责表

| 能力 | 归属 | 说明 |
|---|---|---|
| 路由 / 页面 / 项目壳 | Rust | Leptos Router |
| 章节、项目、面板打开状态 | Rust | `RwSignal` + `Storage` |
| 保存 API / 防抖 / 本地缓存 | Rust | `gloo-net` + `web_sys::Storage` |
| 字数显示 / 元信息行 | Rust | JS 只回传 `textLength` |
| ProseMirror schema / 命令 / IME / 撤销栈 | JS | TipTap 内部 |
| HTML ↔ 文档模型 | JS | TipTap |
| 自定义扩展（批注 mark、批注块、高亮、ghost、跳转高亮） | JS | 纯 ProseMirror，无 React |
| 选区菜单 UI / 标注业务写入 | Rust | JS 只给 `from/to/text/rect` 和执行命令 |
| 面板内容组件 | Rust | `mount_to` 挂到 dockview 给的 `element` |
| 标签、splitter、悬浮窗、拖拽、布局几何 | JS | dockview-core |
| 布局 JSON 的持久化与策略 | Rust | JS 产 `api.toJSON()`，Rust 决定存/恢复/校验 |
| 标签栏视觉（图标/关闭按钮） | JS（阶段 1） | 引擎 chrome；后续可换成 Leptos tab renderer |

### 2.2 三条桥接纪律

1. **单一真源**：Rust 是业务状态真源；JS 引擎内部状态（文档、history、dockview 几何）
   不复制到 Rust，只通过事件快照上报。
2. **禁止回环**：Rust → JS 的 `setContent` 一律 `emitUpdate=false`；JS → Rust 的
   `onUpdate` 带 `chapterId` 与单调递增 `revision`，Rust 丢弃过期/来源不匹配的更新。
3. **对称生命周期**：每个 JS 侧资源（Editor、DockviewApi、Closure、事件订阅、Leptos mount）
   都有且只有一个明确的所有者，销毁顺序固定（见 §6.4）。

---

## 3. 编辑器桥接

### 3.1 TipTap 无 React 挂载

新建 `apps/web-rs/js/engine/editor/bridge.ts`（或 `.js`，建议 TS 以获得扩展类型）：

```ts
import { Editor } from '@tiptap/core';
import StarterKit from '@tiptap/starter-kit';
import Placeholder from '@tiptap/extension-placeholder';
import Underline from '@tiptap/extension-underline';
import CharacterCount from '@tiptap/extension-character-count';
import { CustomHighlight } from './extensions/CustomHighlight';
import { AnnotationExtension } from './extensions/AnnotationExtension';
import { AnnotationBlockExtension } from './extensions/AnnotationBlockExtension';
import { LeadCharacterHighlight } from './extensions/LeadCharacterHighlight';
import { JumpHighlightExtension } from './extensions/JumpHighlightExtension';
import { GhostTextExtension } from './extensions/GhostTextExtension';
import { ensureHtmlContent, htmlToText } from '../shared/content';

export interface EditorMountOptions {
  chapterId: string;
  content: string;
  editable?: boolean;
  placeholder?: { heading?: string; body?: string };
  /** 启用的插件编辑器扩展 key（阶段 1 为空；见 §3.2） */
  extensionKeys?: string[];
  leadCharacterNames?: string[];
  /** onUpdate 的 JS 侧防抖，默认 120ms */
  updateDebounceMs?: number;
  onUpdate?: (payload: EditorUpdatePayload) => void;
  onSelectionChange?: (payload: EditorSelectionPayload) => void;
  onCompositionChange?: (composing: boolean) => void;
  onFocus?: () => void;
  onBlur?: () => void;
  onError?: (message: string) => void;
}
```

`new Editor` 的关键选项：

```ts
const editor = new Editor({
  element: container,                 // 普通 HTMLDivElement
  extensions: [
    StarterKit.configure({
      heading: { levels: [1, 2, 3] },
      codeBlock: { HTMLAttributes: { class: 'code-block' } },
      horizontalRule: false,          // 与旧版一致：禁用 <hr>
    }),
    Placeholder.configure({
      placeholder: ({ node }) =>
        node.type.name === 'heading'
          ? (options.placeholder?.heading ?? '章节标题...')
          : (options.placeholder?.body ?? '开始写作...'),
    }),
    CustomHighlight.configure({ multicolor: true }),
    AnnotationExtension,
    AnnotationBlockExtension,
    Underline,
    CharacterCount,
    LeadCharacterHighlight.configure({ names: options.leadCharacterNames ?? [] }),
    JumpHighlightExtension,
    GhostTextExtension,
  ],
  content: ensureHtmlContent(options.content ?? ''),
  editable: options.editable ?? true,
  injectCSS: false,                   // 改为打包 CSS，见 §5.5
  editorProps: { attributes: { class: 'ProseMirror' } },
});
```

**扩展来源**：

- 内置扩展全部随引擎 bundle 打包；源码从
  `apps/plugins/manual/workbench/web/editor/extensions/*` **复制并去掉 React 依赖**。
  这些扩展本身只依赖 `@tiptap/core` 与 `@tiptap/pm`，没有 React import，可直接复用。
- `AnnotationBlockExtension` 的 NodeView（`AnnotationBlockView.ts`）如果含 React，
  必须改写为纯 DOM 版；阶段 1 可以先不启用「批注块」，只启用 mark 版批注。
- 插件编辑器扩展：在 `apps/web-rs/js/engine/editor/extensionRegistry.ts` 维护
  `Map<string, () => AnyExtension>`，Rust 用 `extensionKeys` 选择启用项。
  这样 Rust 不需要知道扩展的构造细节，也不把 React 插件代码带进来。
  **阶段 1 只支持内置 key**；第三方运行时插件无法把 JS 扩展编译进 WASM，
  留到 F8 的 iframe/postMessage 方案（见 §7.8）。

**DOM 结构建议**（与旧版视觉对齐）：

```html
<div class="nm-editor-host">        <!-- 滚动容器，Rust 控制布局 -->
  <div class="nm-editor-surface">   <!-- 引擎挂载点，由 bridge 创建 -->
    <div class="ProseMirror"></div>
  </div>
</div>
```

### 3.2 JS 侧接口（具体函数名与参数）

文件：`apps/web-rs/js/engine/editor/bridge.ts`

```ts
export interface EditorUpdatePayload {
  chapterId: string;
  html: string;
  /** 与旧版一致：htmlToText(html).length */
  textLength: number;
  composing: boolean;
  /** 每次 onChange 单调递增，Rust 用它丢弃过期更新 */
  revision: number;
}

export interface EditorSelectionPayload {
  chapterId: string;
  /** ProseMirror 文档位置，不是字符串下标 */
  from: number;
  to: number;
  empty: boolean;
  text: string;
  /** 视口坐标；collapsed 或不可测量时为 null */
  rect: {
    left: number; top: number; right: number;
    bottom: number; width: number; height: number;
  } | null;
}

/**
 * 最小挂载入口。
 *
 * ⚠️ 若 Rust 侧使用 `#[wasm_bindgen(module = "nm-engine")] extern { pub type EditorHandle; }`，
 * 引擎 bundle 必须 `export class EditorHandle`，并让 mountEditor 返回它的实例。
 * 否则 wasm-bindgen 生成的 ESM 会 `import { EditorHandle } from "nm-engine"`，
 * 命名导出不存在会在模块链接期直接失败（不是运行时才报）。
 */
export function mountEditor(
  container: HTMLElement,
  options: EditorMountOptions,
): EditorHandle;

/** 内容归一化：纯文本 → 段落 HTML；已是 HTML 原样返回 */
export function normalizeContent(raw: string): string;

/** 旧版字数口径 */
export function htmlToTextLength(html: string): number;

export interface EditorHandle {
  readonly chapterId: string;

  // ---- 最小接口（任务要求） ----
  getHTML(): string;
  setContent(html: string, emitUpdate?: boolean): void;   // 默认 false
  focus(): void;
  onChange(cb: (payload: EditorUpdatePayload) => void): () => void;
  destroy(): void;

  // ---- 同步 / 状态 ----
  getJSON(): unknown;
  getText(): string;
  setEditable(editable: boolean): void;
  isEditable(): boolean;
  isComposing(): boolean;
  getWordCount(): number;          // htmlToText(getHTML()).length
  getCharacterCount(): number;     // CharacterCount.storage.characters()

  // ---- 选区 / 动作（Rust 选区菜单使用） ----
  getSelection(): EditorSelectionPayload;
  setSelection(from: number, to: number): void;
  insertText(text: string): boolean;
  replaceSelection(text: string): boolean;
  toggleHighlight(color: string): boolean;
  insertAnnotationBlock(options?: {
    kind?: string;
    state?: 'open' | 'resolved';
    text?: string;
  }): boolean;

  // ---- 引擎特性 ----
  setLeadCharacterNames(names: string[]): void;
  setJumpHighlight(ranges: Array<{ from: number; to: number }> | null): void;
  setGhostText(payload: { pos: number; text: string } | null): void;
  scrollToPosition(pos: number): void;
  scrollToTop(): void;
  undo(): boolean;
  redo(): boolean;
  canUndo(): boolean;
  canRedo(): boolean;

  /** 立即把防抖中的 onUpdate 发出去（失焦/切章/卸载前用） */
  flush(): void;
}
```

实现要点（可直接照写）：

```ts
export function mountEditor(container, options) {
  let composing = false;
  let revision = 0;
  let timer: number | undefined;
  let pending = false;

  const emitUpdate = (editor: Editor) => {
    if (timer) { clearTimeout(timer); timer = undefined; }
    if (!pending) return;
    pending = false;
    const html = editor.getHTML();
    options.onUpdate?.({
      chapterId: options.chapterId,
      html,
      textLength: htmlToText(html).length,
      composing,
      revision: ++revision,
    });
  };

  const schedule = (editor: Editor) => {
    pending = true;
    if (timer) clearTimeout(timer);
    timer = window.setTimeout(() => emitUpdate(editor), options.updateDebounceMs ?? 120);
  };

  const editor = new Editor({
    /* ...§3.1 的配置... */
    onUpdate: ({ editor }) => schedule(editor),
    onSelectionUpdate: ({ editor }) => {
      options.onSelectionChange?.(readSelection(editor, options.chapterId));
    },
    onFocus: () => options.onFocus?.(),
    onBlur: () => {
      emitUpdate(editor);              // 失焦强制落一次
      options.onBlur?.();
    },
  });

  // IME：组合态期间 Rust 不得 setContent / 保存
  const onCompositionStart = () => { composing = true; options.onCompositionChange?.(true); };
  const onCompositionEnd = () => {
    composing = false;
    options.onCompositionChange?.(false);
    schedule(editor);                  // 组合结束补一次更新
  };
  container.addEventListener('compositionstart', onCompositionStart);
  container.addEventListener('compositionend', onCompositionEnd);

  const handle = {
    chapterId: options.chapterId,
    getHTML: () => editor.getHTML(),
    setContent: (html, emitUpdate = false) => {
      if (composing) return;           // 组合态禁止替换文档
      const next = ensureHtmlContent(html ?? '');
      if (editor.getHTML() === next) return;   // 避免无意义事务
      editor.commands.setContent(next, emitUpdate);
    },
    focus: () => editor.commands.focus(),
    onChange: (cb) => {
      const handler = ({ editor }: { editor: Editor }) => {
        // 复用统一 emit；onChange 注册的是即时回调，不加防抖
        cb({
          chapterId: options.chapterId,
          html: editor.getHTML(),
          textLength: htmlToText(editor.getHTML()).length,
          composing,
          revision: ++revision,
        });
      };
      editor.on('update', handler);
      return () => editor.off('update', handler);
    },
    /* 其余方法映射到 editor.commands / editor.storage */
    flush: () => emitUpdate(editor),
    destroy: () => {
      if (timer) clearTimeout(timer);
      container.removeEventListener('compositionstart', onCompositionStart);
      container.removeEventListener('compositionend', onCompositionEnd);
      editor.destroy();
    },
  };
  return handle;
}
```

> `onChange` 与 mount options 里的 `onUpdate` 二者选一即可。建议 Rust 只使用
> mount options 的 `onUpdate`（带防抖），`onChange` 作为任务要求的最小接口保留。

### 3.3 Rust 侧 wasm-bindgen 声明

#### 方案 A（推荐生产使用）：懒加载 + window 命名空间

`apps/web-rs/js/loader.js`（无依赖，普通 script，几 KB）：

```js
(function () {
  let loading;
  window.__nmEngine = {
    load() {
      if (!loading) {
        loading = import('/assets/nm-engine.js').then((m) => {
          window.__nmEngine.editor = { mount: m.mountEditor };
          window.__nmEngine.dock = { create: m.createDock };
          window.__nmEngine.util = m.util;
          return window.__nmEngine;
        });
      }
      return loading;
    },
  };
})();
```

`index.html` 在 wasm 之前同步加载 loader：

```html
<script src="/assets/nm-loader.js"></script>
<script type="module">
  import init from './pkg/novel_web_rs.js';
  init().catch((err) => {
    console.error('WASM 初始化失败', err);
    document.getElementById('root').textContent = '应用加载失败：' + err;
  });
</script>
```

Rust（`apps/web-rs/src/engine/editor.rs`）：

```rust
use wasm_bindgen::prelude::*;
use web_sys::HtmlElement;

#[wasm_bindgen(js_namespace = ["window", "__nmEngine", "editor"])]
extern "C" {
    #[wasm_bindgen(js_name = mount)]
    fn js_mount_editor(container: &HtmlElement, options: JsValue) -> EditorHandle;

    pub type EditorHandle;

    #[wasm_bindgen(method, js_name = getHTML)]
    fn js_get_html(this: &EditorHandle) -> String;

    #[wasm_bindgen(method, js_name = setContent)]
    fn js_set_content(this: &EditorHandle, html: &str, emit_update: bool);

    #[wasm_bindgen(method, js_name = focus)]
    fn js_focus(this: &EditorHandle);

    #[wasm_bindgen(method, js_name = onChange)]
    fn js_on_change(this: &EditorHandle, cb: &js_sys::Function) -> js_sys::Function;

    #[wasm_bindgen(method, js_name = destroy)]
    fn js_destroy(this: &EditorHandle);
}
```

Rust 调用前先 await loader：

```rust
#[wasm_bindgen(js_namespace = ["window", "__nmEngine"])]
extern "C" {
    fn load() -> js_sys::Promise;
}

async fn ensure_engine() -> Result<(), JsValue> {
    use std::cell::Cell;
    thread_local! { static LOADED: Cell<bool> = const { Cell::new(false) }; }
    if LOADED.with(|c| c.get()) { return Ok(()); }
    wasm_bindgen_futures::JsFuture::from(load()).await?;
    LOADED.with(|c| c.set(true));
    Ok(())
}
```

#### 方案 B（任务要求的 `module =` 静态导入）

```rust
#[wasm_bindgen(module = "nm-engine")]
extern "C" {
    #[wasm_bindgen(js_name = mountEditor)]
    fn mount(container: &HtmlElement, options: JsValue) -> EditorHandle;

    pub type EditorHandle;

    #[wasm_bindgen(method, js_name = getHTML)]
    fn get_html(this: &EditorHandle) -> String;

    #[wasm_bindgen(method, js_name = setContent)]
    fn set_content(this: &EditorHandle, html: &str, emit_update: bool);

    #[wasm_bindgen(method, js_name = focus)]
    fn focus(this: &EditorHandle);

    #[wasm_bindgen(method, js_name = onChange)]
    fn on_change(this: &EditorHandle, cb: &js_sys::Function) -> js_sys::Function;

    #[wasm_bindgen(method, js_name = destroy)]
    fn destroy(this: &EditorHandle);

    // 扩展接口按同一模式追加
    #[wasm_bindgen(method, js_name = getWordCount)]
    fn get_word_count(this: &EditorHandle) -> u32;
}
```

`module = "nm-engine"` 在 `--target web` 下会在生成的 `pkg/novel_web_rs.js` 里留下
`import ... from "nm-engine"`，因此 `index.html` 需要 import map：

```html
<script type="importmap">
  { "imports": { "nm-engine": "/assets/nm-engine.js" } }
</script>
```

**成本**：import map 必须是内联 script，CSP 需要 `'unsafe-inline'` 或 hash；并且
`module` 是静态导入，引擎会在所有路由（含 landing/bookshelf）加载。若接受这两点，
方案 B 的 Rust 代码最简单。

#### 方案 C（不推荐）：`module = "/assets/nm-engine.js"` 本地 snippet

wasm-bindgen 会把以 `/` 开头的 module 当作 crate 根下的本地文件，在编译期读取，
`--target web` 时原样写入 `dist/pkg/snippets/<crate>/...`，生成物用相对路径 import。
已核对 `wasm-bindgen-cli-support-0.2.130` 源码：本地模块内容**不会被打包**，只原样复制。
因此它要求：
- 引擎 bundle 在 `cargo build` 之前就存在（build 顺序耦合）；
- bundle 必须是**自包含 ESM**，不能残留 `@tiptap/*` / `dockview-core` 的裸 import。
成本高于方案 A/B，不建议。

### 3.4 内容同步、防抖保存、字数统计

#### 数据流

```
Rust current_chapter signal 变化
  → flush 旧章节（若有 pending）
  → editor.setContent(new_html, false)
  → editor.scrollToTop()
  → live_word_count = 新章节 wordCount
  → chapter_epoch += 1

用户输入
  → Tiptap update
  → JS 120ms trailing 防抖
  → onUpdate({ chapterId, html, textLength, composing, revision })
  → Rust：
      if composing == true        → 只记录 pending，不保存
      if chapterId != current     → 丢弃
      if revision <= last_seen    → 丢弃
      live_word_count = textLength（立即更新 UI）
      更新章节草稿信号
      400ms trailing 防抖保存
  → 保存触发时再次校验 chapterId/epoch
  → PUT /api/chapters/:id { content, wordCount, updatedAt }
```

#### 保存策略

- **保存防抖**：400ms（旧版是 100ms 落 store + 后端由别的机制同步；新架构 Rust 直接
  保存，400ms 在中文输入下手感更稳）。用户连续输入时不会每个字都发请求。
- **切章**：切章前同步 `editor.flush()`，如果还有未落盘内容，立即发一次保存（或至少写
  本地缓存），再 `setContent`。缓冲必须记录所属 `chapterId`，不能在切章后写到新章
  （旧版 `pendingChapterIdRef` 解决的正是这个问题）。
- **失焦**：`onBlur` 时 `flush()` + 取消保存防抖、立即保存。
- **页面隐藏/卸载**：Rust 监听 `visibilitychange`（hidden）与 `pagehide`：
  1. `editor.flush()`；
  2. 同步写 `localStorage` 本地缓存；
  3. 调用 JS 工具 `flushPutKeepalive(url, headers, body)` 发 keepalive PUT。
  `gloo-net 0.6` 未暴露 keepalive（已核对源码），所以这一步必须走 JS 原生 `fetch`。
  body 超过 60000 字节时跳过（旧版实测 64KB 限制，超过会被浏览器静默丢弃），只依赖
  本地缓存恢复。
- **本地缓存**：Rust 用 `web_sys::Storage`，键
  `novelmuse.chapter.cache.<chapterId>`，值
  `{ content, wordCount, updatedAt }`。加载章节时若缓存 `updatedAt >= 后端 updatedAt`，
  优先用缓存。与旧版 `chapterLocalCache` 同语义。
- **快照**：旧版每 30 次落盘 / 5 分钟 / 200 字触发自动快照。建议阶段 2 再由 Rust 实现，
  不影响桥接接口。

#### 字数统计

- 必须继续使用 `htmlToText(html).length`，不要用 `editor.getText().length` 或
  `CharacterCount.characters()` 直接替代，否则与历史章节的 `wordCount` 口径不一致。
- `textLength` 在 JS 的 **防抖 emit 时**计算一次，而不是每个按键都算。
  旧版每个 `update` 都 `getHTML()+htmlToText`，长章节下是 O(n) 主线程开销；
  新桥接把它降到 120ms 一次。
- `CharacterCount` 仍挂载，用于将来做限额/统计，但 Rust 显示的字数使用 `textLength`。

### 3.5 选区动作

Rust 选区菜单需要的数据全部来自 `EditorSelectionPayload`：

- `from/to` 是 **ProseMirror 文档位置**，不是字符串下标。旧版批注
  `startOffset/endOffset` 直接存的就是这个位置，保持同口径。
- `rect` 是 `window.getSelection().getRangeAt(0).getBoundingClientRect()` 的视口坐标。
- Rust 用固定定位（`position: fixed`）渲染菜单，并进行视口夹紧；菜单必须放在
  App 根节点，**不能**放进 dockview 的 `overflow: hidden` 容器（否则会被裁掉，
  旧版 `SelectionMenu` 为此使用 `createPortal` 到 `document.body`）。
- 编辑器滚动时关闭菜单：JS 在编辑器滚动容器上监听 `scroll`，通过
  `onSelectionChange({ ..., rect: null })` 或单独的 `onScroll` 回调通知 Rust；
  Rust 收到后关闭菜单。旧版是「滚动即收起」。

菜单动作对应的桥接方法：

| 动作 | Rust 调用 |
|---|---|
| 标注为角色/物品/地点/事件/关系 | `toggleHighlight(color)` |
| 创建伏笔 | 写业务数据后 `toggleHighlight('rgba(245, 158, 11, 0.12)')` |
| 插入批注块 | `insertAnnotationBlock({ kind, state, text })` |
| 复制 | Rust 用 `navigator.clipboard.writeText(text)`（或 JS `copyText`） |
| 插件选区动作 | 阶段 1 只保留固定命令白名单；任意插件回调留到 F8 |

### 3.6 IME、撤销、焦点规则

- **IME**：JS 在挂载容器上监听 `compositionstart/compositionend`，维护 `composing`；
  `onUpdate.composing` 透传给 Rust。Rust 在 `composing == true` 时：
  - 不调用 `setContent`；
  - 不触发保存（只更新内存草稿/字数）；
  - `compositionend` 后由 JS 补一次 update，Rust 再走正常保存。
  `setContent` 内部也检查 `composing`，双保险。
- **撤销**：history 在 ProseMirror 内，Rust 不接管 Ctrl+Z。`undo/redo/canUndo/canRedo`
  作为可选命令暴露给 Rust 工具栏。切章用 `setContent` 是否会污染撤销栈，必须在实现
  时实测；若出现「切章后撤销回到上一章」，优先方案是切章时销毁并重建 Editor
  （`destroy()` + `mountEditor()`，先 flush），而不是尝试操纵 history 内部状态。
- **焦点**：编辑器挂载后不自动 focus；由 Rust 在进入项目/切章后显式 `focus()`。
  切换 dock 标签时，只有回到编辑区面板且用户之前确实在编辑时才恢复焦点，避免抢走
  对话框/菜单的焦点。JS `onFocus/onBlur` 上报给 Rust 维护 `editor_focused` 标志。

---

## 4. 停靠布局桥接

### 4.1 dockview-core 可行性结论

**可行，推荐使用**。理由（均可从已安装类型/源码核对）：

- `dockview-core@8.4.0` 是 zero-dependency vanilla 库，不依赖 React。
- `createDockview(element, options)` 直接返回 `DockviewApi`。
- 面板内容通过 `createComponent` 返回 `IContentRenderer`，其 `element` 是普通
  `HTMLElement`，`init(params)` 时把 `element` 交给 Leptos `mount_to` 即可。
- 标签、拖拽、splitter、floating group、`toJSON/fromJSON` 都能用。
- 旧版 `DockShell.tsx` 中关于 8.4.0 的实测结论（panel 级 `moveTo` 不建组、
  需要 `addGroup` + `moveTo({group})`、组头 `hidden` 需 `relayout()`）可以直接沿用，
  但新实现只使用公开 API，不碰 `group.model.header` 等内部字段（见 §4.4）。

### 4.2 JS 侧接口

文件：`apps/web-rs/js/engine/dock/bridge.ts`

```ts
export interface DockPanelSpec {
  /** 稳定实例 id，建议 `panel:<key>`；editor 根面板用 `panel:doc-chapter` */
  id: string;
  /** 业务 key，如 chapters / ai-chat / outline */
  key: string;
  title: string;
  /** 简单图标：内联 SVG 字符串或 CSS class；阶段 1 可为空 */
  icon?: string;
  /** 组件名，统一为 'nm-leptos-panel' */
  component?: string;
  params?: Record<string, unknown>;
  inactive?: boolean;
  renderer?: 'always' | 'onlyWhenVisible';
  minimumWidth?: number;
  minimumHeight?: number;
  initialWidth?: number;
  initialHeight?: number;
  position?: {
    direction: 'left' | 'right' | 'above' | 'below' | 'within';
    referencePanel: string;
  };
}

export interface DockRenderRequest {
  panelId: string;
  panelKey: string;
  title: string;
  /** dockview 提供的挂载容器；Rust 往里 mount_to */
  container: HTMLElement;
  /** dockview 面板 API（Rust 只作为 opaque JsValue 持有） */
  api: unknown;
}

export interface DockMountOptions {
  panels: DockPanelSpec[];
  /** 上次会话的 api.toJSON()；null 表示新建 */
  layoutJson?: string | null;
  theme?: unknown;
  disableFloatingGroups?: boolean;
  floatingGroupDragHandle?: 'titlebar' | 'tabbar';
  defaultRenderer?: 'always' | 'onlyWhenVisible';

  /** 关键：Rust 在这里 mount Leptos 面板，返回 opaque mount id */
  onRenderPanel: (req: DockRenderRequest) => unknown;
  /** 面板关闭时调用，Rust drop UnmountHandle */
  onDisposePanel: (mountId: unknown) => void;

  onOpenChange?: (panelIds: string[]) => void;
  onActiveChange?: (panelId: string | null) => void;
  /** api.toJSON() 字符串，已防抖；Rust 决定是否持久化 */
  onLayoutChange?: (layoutJson: string) => void;
  onPanelVisibilityChange?: (panelId: string, visible: boolean) => void;
}

export interface DockHandle {
  addPanel(spec: DockPanelSpec): void;
  removePanel(panelId: string): void;
  activatePanel(panelId: string): void;
  focusGroupOf(panelId: string): void;
  setPanelVisible(panelId: string, visible: boolean): void;
  floatPanel(panelId: string, size?: { width: number; height: number }): void;
  dockPanel(panelId: string, slot: 'left' | 'right' | 'bottom'): void;
  splitPanel(panelId: string, side: 'left' | 'right' | 'bottom'): void;
  unsplitPanel(panelId: string): void;
  unsplitAll(): void;
  isSplit(): boolean;
  listPanels(): string[];
  getActivePanel(): string | null;
  toJSON(): string;
  fromJSON(layoutJson: string): void;
  relayout(): void;
  destroy(): void;
}

/**
 * 创建停靠引擎。
 *
 * 同 EditorHandle 的约束：`module` 导入方式下引擎必须 `export class DockHandle`，
 * 并让 createDock 返回实例。
 */
export function createDock(
  container: HTMLElement,
  options: DockMountOptions,
): DockHandle;
```

实现骨架：

```ts
export function createDock(container, options) {
  const mountIds = new Map<string, unknown>(); // panelId -> Rust mount id
  let layoutTimer: number | undefined;

  const api = createDockview(container, {
    className: 'nm-dockview',
    disableFloatingGroups: options.disableFloatingGroups ?? false,
    floatingGroupDragHandle: options.floatingGroupDragHandle ?? 'titlebar',
    defaultRenderer: options.defaultRenderer ?? 'always',
    theme: options.theme,

    createComponent: ({ id, name }) => {
      const element = document.createElement('div');
      element.className = 'nm-panel-root';
      element.style.width = '100%';
      element.style.height = '100%';
      element.style.minWidth = '0';
      element.style.minHeight = '0';
      element.style.overflow = 'hidden';

      let mountId: unknown = null;
      return {
        element,
        init(params) {
          const spec = params.params as { key?: string };
          mountId = options.onRenderPanel({
            panelId: id,
            panelKey: spec?.key ?? '',
            title: params.params?.title ?? '',
            container: element,
            api: params.api,
          });
          if (mountId !== null && mountId !== undefined) mountIds.set(id, mountId);
        },
        onShow() { /* 可选：通知 Rust 恢复轮询/动效 */ },
        onHide() { /* 可选：通知 Rust 暂停重任务 */ },
        dispose() {
          const mid = mountIds.get(id);
          mountIds.delete(id);
          if (mid !== undefined) options.onDisposePanel(mid);
          element.remove();
        },
      };
    },

    createTabComponent: ({ id, name }) => {
      // 阶段 1：JS 渲染标签 chrome（标题 + 关闭按钮）
      const element = document.createElement('div');
      element.className = 'nm-dock-tab';
      let titleEl: HTMLSpanElement;
      let closeEl: HTMLButtonElement;
      return {
        element,
        init(params) {
          const key = (params.params as { key?: string })?.key ?? '';
          titleEl = document.createElement('span');
          titleEl.className = 'nm-dock-tab-label';
          titleEl.textContent = String(params.api.title ?? key);
          closeEl = document.createElement('button');
          closeEl.className = 'nm-dock-tab-close';
          closeEl.type = 'button';
          closeEl.textContent = '×';
          closeEl.addEventListener('click', (e) => {
            e.stopPropagation();
            params.api.close();
          });
          element.append(titleEl, closeEl);
        },
        dispose() { element.remove(); },
      };
    },
  });

  // 事件 → Rust
  const disposables = [
    api.onDidAddPanel(() => options.onOpenChange?.(api.panels.map(p => p.id))),
    api.onDidRemovePanel(() => options.onOpenChange?.(api.panels.map(p => p.id))),
    api.onDidActivePanelChange((e) => options.onActiveChange?.(e.panel?.id ?? null)),
    api.onDidLayoutChange(() => {
      if (options.onLayoutChange) {
        clearTimeout(layoutTimer);
        layoutTimer = setTimeout(() => options.onLayoutChange!(JSON.stringify(api.toJSON())), 300);
      }
    }),
  ];

  // 恢复布局（必须在所有 panel renderer 可用之后）
  if (options.layoutJson) {
    try { api.fromJSON(JSON.parse(options.layoutJson), { reuseExistingPanels: false }); }
    catch (e) { console.warn('[dock] layout restore failed, fallback', e); }
  }

  return {
    addPanel(spec) {
      api.addPanel({
        id: spec.id,
        component: spec.component ?? 'nm-leptos-panel',
        title: spec.title,
        params: { ...(spec.params ?? {}), key: spec.key, title: spec.title },
        inactive: spec.inactive,
        renderer: spec.renderer,
        minimumWidth: spec.minimumWidth,
        minimumHeight: spec.minimumHeight,
        initialWidth: spec.initialWidth,
        initialHeight: spec.initialHeight,
        position: spec.position,
      });
    },
    removePanel(id) { const p = api.getPanel(id); if (p) api.removePanel(p); },
    activatePanel(id) { api.getPanel(id)?.api.setActive(); },
    focusGroupOf(id) { api.getPanel(id)?.api.group?.api.setActive(); },
    setPanelVisible(id, visible) {
      const p = api.getPanel(id) as any;
      // dockview 8.4.0 的类型故意 Omit 了 setVisible，但运行时存在；
      // 旧版 DockShell.tsx 已实测可用。阶段 1 尽量不用，见 §4.4。
      if (p && typeof p.api.setVisible === 'function') p.api.setVisible(visible);
    },
    floatPanel(id, size) {
      const p = api.getPanel(id);
      if (p) api.addFloatingGroup(p, size);
    },
    dockPanel(id, slot) { /* addGroup + moveTo，见下方 splitPanelToSide */ },
    splitPanel(id, side) { splitPanelToSide(api, api.getPanel(id), side); },
    unsplitPanel(id) { /* 移回包含 editor 根面板的组 */ },
    unsplitAll() { /* 所有组面板移回根组 */ },
    isSplit() { return api.groups.length > 1; },
    listPanels() { return api.panels.map(p => p.id); },
    getActivePanel() { return api.activePanel?.id ?? null; },
    toJSON() { return JSON.stringify(api.toJSON()); },
    fromJSON(json) { api.fromJSON(JSON.parse(json), { reuseExistingPanels: false }); },
    relayout() { api.layout(container.clientWidth, container.clientHeight); },
    destroy() {
      if (layoutTimer) clearTimeout(layoutTimer);
      disposables.forEach(d => d.dispose());
      for (const mid of mountIds.values()) options.onDisposePanel(mid);
      mountIds.clear();
      api.dispose();
    },
  };
}

/** 与旧版 DockShell.tsx 相同的 8.4.0 配方 */
function splitPanelToSide(api, panel, side) {
  if (!panel) return;
  const source = panel.api.group;
  if (!source) return;
  const reference =
    api.groups.find(g => g.panels.some(p => p.id === 'panel:doc-chapter')) ?? source;
  const newGroup = api.addGroup({
    direction: side === 'bottom' ? 'below' : side,
    referenceGroup: reference,
  });
  panel.api.moveTo({ group: newGroup, position: 'center' });
}
```

### 4.3 把 Leptos 组件挂载到 panel element

这是整个方案最关键的 Rust 部分。

```rust
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

thread_local! {
    static PANEL_MOUNTS: RefCell<HashMap<u32, Box<dyn FnOnce()>>> =
        RefCell::new(HashMap::new());
    static NEXT_MOUNT_ID: RefCell<u32> = const { RefCell::new(1) };
}

/// 在指定 DOM 上挂一个 Leptos 子树；返回可对称卸载的 id。
fn mount_panel_view<F, N>(owner: Owner, parent: HtmlElement, f: F) -> u32
where
    F: FnOnce() -> N + 'static,
    N: IntoView + 'static,
{
    let handle = owner.with(move || leptos::mount::mount_to(parent, f));
    let id = NEXT_MOUNT_ID.with(|n| {
        let mut n = n.borrow_mut();
        let id = *n;
        *n += 1;
        id
    });
    PANEL_MOUNTS.with(|m| {
        m.borrow_mut().insert(id, Box::new(move || drop(handle)));
    });
    id
}

fn unmount_panel_view(id: u32) {
    if let Some(cleanup) = PANEL_MOUNTS.with(|m| m.borrow_mut().remove(&id)) {
        cleanup(); // drop UnmountHandle → 清理 reactive owner 与 DOM
    }
}
```

> **为什么必须捕获 `Owner`**：dockview 在 JS 事件里回调 Rust，此时没有 Leptos 的
> “current owner”。`mount_to` 内部会 `Owner::new()`（它是当前 owner 的子节点），
> 所以必须先把外层 `Owner::current()` 捕获到闭包里，再用
> `owner.with(|| mount_to(...))` 调用。否则 mount 出来的组件拿不到父级 context，
> `provide_context` 之类的状态会缺失。
>
> 已核对 `leptos-0.8.23/src/mount.rs:175-195`：`mount_to` 确实新建 owner 并返回
> `UnmountHandle`，drop 时清理。不要对动态面板调用 `.forget()`。

面板组件分发：

```rust
#[derive(Clone)]
pub struct PanelCtx {
    pub project_id: RwSignal<Option<String>>,
    pub current_chapter_id: RwSignal<Option<String>>,
    pub chapters: RwSignal<Vec<crate::models::Chapter>>,
    pub editor_handle: RwSignal<Option<EditorHandle>>,
    // 需要什么信号就放什么；RwSignal 是 Copy，面板各自持有即可
}

#[component]
fn PanelHost(ctx: PanelCtx, panel_key: String) -> impl IntoView {
    match panel_key.as_str() {
        "chapters" => view! { <ChaptersPanel ctx=ctx/> }.into_any(),
        "ai-chat" => view! { <AiChatPanel ctx=ctx/> }.into_any(),
        "doc:chapter" => view! { <EditorPanel ctx=ctx/> }.into_any(),
        _ => view! { <UnknownPanel key=panel_key/> }.into_any(),
    }
}
```

Rust 传给 JS 的回调：

```rust
fn make_render_panel(
    owner: Owner,
    ctx: PanelCtx,
) -> Closure<dyn FnMut(JsValue) -> JsValue> {
    Closure::new(move |req: JsValue| -> JsValue {
        let req: RenderPanelRequest = serde_wasm_bindgen::from_value(req)
            .expect("invalid render request");
        let container: HtmlElement = req.container.unchecked_into();
        let key = req.panel_key.clone();
        let ctx = ctx.clone();
        let id = mount_panel_view(owner.clone(), container, move || {
            view! { <PanelHost ctx=ctx panel_key=key/> }
        });
        JsValue::from_f64(id as f64)
    })
}

fn make_dispose_panel() -> Closure<dyn FnMut(JsValue)> {
    Closure::new(move |id: JsValue| {
        if let Some(id) = id.as_f64() {
            unmount_panel_view(id as u32);
        }
    })
}
```

把回调塞进 options：

```rust
let opts = js_sys::Object::new();
js_sys::Reflect::set(&opts, &"panels".into(), &panels_js)?;
js_sys::Reflect::set(&opts, &"layoutJson".into(), &layout_js)?;
js_sys::Reflect::set(
    &opts,
    &"onRenderPanel".into(),
    render_closure.as_ref().unchecked_ref(),
)?;
js_sys::Reflect::set(
    &opts,
    &"onDisposePanel".into(),
    dispose_closure.as_ref().unchecked_ref(),
)?;
// onOpenChange / onActiveChange / onLayoutChange 同理
let dock = js_create_dock(&container, opts.into());
```

`Closure` 必须和 `DockHandle` 一起存进 Rust 的 `DockHost` 结构体，`Drop` 时先
`dock.destroy()` 再让 `Closure` 落地（见 §6.4）。

### 4.4 标签 / 分屏 / 悬浮 / 拖拽的边界

**支持（阶段 1）**

- 同组多标签、标签激活/关闭。
- 拖标签到组内 → 标签堆叠；拖到组边缘 → 新建 split group；
- splitter 拖拽调大小；
- 悬浮组（同一 document 内的绝对定位窗口），可拖回停靠；
- `api.toJSON()` / `fromJSON()` 持久化几何与分组。

**阶段 1 不做 / 明确排除**

- **跨窗口 popout**（`popoutUrl` + `window.open`）：CSP、桌面壳、焦点管理成本高，
  且 Tauri 下行为不同。保留接口，不启用。
- **auto-hide edge groups / pinned tabs / tab group chips / multi-row overflow /
  DnD compass**：这些是 dockview 8.4 的新模块能力，增加复杂度；先关。
- **自定义组头隐藏 + 自绘标签栏**：旧版为了「单列正页」把组头全部隐藏、自绘
  `.dock-docbar`。新实现阶段 1 使用 dockview 原生标签（`createTabComponent` 渲染
  标题 + 关闭按钮），分屏时每组自然有自己的标签行。等壳层稳定后，再评估是否恢复
  「自绘整宽标签条」。这是有意的行为差异，需在验收时确认。
- **`setVisible` 隐藏编辑器根标签**：`DockviewPanelApi` 类型故意省略了
  `setVisible`，旧版靠运行时断言使用。阶段 1 让编辑器根面板**不可关闭**、始终存在，
  避免依赖未类型化行为；`baseOpen` 的完整语义留到后续。

**renderer 模式**

- 编辑器根面板、AI 对话（流式）：`renderer: 'always'`，切标签不摘 DOM，保留
  history、滚动位置、进行中的流。
- 重画布面板（关系图/地图）：`renderer: 'onlyWhenVisible'`，隐藏时释放渲染压力。
- 注意：`onlyWhenVisible` 只是可能把 DOM 从文档流移除/重挂，不一定会 `dispose()`；
  Leptos 状态仍存活。若需要「隐藏即卸载」，由 Rust 在 `onHide` 回调里自行卸载。

**焦点**

- `onDidActivePanelChange` 只更新 Rust 的 active key；真正的焦点由面板内容自己决定。
- 编辑器面板被激活时，如果 `editor_focused` 为 true，Rust 调 `editor.focus()`；
  否则不抢焦点。
- 悬浮组/标签拖拽期间不要调用 `focus()`。

**尺寸**

- `minimumWidth/minimumHeight` 从面板定义传入；编辑器根面板 `minimum 320×200`。
- 初始布局延迟到容器有尺寸后再 `api.layout(w,h)`；dockview 自带 ResizeObserver，
  但 SSR/隐藏容器（display:none）下尺寸为 0，需要 `relayout()`。

### 4.5 Rust 侧布局/打开状态模型

Rust 是「打开哪些面板」和「布局持久化」的真源；dockview 是「几何与分组的执行器」。

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RendererMode { Always, OnlyWhenVisible }

#[derive(Clone, PartialEq)]
pub struct PanelDef {
    pub key: &'static str,
    pub title: &'static str,
    pub icon_svg: Option<&'static str>,
    pub section: &'static str,
    pub default_open: bool,
    pub closable: bool,
    pub floatable: bool,
    pub renderer: RendererMode,
    pub min_size: (u32, u32),
    pub default_size: Option<(u32, u32)>,
    pub center: bool,
}

pub struct DockState {
    /// 打开顺序；不含编辑器根面板
    pub open_keys: Vec<String>,
    pub active_key: Option<String>,
    /// 单一预览槽（VS Code 语义）；阶段 1 可先不做
    pub preview_key: Option<String>,
    pub base_open: bool,
    /// dockview 的 SerializedDockview JSON 字符串
    pub layout_json: Option<String>,
}
```

持久化键：`novelmuse.dock.v1`，值：

```json
{
  "version": 1,
  "openKeys": ["chapters", "ai-chat"],
  "baseOpen": true,
  "layout": { "grid": {}, "panels": {}, "floatingGroups": [] }
}
```

同步算法（与旧版 `panelOpenStore` + `DockShell` 对齐）：

1. **启动**：Rust 注册 `PanelDef` → 读 `Storage` → `createDock`（带 `layoutJson`）。
2. **Rust → JS（受控）**：`open_keys` 变化时，diff `dock.listPanels()`：
   - 关闭不在 `open_keys` 的面板；
   - 补开缺失的面板，一律 `inactive: true`（恢复/播种不应抢走编辑器焦点）；
   - 编辑器根面板恒存在。
3. **JS → Rust**：`onOpenChange(panelIds)` → 映射回业务 key，保持「旧顺序中仍存在的
   key 原位、新 key 追加到末尾」（旧版 `emitOpenChange` 的语义）。
4. **active**：`onActiveChange` 更新 `active_key`；不持久化焦点。
5. **layout**：`onLayoutChange` 已 300ms 防抖，Rust 再按需持久化；`toJSON()` 是
   dockview 的完整布局快照。
6. **上限/LRU/预览**：阶段 1 可先只实现 `MAX_OPEN_PANELS = 5` + 超限拒绝/提示；
   LRU 淘汰和 previewKey 是独立业务逻辑，建议在 `features/dock/state.rs` 里按旧版
   逐条移植并写单测（`ageRank`、`limitOpenKeys`、`seedUnconfirmed` 的异步注册竞态
   是旧版踩过的坑，不要简化掉）。

### 4.6 若 dockview-core 不可行的自研布局兜底

虽然结论是可行，但给出最小可替代模型，便于评估成本：

```rust
#[derive(Clone, Serialize, Deserialize)]
pub enum LayoutNode {
    Group(GroupNode),
    Split(SplitNode),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct GroupNode {
    pub id: String,
    pub panels: Vec<String>,        // 业务 key，顺序 = 标签顺序
    pub active: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SplitNode {
    pub id: String,
    pub axis: SplitAxis,            // Horizontal | Vertical
    pub ratio: f32,                 // 0.0..1.0
    pub first: Box<LayoutNode>,
    pub second: Box<LayoutNode>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FloatingNode {
    pub panel: String,
    pub x: f32, pub y: f32,
    pub width: f32, pub height: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DockLayout {
    pub version: u32,
    pub root: LayoutNode,
    pub floating: Vec<FloatingNode>,
}
```

最小交互范围：

- 标签：点击激活、关闭、组内拖拽重排；
- 拖到组边缘：把目标组替换为 `Split`，源面板移入新 `Group`；
- 拖到组中心：并入该组标签；
- splitter 拖拽更新 `ratio`（有最小尺寸夹紧）；
- 悬浮窗：标题栏拖动、八向/四角缩放；
- 持久化：整个 `DockLayout` JSON。

不做：跨窗口 popout、自动隐藏边缘组、拖拽动画与磁性吸附、复杂 DnD 指示器。
预估额外 1.5k–2.5k 行 Rust + CSS，且要自己处理键盘可达性、焦点、拖拽边界。
**因此优先 dockview-core，不推荐自研。**

---

## 5. 构建集成

### 5.1 目录建议

```
apps/web-rs/
├── js/                              # 新增：JS 引擎源码（不进 Rust 编译）
│   ├── loader.js                    # 懒加载入口（普通 script，无依赖）
│   └── engine/
│       ├── entry.ts                 # 导出 mountEditor/createDock/util + 挂 window
│       ├── shared/
│       │   ├── content.ts           # htmlToText / ensureHtmlContent
│       │   └── net.ts               # flushPutKeepalive / copyText
│       ├── editor/
│       │   ├── bridge.ts
│       │   └── extensions/
│       │       ├── CustomHighlight.ts
│       │       ├── AnnotationExtension.ts
│       │       ├── AnnotationBlockExtension.ts
│       │       ├── LeadCharacterHighlight.ts
│       │       ├── JumpHighlightExtension.ts
│       │       └── GhostTextExtension.ts
│       └── dock/
│           └── bridge.ts
├── styles/
│   ├── editor.css                   # .ProseMirror、editor card/scroll host
│   └── dock.css                     # dockview 主题变量、panel-root、tab
├── src/engine/                      # 新增：Rust 桥接层
│   ├── mod.rs
│   ├── editor.rs                    # EditorHandle / EditorHost / callbacks
│   ├── dock.rs                      # DockHandle / DockHost / callbacks
│   ├── panels.rs                    # PanelDef / PanelCtx / PanelHost
│   └── util.rs                      # Storage / debounce / viewport helpers
├── build-js.mjs                     # esbuild 构建
├── build.mjs                        # 调整顺序（见 §5.2）
└── index.html                       # 引入 nm-loader.js / nm-engine.css / CSP
```

Rust 侧功能目录（按现有约定）：

```
apps/web-rs/src/features/
├── chapters/
│   ├── mod.rs
│   ├── state.rs        # ChapterDraft、save debounce、local cache
│   └── panel.rs        # 编辑器面板 / 章节列表面板
└── dock/
    ├── mod.rs
    └── state.rs        # openKeys/active/preview/LRU/persistence
```

### 5.2 esbuild 构建脚本

`apps/web-rs/build-js.mjs`：

```js
import * as esbuild from 'esbuild';
import fs from 'node:fs';
import path from 'node:path';

const here = import.meta.dirname;
const outDir = path.join(here, 'dist', 'assets');
const production = process.env.NODE_ENV === 'production';

fs.mkdirSync(outDir, { recursive: true });

const result = await esbuild.build({
  entryPoints: [path.join(here, 'js', 'engine', 'entry.ts')],
  bundle: true,
  format: 'esm',
  platform: 'browser',
  target: ['es2020'],
  outfile: path.join(outDir, 'nm-engine.js'),
  metafile: true,
  minify: production,
  sourcemap: production ? false : 'inline',
  legalComments: 'none',
  define: {
    'process.env.NODE_ENV': JSON.stringify(production ? 'production' : 'development'),
  },
  loader: { '.css': 'css' },
});

fs.writeFileSync(
  path.join(here, 'dist', 'assets', 'nm-engine.meta.json'),
  JSON.stringify(result.metafile, null, 2),
);
```

- 在 `entry.ts` 里 `import '../../styles/editor.css'; import '../../styles/dock.css';`
  （或 `import 'dockview/dist/styles/dockview.css'`），esbuild 会产出相邻的
  `nm-engine.css`。
- `nm-loader.js` 是小文件，直接 `fs.copyFileSync` 到 `dist/assets/`。
- 依赖解析：`entry.ts` 位于 `apps/web-rs/js`，Node 解析会向上找到仓库根
  `node_modules`（本仓库已安装 `@tiptap/*` 与 `dockview-core`）。为避免隐式依赖，
  建议在根 `package.json` 或新建 `apps/web-rs/package.json` 里显式声明这几个包，
  并在 root scripts 加 `"web-rs:js": "node apps/web-rs/build-js.mjs"`。

**修正 `build.mjs` 的顺序**（当前会在 `wasm-bindgen` 前 `rmSync(dist)`）：

```js
// 1. cargo build
// 2. fs.rmSync(dist); mkdir dist/pkg
// 3. wasm-bindgen --target web --out-dir dist/pkg
// 4. node build-js.mjs            ← 必须在 rmSync 之后
// 5. 复制 index.html / 旧 CSS / fonts
```

或者让 `build-js.mjs` 输出到 `apps/web-rs/.build-js/`，由 `build.mjs` 在第 4 步复制。
推荐第一种，少一次复制。

### 5.3 Rust 如何引用

- Rust 不直接 `<script>` 引用引擎；只有 `index.html` 和 wasm 胶水层引用。
- 方案 A（推荐）：`index.html` 加载 `nm-loader.js`；Rust await `window.__nmEngine.load()`。
- 方案 B：`index.html` 放 import map，Rust 用 `module = "nm-engine"`。
- 资源路径固定为 `/assets/nm-engine.js`、`/assets/nm-engine.css`、
  `/assets/nm-loader.js`；Rust server 的 `ServeDir` 直接托管。
- 若后续加 hash 文件名，用 esbuild `metafile` 在 `build.mjs` 里重写 `index.html`
  的占位符（例如 `__NM_ENGINE_JS__`），不要手写两份。

### 5.4 `index.html` 具体改法

```html
<head>
  <!-- CSP 见 §5.5 -->
  <link rel="icon" type="image/svg+xml" href="/favicon.svg" />
  <link rel="stylesheet" href="/assets/vendor.css" />
  <link rel="stylesheet" href="/assets/app.css" />
  <link rel="stylesheet" href="/assets/landing.css" />
  <link rel="stylesheet" href="/assets/project.css" />
  <link rel="stylesheet" href="/assets/nm-engine.css" />
  <script src="/assets/theme-boot.js"></script> <!-- 从内联脚本移出 -->
</head>
<body>
  <div id="root">…</div>
  <script src="/assets/nm-loader.js"></script>
  <script type="module">
    import init from './pkg/novel_web_rs.js';
    init().catch((err) => {
      console.error('WASM 初始化失败', err);
      document.getElementById('root').textContent = '应用加载失败：' + err;
    });
  </script>
</body>
```

### 5.5 CSP 注意

当前 `apps/web-rs/index.html` 没有 CSP，`apps/server-rs` 也不发 CSP 头。加 CSP 后：

1. **WASM 编译**需要 `'wasm-unsafe-eval'`（现代 Chromium/Firefox 在启用 CSP 时要求，
   否则 `WebAssembly.instantiate` 被拦截）。这是最容易漏的一条。
2. **内联主题脚本**：现在 `index.html` 的 `localStorage` 主题引导是内联 script。
   若想要严格的 `script-src 'self'`，把它移到 `/assets/theme-boot.js`（普通 script）。
3. **import map**：方案 B 的 import map 是内联 script，需要 `'unsafe-inline'` 或 hash。
   方案 A 没有这个成本。
4. **Tiptap 注入 CSS**：`new Editor` 的 `injectCSS` 默认 `true` 会注入 `<style>`。
   本设计设 `injectCSS: false`，把 `.ProseMirror` 基础样式打进 `nm-engine.css`，
   减少对 `style-src 'unsafe-inline'` 的依赖。
5. **行内样式**：ProseMirror Decoration（`LeadCharacterHighlight`、`JumpHighlight`）
   会创建带 `style` 的元素；dockview 也会设置内联尺寸。阶段 1 保留
   `style-src 'self' 'unsafe-inline'`。后续可审计是否收紧到 `style-src-attr`。

推荐 meta（与旧 React CSP 对齐并补 wasm）：

```html
<meta http-equiv="Content-Security-Policy" content="
  default-src 'self';
  script-src 'self' 'wasm-unsafe-eval';
  style-src 'self' 'unsafe-inline';
  img-src 'self' data: blob:;
  font-src 'self' data:;
  connect-src 'self' http://localhost:* ws: wss:;
  object-src 'none';
  base-uri 'self';
  frame-src 'none';
" />
```

如果保留内联主题脚本，`script-src` 需要 `'unsafe-inline'`；更好的做法是移出。
Tauri 打包时把同一策略写进 `tauri.conf.json` 的 `app.security.csp`（不要依赖 meta）。

---

## 6. 分阶段落地与验收

### 6.1 编辑器

| 阶段 | 内容 | 验收 |
|---|---|---|
| E0 | 建 `js/engine` + esbuild；`mountEditor/getHTML/setContent/focus/onChange/destroy`；在 `/settings` 或临时页挂一个空编辑器 | 能输入、能取 HTML、能销毁不报错；刷新 3 次无残留 DOM |
| E1 | 章节内容注入/切章、字数、400ms 保存、本地缓存、页面隐藏 keepalive | 切章不串稿；关页 1 秒内重开内容不丢；字数与旧版同章一致 |
| E2 | 选区事件 + Rust 菜单；高亮/批注 mark；IME 守卫；undo/redo 暴露 | 中文输入法组合期间不跳字；选区菜单定位正确；滚动收起 |
| E3 | ghost text、跳转高亮、批注块、插件 extensionKeys | 与旧版视觉/行为对齐；异常扩展只跳过不拖垮编辑器 |

### 6.2 停靠布局

| 阶段 | 内容 | 验收 |
|---|---|---|
| D0 | dockview-core spike：静态 3 面板（editor/chapters/ai-chat）+ Leptos mount/unmount | 面板内容正常渲染；关闭面板不泄漏（mount 数 = unmount 数） |
| D1 | 面板注册表 + openKeys/active + 持久化；替换 `project.rs` 占位 | 刷新后打开集合/布局恢复；冷启动焦点在编辑器 |
| D2 | 分屏/悬浮/标签拖拽/尺寸夹紧；renderer 模式 | 拖拽/分屏/悬浮可用；编辑器 history 不丢 |
| D3 | 插件面板逐个迁移（F4–F8）；预览/ LRU / 快捷短语底部栏 | 与旧版关键流程一致 |

### 6.3 每个阶段的硬性检查

- `cargo check --target wasm32-unknown-unknown` 通过。
- 浏览器控制台无未捕获异常；`mount_panel_view` 与 `unmount_panel_view` 计数平衡。
- 退出项目页后：Editor 已 `destroy`、DockviewApi 已 `dispose`、所有 `Closure` 已 drop。
- 长章节（≥ 2 万字）连续输入 30 秒：无长时间主线程阻塞（`getHTML` 只在防抖 emit 时调用）。
- 中文/日文 IME 组合输入：不丢字、不重复、不跳光标。
- 刷新/关闭页面：未保存内容能从本地缓存恢复。

### 6.4 销毁顺序（固定）

```
项目页离开 / 切换到书架：
  1. editor.flush()
  2. 同步写 localStorage 本地缓存
  3. 取消 Rust 保存防抖（或立即保存）
  4. dock.destroy()
       ├─ 取消 onDid* 订阅
       ├─ 对每个 panel 调 onDisposePanel → drop UnmountHandle（Leptos 子树）
       └─ api.dispose()
  5. editor.destroy()
  6. 调用 onChange 返回的 unsubscribe（若有）
  7. drop 所有 Closure
  8. 清空 thread_local PANEL_MOUNTS
```

顺序不能反：先 `destroy` 引擎，再 drop `Closure`；否则 JS 可能在销毁过程中回调一个
已经失效的 wasm 闭包。

---

## 7. 风险与缓解

| # | 风险 | 表现 | 缓解 |
|---|---|---|---|
| 1 | **IME 组合态** | `setContent`/保存打断拼音，出现丢字、重复、光标跳 | JS 记录 `composing`；Rust 组合态只更新内存；`setContent` 内部再守卫；用中文/日文 IME 做专项测试 |
| 2 | **选区偏移** | 批注高亮错位 | `from/to` 统一使用 ProseMirror 文档位置，不混用字符串下标；保存/恢复用 mark 的 `data-annotation-id`；实现时用「段落中间/跨段/含实体」样例验证 |
| 3 | **撤销** | 切章后 Ctrl+Z 回到上一章 | 先用 `setContent(html,false)` 并实测 history 行为；若跨章可撤销，切章改为 `destroy`+`mount`（先 flush）。不要直接操作 ProseMirror history 内部状态 |
| 4 | **面板生命周期** | 面板关掉后定时器/订阅还在跑；重开出现两份 | `createComponent.dispose` ↔ `UnmountHandle` 一一对应；Rust 持有 mount id → cleanup 的 map；禁止 `forget()` |
| 5 | **内存泄漏** | 反复开关项目后内存单调上升 | Closure 与事件订阅必须有 Drop；dockview `onDid*` 返回的 disposable 要 `dispose()`；Editor 只 `destroy()` 一次；Leptos effect 用 `on_cleanup` |
| 6 | **内容回环** | 保存触发 `setContent`，又触发保存，输入卡顿 | `setContent(..., false)`；比较 HTML 相同则跳过；`chapterId + revision` 守卫 |
| 7 | **字数口径漂移** | 新旧 UI 同一章字数不同 | 继续用 `htmlToText(html).length`；对 `<p>/<br>/&nbsp;/&#39;` 等样例做对拍 |
| 8 | **布局恢复失败** | 旧布局引用了已删除的面板，`fromJSON` 抛错/白屏 | 布局 JSON 带 `version`；恢复前按 Rust `PanelDef` 白名单过滤 panel key；失败回退到「按 openKeys 新建」 |
| 9 | **dockview 版本差异** | `setVisible` 类型缺失、内部 API 变化 | 锁 `dockview-core@8.4.0`；只用一个 `dock/bridge.ts` 封装；`setVisible` 用能力检测并标注为未类型化行为 |
| 10 | **性能** | 每次按键全文序列化 | JS 120ms 防抖；`getHTML/htmlToText` 只在 emit 时做；选区变化不重算字数；长章节压测 |
| 11 | **CSP** | WASM 加载失败、Tiptap 样式丢失、import map 被拦 | 加 `'wasm-unsafe-eval'`；`injectCSS:false` 并打包 CSS；主题脚本外置；优先方案 A 避免 import map |
| 12 | **启动体积** | landing/bookshelf 也下载 TipTap + dockview | 方案 A 懒加载；必要时再拆 editor/dock 两个 chunk |
| 13 | **第三方插件** | 已落盘的 React 插件无法提供编辑器扩展/面板 | 阶段 1 只支持内置面板与内置扩展；第三方插件保留 iframe/postMessage 兼容层（F8），不在本次桥接范围 |
| 14 | **无障碍** | dockview 标签键盘导航、编辑器焦点顺序 | 使用 dockview 自带键盘导航；Leptos 面板保留语义标签；`aria-label` 由 Rust 提供 |

---

## 8. 明确保持 JS / 由 Rust 接管

### 8.1 保持 JS（引擎库内部）

- TipTap / ProseMirror：schema、文档模型、命令、输入规则、粘贴、IME、选区、
  history/undo、DOM 渲染、HTML 序列化。
- 自定义 ProseMirror 扩展：`AnnotationExtension`（mark）、`AnnotationBlockExtension`
  （node view，需去 React 化）、`CustomHighlight`、`LeadCharacterHighlight`、
  `JumpHighlightExtension`、`GhostTextExtension`。
- `CharacterCount` 的计数实现。
- dockview-core：标签、分组、splitter、拖拽、悬浮几何、`toJSON/fromJSON`、
  ResizeObserver、焦点与键盘导航（引擎自带部分）。
- 标签 chrome（阶段 1）：标题 + 关闭按钮的 DOM。
- `flushPutKeepalive`（浏览器卸载时唯一可靠的原生 fetch 入口）。

### 8.2 由 Rust 接管

- 路由、页面、项目壳、主题（除 dockview 的 `--dv-*` 映射 CSS）。
- 章节/项目/角色/伏笔/批注等业务状态与 API。
- 内容保存防抖、本地缓存、保存状态、字数显示。
- 选区菜单 UI、标注/伏笔动作、批注数据写入。
- 面板注册表、打开集合、active/preview、LRU、布局持久化策略。
- 所有面板内容组件（章节树、AI 对话、大纲、时间线、角色……）。
- 错误边界与降级 UI（Leptos `<ErrorBoundary>` / `PanelFallback`）。
- 快捷键中与业务相关的部分（保存、查找、切章）；编辑器内部快捷键留给 JS。

### 8.3 边界判定规则

- **问「这是文档模型的一部分吗？」** 是 → JS；否 → Rust。
- **问「这是业务数据吗？」** 是 → Rust；否（几何、选区、history）→ JS。
- **问「这个 UI 需要访问业务 store 吗？」** 是 → Rust 组件；否则可以作为引擎 chrome。
- JS 不得 import 任何 `@novel-plugins/*`、不得读 zustand、不得调 `/api/*`
  （唯一例外是卸载时的 keepalive 工具函数，参数由 Rust 传入）。

---

## 9. 文件清单（落地时按此创建/修改）

**新增（JS）**

- `apps/web-rs/js/loader.js`
- `apps/web-rs/js/engine/entry.ts`
- `apps/web-rs/js/engine/shared/content.ts`
- `apps/web-rs/js/engine/shared/net.ts`
- `apps/web-rs/js/engine/editor/bridge.ts`
- `apps/web-rs/js/engine/editor/extensionRegistry.ts`
- `apps/web-rs/js/engine/editor/extensions/*.ts`
- `apps/web-rs/js/engine/dock/bridge.ts`
- `apps/web-rs/styles/editor.css`
- `apps/web-rs/styles/dock.css`
- `apps/web-rs/build-js.mjs`

**新增（Rust）**

- `apps/web-rs/src/engine/mod.rs`
- `apps/web-rs/src/engine/editor.rs`
- `apps/web-rs/src/engine/dock.rs`
- `apps/web-rs/src/engine/panels.rs`
- `apps/web-rs/src/engine/util.rs`
- `apps/web-rs/src/features/chapters/{mod.rs,state.rs,panel.rs}`
- `apps/web-rs/src/features/dock/{mod.rs,state.rs}`

**修改**

- `apps/web-rs/index.html`（CSP、loader、nm-engine.css、主题脚本外置）
- `apps/web-rs/build.mjs`（调整 `rmSync(dist)` 与 JS 构建顺序）
- `apps/web-rs/Cargo.toml`（补 `web-sys` features：`DomRect`、`HtmlDivElement`、
  `Node`；可选 `serde-wasm-bindgen = "0.6"`、`gloo-timers`）
- `apps/web-rs/src/pages/project.rs`（用停靠壳 + 编辑器替换占位）
- `package.json`（root script `web-rs:js`，或 `apps/web-rs/package.json` 显式依赖）

**不修改**

- `apps/web/**`（React 参考实现）
- `apps/plugins/**`（旧插件代码；内置扩展以复制/改写的方式进入 `js/engine`）

---

## 10. 需要在实现时验证的点（不要当成已成立）

1. **切章 + `setContent` 的 history 行为**：是否会出现「撤销回上一章」。
2. **dockview `setVisible` 运行时行为**：类型未声明，旧版有运行时断言；阶段 1 尽量不用。
3. **`fromJSON` 对未知 panel params / 已删除面板 key 的容忍度**：需要构造坏 JSON 压测。
4. **移动面板到另一组时 renderer 是否复用**：如果 dockview 重建 renderer，Rust 需要
   幂等 remount；用 `reuseExistingPanels: false` 的路径做测试。
5. **ProseMirror Decoration 的内联 `style` 在目标 CSP 下是否被允许**：若被拦，
   改为 class + 打包 CSS。
6. **`htmlToText` 与历史 `wordCount` 的完全对拍**：至少覆盖段落、`<br>`、实体、
   批注块、英文/标点。
7. **esbuild 在 pnpm workspace 的依赖解析**：确认 `@tiptap/*`、`dockview-core`
   都能从 `apps/web-rs/js` 解析到；若不能，显式加 `apps/web-rs/package.json`。
8. **Tiptap `injectCSS:false` 后基础样式是否完整**：`.ProseMirror` 的 `white-space`、
   `outline`、`p` 间距等需从旧 `globals.css` 迁移并逐项比对。

---

## 11. 推荐方案（一句话）

**用 `@tiptap/core` 的 vanilla `new Editor` + `dockview-core` 的 `createDockview`，
由 esbuild 打成一个可懒加载的 `nm-engine.js`；Rust 通过 wasm-bindgen 调用
`mount/setContent/getHTML/focus/onChange/destroy` 与 `createDock/addPanel/...`，
用捕获的 Leptos `Owner` + `mount_to` 把面板内容挂到 dockview 给的容器里；
Rust 独占业务状态、保存、字数显示、选区菜单与布局持久化，JS 只做文档模型与停靠几何。**

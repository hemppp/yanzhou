// 停靠布局引擎（dockview-core，vanilla，无 React）。
//
// 由 `apps/web-rs/build-engine.mjs` 与编辑器一起打成 IIFE，挂到
// `window.__nmEngine.dock`。Rust 侧 `features::shell::DockHost` 负责：
//   1. 传面板清单（key/title/component）与初始布局；
//   2. 接收 `init(panelKey, element)` 回调，用 Leptos 的 mount_to 把内容挂进去；
//   3. 布局变化时收到 JSON，自行持久化。
//
// 生命周期约定（与 Rust 侧一致）：
//   · 每个 panel 的 `init` 只调用一次；`dispose` 时 Rust 必须 drop UnmountHandle。
//   · `createDock` 返回的 handle 必须 `dispose()`，否则监听器与 DOM 泄漏。

import 'dockview/dist/styles/dockview.css';
import {
  createDockview,
  type DockviewApi,
  type IContentRenderer,
  type ITabRenderer,
} from 'dockview-core';

export interface DockPanelSpec {
  id: string;
  title: string;
}

export interface DockOptions {
  /** 全部面板清单（openPanel 时按需创建）。 */
  panels?: DockPanelSpec[];
  /** 首次挂载就打开的面板 id（其余按需 openPanel）。 */
  initial?: string[];
  /** 新建面板时调用：Rust 在这里 mount_to(element)。 */
  init?: (panelId: string, element: HTMLElement) => void;
  /** 面板被销毁：Rust 在这里 drop UnmountHandle。 */
  dispose?: (panelId: string) => void;
  /** 布局变化（打开/关闭/拖动/分屏）。 */
  onLayoutChange?: (json: unknown) => void;
  /** 活动面板变化。 */
  onActiveChange?: (panelId: string | null) => void;
  /** 已打开面板集合或活动面板变化（活动栏的开关态/高亮以此为准）。 */
  onPanelsChange?: (openIds: string[], activeId: string | null) => void;
  /** 初始布局（上次保存的 toJSON 结果）。 */
  layout?: unknown;
}

export interface DockHandle {
  addPanel: (spec: DockPanelSpec) => void;
  openPanel: (id: string) => void;
  closePanel: (id: string) => void;
  focusPanel: (id: string) => void;
  setLayout: (json: unknown) => void;
  getLayout: () => unknown;
  /** 把面板拆到右侧新组（分屏）。 */
  splitPanel: (id: string) => void;
  /** 更新面板标签标题（章节名变化时）。 */
  setTitle: (id: string, title: string) => void;
  dispose: () => void;
}

/** 面板内容容器：dockview 只负责给 element，内容由 Rust 挂载。 */
function makeRenderer(
  panelId: string,
  init: DockOptions['init'],
  dispose: DockOptions['dispose'],
): IContentRenderer {
  let element: HTMLElement | null = null;
  let mounted = false;
  return {
    element: document.createElement('div'),
    init() {
      element = document.createElement('div');
      // 面板容器必须撑满 dockview 给的内容区：只写 h-full 不够，
      // 父级 .dv-content-container 是 block 流，需要显式 100% 高度 + flex 上下文。
      element.className = 'nm-dock-panel';
      // 父级 .dv-content-container 高度由 dockview 撑开，但它是 block 流，
      // 子元素 height:100% 解析不到；用 absolute 定位直接贴满四边最稳。
      element.style.cssText = 'position:absolute;inset:0;min-height:0;display:flex;flex-direction:column;overflow:auto';
      // dockview 会把它自己的 element 交给我们；这里直接挂到它的父容器。
      this.element.appendChild(element);
      if (!mounted) {
        mounted = true;
        init?.(panelId, element);
      }
    },
    dispose() {
      if (mounted) {
        mounted = false;
        dispose?.(panelId);
      }
      element = null;
    },
  } as IContentRenderer;
}

/** 文档标签图标（file-text）：正文标签用。 */
const TAB_DOC_ICON =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" ' +
  'stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
  '<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/>' +
  '<path d="M14 2v4a2 2 0 0 0 2 2h4"/>' +
  '<path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/></svg>';
/** 工具标签图标（wrench）：角色 / 大纲 / 统计等工具面板用。 */
const TAB_TOOL_ICON =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" ' +
  'stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
  '<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"/></svg>';
const TAB_CLOSE_ICON =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" ' +
  'stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
  '<path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>';

/**
 * 自定义标签：正文标签带文档图标 + 石青顶线；工具面板标签用工具图标与弱一档的
 * 强调线，一眼区分「正在写的小说」和「打开的功能」。
 */
function makeTabRenderer(panelId: string): ITabRenderer {
  const isDoc = panelId === 'editor';
  const element = document.createElement('div');
  element.className = `nm-tab ${isDoc ? 'nm-tab-doc' : 'nm-tab-tool'}`;
  element.dataset.panelId = panelId;

  const icon = document.createElement('span');
  icon.className = 'nm-tab-icon';
  icon.innerHTML = isDoc ? TAB_DOC_ICON : TAB_TOOL_ICON;

  const label = document.createElement('span');
  label.className = 'nm-tab-label';

  const close = document.createElement('span');
  close.className = 'nm-tab-close';
  close.setAttribute('role', 'button');
  close.setAttribute('tabindex', '-1');
  close.innerHTML = TAB_CLOSE_ICON;

  element.append(icon, label, close);

  let title = '';
  let disposables: Array<{ dispose: () => void }> = [];
  const render = () => {
    if (label.textContent !== title) label.textContent = title;
    close.setAttribute('aria-label', title ? `关闭 ${title}` : '关闭标签');
  };
  render();

  return {
    element,
    init(params) {
      title = params.title ?? '';
      render();
      disposables.push(
        params.api.onDidTitleChange((event) => {
          title = event.title ?? '';
          render();
        }),
      );
      close.addEventListener('pointerdown', (event) => event.preventDefault());
      close.addEventListener('click', (event) => {
        if (event.defaultPrevented) return;
        event.preventDefault();
        event.stopPropagation();
        params.api.close();
      });
    },
    dispose() {
      for (const disposable of disposables) disposable.dispose();
      disposables = [];
    },
  } as ITabRenderer;
}

export function createDock(container: HTMLElement, options: DockOptions = {}): DockHandle {
  const specs = new Map<string, DockPanelSpec>();
  for (const spec of options.panels ?? []) specs.set(spec.id, spec);

  const api: DockviewApi = createDockview(container, {
    createComponent: ({ name }) =>
      makeRenderer(name, options.init, options.dispose),
    defaultTabComponent: 'nm-tab',
    createTabComponent: ({ id }) => makeTabRenderer(id),
    // 默认标签/拖拽/分屏全部由 dockview 负责；主题类沿用旧版。
    className: 'nm-dockview dv-theme-vscode',
  });

  /**
   * 创作台固定侧栏：章节在左、AI 对话在右。
   * 侧栏组隐藏 dockview 组头（面板自带 33px 标题条），只在无存档布局时按三栏铺开；
   * 之后用户拖拽 / 关闭 / 调整宽度都走 dockview 原生布局并持久化。
   */
  const SIDEBAR_SPECS: Record<string, { side: 'left' | 'right'; width: number }> = {
    chapters: { side: 'left', width: 248 },
    'ai-chat': { side: 'right', width: 340 },
  };

  /** 给组元素打标记（供 CSS 隐藏侧栏组头 / 专注模式隐藏非正文组），并同步侧栏组头可见性。 */
  let decorating = false;
  const decorateGroups = () => {
    if (decorating) return;
    decorating = true;
    try {
      for (const group of api.groups) {
        const ids = group.panels.map((panel) => panel.id);
        const hasEditor = ids.includes('editor');
        const isSide = !hasEditor && ids.length === 1 && SIDEBAR_SPECS[ids[0]] !== undefined;
        group.element.classList.toggle('nm-group-editor', hasEditor);
        group.element.classList.toggle('nm-group-side', isSide);
        const shouldHideHeader = isSide;
        if (group.model.header.hidden !== shouldHideHeader) {
          group.model.header.hidden = shouldHideHeader;
          group.relayout();
        }
      }
    } catch { /* 装饰失败不影响停靠交互 */ }
    decorating = false;
  };

  /** 把面板挂到它该在的位置：侧栏固定左右，工具面板始终进中间编辑组。 */
  const addPanelAtHome = (spec: DockPanelSpec, activate: boolean): void => {
    const side = SIDEBAR_SPECS[spec.id];
    const editor = api.getPanel('editor');
    if (side && editor) {
      api.addPanel({
        id: spec.id,
        component: spec.id,
        title: spec.title,
        position: { referencePanel: editor, direction: side.side },
        initialWidth: side.width,
        inactive: !activate,
      });
      decorateGroups();
      return;
    }
    if (!side && editor) {
      // 「within」= 作为中间编辑组的标签打开，不跟着当前焦点跑到侧栏组里。
      api.addPanel({
        id: spec.id,
        component: spec.id,
        title: spec.title,
        position: { referencePanel: editor, direction: 'within' },
        inactive: !activate,
      });
      decorateGroups();
      return;
    }
    // 编辑区被关掉时，尽量把正文补回中间：优先贴着现存侧栏，不落到侧栏组里。
    if (spec.id === 'editor') {
      const anchor =
        api.getPanel('chapters') ?? api.getPanel('ai-chat') ?? api.panels[0];
      if (anchor) {
        const anchorSide = SIDEBAR_SPECS[anchor.id];
        api.addPanel({
          id: spec.id,
          component: spec.id,
          title: spec.title,
          position: {
            referencePanel: anchor,
            direction: anchorSide?.side === 'right' ? 'left' : 'right',
          },
        });
        decorateGroups();
        return;
      }
    }
    api.addPanel({
      id: spec.id,
      component: spec.id,
      title: spec.title,
      inactive: !activate,
    });
    decorateGroups();
  };

  /** 记录当前各侧栏宽度（关掉/重开侧栏时用来保住另一侧与用户拖过的宽度）。 */
  const captureSideWidths = (): Record<string, number> => {
    const out: Record<string, number> = {};
    for (const group of api.groups) {
      const ids = group.panels.map((panel) => panel.id);
      if (!ids.length || ids.length > 1 || !SIDEBAR_SPECS[ids[0]]) continue;
      // 注意：group.size 在 dockview 里是面板数量，不是像素宽度，这里必须量 DOM。
      const width = Math.round(group.element.getBoundingClientRect().width);
      if (width > 0) out[ids[0]] = width;
    }
    return out;
  };

  /**
   * 三栏布局下侧栏增删后重排宽度：dockview 默认把空出来的宽度按比例分给
   * 剩下的组（关掉章节栏后 AI 对话会一下变成半屏），这里把侧栏钉回各自宽度，
   * 剩余宽度全部还给中间正文。只对「正文组 + 单个侧栏组」的结构生效，
   * 用户自己拖出的其它分栏布局不干预。
   */
  const rebalanceColumns = (preferred: Record<string, number>) => {
    const editor = api.getPanel('editor');
    if (!editor) return;
    const editorGroup = editor.group;
    const sides: Array<{ group: typeof editorGroup; width: number }> = [];
    for (const group of api.groups) {
      if (group === editorGroup) continue;
      const ids = group.panels.map((panel) => panel.id);
      if (ids.length === 1 && SIDEBAR_SPECS[ids[0]]) {
        const id = ids[0];
        sides.push({
          group,
          width: Math.max(160, Math.round(preferred[id] ?? SIDEBAR_SPECS[id].width)),
        });
      } else {
        return;
      }
    }
    if (sides.length === 0) return;
    const total = container.clientWidth;
    if (total <= 0) return;
    const sideTotal = sides.reduce((sum, side) => sum + side.width, 0);
    const editorWidth = Math.max(320, total - sideTotal - sides.length);
    for (const side of sides) side.group.api.setSize({ width: side.width });
    editorGroup.api.setSize({ width: editorWidth });
  };

  /** 真正创建面板；已存在（api 里）则只聚焦。 */
  const createPanel = (spec: DockPanelSpec) => {
    const existing = api.getPanel(spec.id);
    if (existing) {
      existing.api.setActive();
      return;
    }
    const preferred = captureSideWidths();
    specs.set(spec.id, spec);
    addPanelAtHome(spec, true);
    if (SIDEBAR_SPECS[spec.id]) {
      if (preferred[spec.id] === undefined) {
        preferred[spec.id] = SIDEBAR_SPECS[spec.id].width;
      }
      rebalanceColumns(preferred);
    }
  };

  const addPanel = (spec: DockPanelSpec) => {
    createPanel(spec);
  };

  // 初始面板：只建 initial 里的，其余按需 openPanel（避免 20 个面板同时拉接口）。
  // 无存档布局时，创作台按「左章节 / 中正文 / 右 AI 对话」三栏铺开。
  if (!options.layout) {
    const initial = (options.initial ?? []).filter((id) => specs.has(id));
    const centerId = initial.find((id) => SIDEBAR_SPECS[id] === undefined) ?? initial[0];
    const centerSpec = centerId ? specs.get(centerId) : undefined;
    if (centerSpec) {
      const centerPanel = api.addPanel({
        id: centerSpec.id,
        component: centerSpec.id,
        title: centerSpec.title,
      });
      for (const id of initial) {
        if (id === centerId) continue;
        const spec = specs.get(id);
        if (!spec) continue;
        const side = SIDEBAR_SPECS[id];
        if (side) {
          api.addPanel({
            id: spec.id,
            component: spec.id,
            title: spec.title,
            position: { referencePanel: centerPanel, direction: side.side },
            initialWidth: side.width,
            inactive: true,
          });
        } else {
          api.addPanel({
            id: spec.id,
            component: spec.id,
            title: spec.title,
            position: { referencePanel: centerPanel, direction: 'within' },
            inactive: true,
          });
        }
      }
      centerPanel.api.setActive();
    }
  } else {
    try {
      api.fromJSON(options.layout as never);
    } catch (error) {
      console.warn('[nm-dock] 布局恢复失败，使用默认布局', error);
    }
  }
  decorateGroups();

  const emitLayout = () => {
    try {
      options.onLayoutChange?.(api.toJSON());
    } catch { /* 布局序列化失败不应影响交互 */ }
  };

  /** 把「当前打开的面板 + 活动面板」同步给宿主（活动栏不再靠"点击过"猜）。 */
  const emitPanels = () => {
    try {
      const openIds = api.panels.map((panel) => panel.id);
      const activeId = api.activePanel?.id ?? null;
      options.onPanelsChange?.(openIds, activeId);
    } catch { /* 同步失败不应影响停靠交互 */ }
  };

  const layoutSub = api.onDidLayoutChange(() => {
    decorateGroups();
    emitLayout();
    emitPanels();
    syncHeaderActions();
  });
  const activeSub = api.onDidActivePanelChange((panel) => {
    options.onActiveChange?.(panel?.id ?? null);
    emitPanels();
  });

  /** 标签行右侧按钮（与 React 版「分屏 / +」对齐）。
   *  dockview 8.4 的 group header 支持 attachHeaderAction；这里用
   *  createRightHeaderActionComponent 在组头右侧挂一个按钮容器。 */
  const syncHeaderActions = () => {
    // dockview 的组头 DOM 不带 group id 属性，而 api.groups 的顺序与 DOM 顺序
    // 并不保证一致（按索引配对会把按钮挂到隐藏的侧栏组头，用户看不到）。
    // 改为按 DOM 归属找组：right-actions 容器在哪一组的 element 里就属于哪一组。
    const hosts = Array.from(container.querySelectorAll<HTMLElement>('.dv-right-actions-container'));
    for (const host of hosts) {
      if (host.querySelector('.nm-dock-actions')) continue;
      const group = api.groups.find((candidate) => candidate.element.contains(host));
      // 侧栏组头是隐藏的，不需要挂「分屏 / +」。
      if (!group || group.model.header.hidden) continue;
      const box = document.createElement('div');
      box.className = 'nm-dock-actions';
      box.style.cssText = 'display:flex;align-items:center;gap:4px;padding-right:4px';
      const splitBtn = document.createElement('button');
      splitBtn.type = 'button';
      splitBtn.className = 'shell-doctab-split';
      splitBtn.textContent = '分屏';
      splitBtn.title = '分屏：把当前标签拆到右侧，可同时查看两个面板';
      splitBtn.onclick = () => {
        const active = group?.activePanel ?? group?.panels?.[0];
        if (active) splitPanel(active.id);
      };
      box.appendChild(splitBtn);

      // 「+」打开文档标签（React 版同位置）：列出所有已知面板，点击打开/聚焦。
      const addBtn = document.createElement('button');
      addBtn.type = 'button';
      addBtn.className = 'shell-doctab-add';
      addBtn.title = '打开功能';
      addBtn.setAttribute('aria-label', '打开文档标签');
      addBtn.innerHTML =
        '<svg xmlns="http://www.w3.org/2000/svg" width="13" height="13" viewBox="0 0 24 24" ' +
        'fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" ' +
        'stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14"/><path d="M12 5v14"/></svg>';
      addBtn.onclick = (event) => {
        event.stopPropagation();
        openAddMenu(addBtn);
      };
      box.appendChild(addBtn);

      host.appendChild(box);
    }
  };

  /** 「+」菜单：列出全部面板（已打开的标记出来），点击打开。 */
  const openAddMenu = (anchor: HTMLElement) => {
    document.querySelector('.nm-dock-add-menu')?.remove();
    const menu = document.createElement('div');
    menu.className = 'nm-dock-add-menu shell-doctab-menu';
    menu.style.position = 'fixed';
    const rect = anchor.getBoundingClientRect();
    menu.style.top = `${rect.bottom + 4}px`;
    menu.style.right = `${window.innerWidth - rect.right}px`;
    menu.style.zIndex = '1000';
    menu.setAttribute('role', 'menu');
    for (const spec of specs.values()) {
      const item = document.createElement('button');
      item.type = 'button';
      item.className = 'shell-doctab-menu-item';
      item.textContent = spec.title;
      if (api.getPanel(spec.id)) item.classList.add('is-open');
      item.onclick = () => {
        menu.remove();
        createPanel(spec);
      };
      menu.appendChild(item);
    }
    document.body.appendChild(menu);
    const close = (ev: MouseEvent) => {
      if (menu.contains(ev.target as Node) || anchor.contains(ev.target as Node)) return;
      menu.remove();
      document.removeEventListener('mousedown', close);
    };
    // 下一拍再挂，避免本次点击立刻关掉。
    setTimeout(() => document.addEventListener('mousedown', close), 0);
  };

  /** 把面板拆到右侧新组（等价 React `api.splitPanel(key,'right')`）。 */
  const splitPanel = (id: string) => {
    const panel = api.getPanel(id);
    if (!panel) return;
    try {
      const newGroup = api.addGroup({
        referenceGroup: panel.group,
        direction: 'right',
      });
      panel.api.moveTo({ group: newGroup, position: 'center' });
    } catch (error) {
      console.warn('[nm-dock] 分屏失败', error);
    }
  };

  syncHeaderActions();
  emitPanels();

  const handle: DockHandle = {
    addPanel,
    splitPanel,
    setTitle: (id: string, title: string) => {
      const panel = api.getPanel(id);
      if (panel) panel.api.setTitle(title);
    },
    openPanel: (id) => {
      const spec = specs.get(id);
      if (spec) createPanel(spec);
    },
    closePanel: (id) => {
      const preferred = captureSideWidths();
      api.getPanel(id)?.api.close();
      if (SIDEBAR_SPECS[id]) rebalanceColumns(preferred);
    },
    focusPanel: (id) => {
      api.getPanel(id)?.api.setActive();
    },
    setLayout: (json) => {
      try {
        api.fromJSON(json as never);
      } catch (error) {
        console.warn('[nm-dock] setLayout 失败', error);
      }
    },
    getLayout: () => api.toJSON(),
    dispose: () => {
      layoutSub.dispose();
      activeSub.dispose();
      api.dispose();
    },
  };
  (window as unknown as { __nmDock?: DockHandle }).__nmDock = handle;
  return handle;
}

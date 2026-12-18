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

export function createDock(container: HTMLElement, options: DockOptions = {}): DockHandle {
  const specs = new Map<string, DockPanelSpec>();
  for (const spec of options.panels ?? []) specs.set(spec.id, spec);

  const api: DockviewApi = createDockview(container, {
    createComponent: ({ name }) =>
      makeRenderer(name, options.init, options.dispose),
    // 默认标签/拖拽/分屏全部由 dockview 负责；主题类沿用旧版。
    className: 'nm-dockview dv-theme-vscode',
  });

  /** 真正创建面板；已存在（api 里）则只聚焦。 */
  const createPanel = (spec: DockPanelSpec) => {
    const existing = api.getPanel(spec.id);
    if (existing) {
      existing.api.setActive();
      return;
    }
    specs.set(spec.id, spec);
    api.addPanel({
      id: spec.id,
      component: spec.id,
      title: spec.title,
    });
  };

  const addPanel = (spec: DockPanelSpec) => {
    createPanel(spec);
  };

  // 初始面板：只建 initial 里的，其余按需 openPanel（避免 20 个面板同时拉接口）。
  for (const id of options.initial ?? []) {
    const spec = specs.get(id);
    if (spec) api.addPanel({ id: spec.id, component: spec.id, title: spec.title });
  }

  if (options.layout) {
    try {
      api.fromJSON(options.layout as never);
    } catch (error) {
      console.warn('[nm-dock] 布局恢复失败，使用默认布局', error);
    }
  }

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
    // dockview 的组头 DOM 不带 group id 属性；每个组各有一个 right-actions 容器，
    // 直接按 DOM 顺序与 api.groups 对应（dockview 也是按此顺序渲染）。
    const hosts = Array.from(container.querySelectorAll('.dv-right-actions-container'));
    hosts.forEach((host, index) => {
      if (host.querySelector('.nm-dock-actions')) return;
      const group = api.groups[index];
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
    });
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
      api.getPanel(id)?.api.close();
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

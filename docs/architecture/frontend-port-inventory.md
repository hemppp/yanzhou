# 前端 Rust/WASM（Leptos）迁移盘点清单

> **状态：历史快照（2026-12-09），不作为现行清单。** 文中 `apps/web/src/**` 与 `apps/web-rs/src` 的规模/状态均为当时实测；现行迁移状态以 [`frontend-rust-rewrite.md`](./frontend-rust-rewrite.md) 与 [`apps/web-rs/README.md`](../../apps/web-rs/README.md) 为准。本文仍被 `apps/web-rs` 部分代码注释引用，保留兼容引用但不再更新数字。
>
> 日期：2026-12-09
> 范围：`apps/web`（React 19）→ `apps/web-rs`（Leptos 0.8 CSR）；插件 Web 面同步盘点。
> 性质：**只读盘点**，不含任何代码改动；行数为当前工作区实测（含注释/样式字符串，量级用途）。
> 上位文档：`docs/architecture/frontend-rust-rewrite.md`（批次 F0–F9）。

---

## 0. 盘点口径与关键结论

### 0.1 规模实测

| 区域 | 文件 | 行数（约） | 说明 |
|---|---|---:|---|
| `apps/web/src`（TS/TSX，不含测试） | 约 70 | **13,927** | kernel 页面 + 壳层 + UI + 服务壳 |
| `apps/web/src` CSS | 6 | **5,474** | 含 `globals.css` 2,618、`dock-theme.css` 1,010、`project-shell.css` 898、`landing.css` 821 |
| `apps/plugins/manual/workbench/web` | 约 70 | **25,985** | 手写台：编辑器、知识库、大纲、时间线、图谱、地图 |
| `apps/plugins/auto/workbench/web` | 约 45 | **13,383** | AI 工作台：对话/SSE、流水线、记忆、技能、体检 |
| `apps/plugins/auto/workbench/stores` | 5 | **1,161** | 仅 auto 模块的 store |
| `apps/plugins/shared/data-core/src` | 22 | **4,907** | 全仓共用的 store / API / 同步 / 技能 |
| `apps/plugins/shared/ui-graph/src` | 10 | **2,578** | xyflow + three + d3-force-3d 图元 |
| `apps/plugins/shared/ui-kit/src` | 17 | **3,914** | 主题、Toast、错误、AI 条、primitives |
| 其余插件 Web 面（publish/bookscan/autowrite/worldbuilding/typography） | 约 15 | **1,926** | 独立插件包 |
| `apps/web-rs/src`（现状） | 12 | **749** | 仅 F0 骨架 |

### 0.2 五条关键发现

1. **「26 个插件 Web 入口」与代码不符。** 26 是**运行时插件总数**（18 个内置 API 模块 + 1 个 plugin-manager + `novel.worldbuilding` + 6 个目录插件，见 `docs/architecture/backend-rust-rewrite-assessment.md:59`、`apps/server/src/plugin/builtin.ts:23-63`）。真正带 `apply(ctx)` 的 **Web 入口只有 7 个**：
   - 6 个目录插件：`novel.manual.workbench`、`novel.auto.workbench`、`novel.publish`、`novel.bookscan`、`novel.autowrite`、`novel.typography`；
   - 1 个内置但带 Web 面的插件：`novel.worldbuilding`（`apps/plugins/manual/worldbuilding/src/web/index.tsx`，由 `apps/web/src/main.tsx:67-71` 静态登记）。
   - 其余 19 个（`novel.projects` / `chapters` / `characters` / … / `novel.ai`、`novel.plugin-manager`）是**纯服务端插件**，其 UI 由 kernel + `data-core` 面板直接消费；没有独立 `web/index.tsx`。
   - `apps/plugins/shared/{data-core,ui-graph,ui-kit}` 是**共享库**，不是插件（无 `plugin.json`、无 `apply`）。
2. **插件不注册路由。** 全仓 `registerRoute` 只有注册表/宿主实现（`apps/web/src/plugin/registry.ts:355-375`、`plugin/host.ts:87-91`），**当前 7 个 Web 入口 0 调用**。`app.rs` 的「插件路由后续由注册表追加」目前是空集合；F8 只需保留扩展点。
3. **所有领域实体 UI 都经 `data-core` 统一同步。** `apps/plugins/shared/data-core/src/data/databaseService.ts` 用一张 `ENTITY_API_MAP`（第 104-120 行）把 15 类实体映射到 `/api/<entity>`，`syncService.ts` 再以「store 订阅 → 增删改」自动落库。这是迁移时最不能改变行为的一块（竞态、去重、软删、级联清理都在这里）。
4. **Leaflet 实际未使用。** 依赖在 `apps/web/package.json`，但 `apps/web/src` 与 `apps/plugins` 中 **0 处 import**。地图是 `StoryMap.tsx` 的自绘 canvas/SVG + `flatMap.ts` / `mapProjection.ts`。F7 不要把「替换 Leaflet」写进计划。
5. **auto 模式的 8 个 `projectPanels` 消费点存疑。** `ProjectLayout.tsx:426-434` 在 `mode==='auto'` 时**直接 return 工作台**，不渲染 `DockShell`；`novel.auto.workbench` 仍 `registerProjectPanel × 8`。这些面板在 auto 模式下是否由 `AutoWriteWorkbench` 内部消费，**待确认**（可能仅用于注册表/候选池或已属死注册）。

---

## 1. 路由表

### 1.1 React 路由 → Rust 目标

| React path | React 实现 | 现状/目标 Rust 文件（建议） | 批次 | 说明 |
|---|---|---|---|---|
| `/` | `apps/web/src/pages/LandingPage.tsx`（314 行） | `apps/web-rs/src/pages/landing.rs`（已存在，93 行） | F0/F2 | 结构/文案已迁；GSAP 动效后置 |
| `/bookshelf` | `pages/BookshelfPage.tsx`（890 行） | `apps/web-rs/src/pages/bookshelf.rs`（已存在，148 行）→ 建议拆 `src/features/bookshelf/{page,book_card,book_cover,add_book_modal}.rs` | F2 | 现状仅列表+新建；搜索/排序/封面/编辑/删除待补 |
| `/settings` | `pages/SettingsPage.tsx`（353 行） | `apps/web-rs/src/pages/settings.rs`（已存在，91 行）→ `src/features/settings/*.rs` | F1/F6 | 六个分类：general/appearance/ai/security/plugins/updates |
| `/project` | `components/shell/ProjectLayout.tsx`（582 行） | `apps/web-rs/src/pages/project.rs`（已存在，69 行）+ `src/features/shell/project_layout.rs` | F1 | 项目壳、URL→store 恢复、模式分流 |
| `/project/:bookId` | `pages/ProjectIndexPage.tsx`（296 行） | `src/features/project/index_page.rs` | F1/F2 | 有章节则 replace 到第一章；无项目给出书架入口 |
| `/project/:bookId/:chapterId` | `routes/prefetch.ts:31` → `loadModuleComponent('manual','ChapterEditor')` | `src/features/editor/chapter_editor.rs` + JS 桥 | F3 | `ChapterEditor` 由手写台模块公开导出（`apps/plugins/manual/workbench/web/index.tsx:140`） |
| 插件路由（注册表 `routes`） | `App.tsx:131-141` `renderPluginRoute` | `app.rs` 动态路由 + `features/plugins/registry.rs` | F8 | **当前 0 注册**；保留扩槽即可 |
| `/dev/ui-preview` | `apps/web/src/dev/UiPreviewPage.tsx`（462 行） | 不迁移 | — | 仅 `import.meta.env.DEV` 注册（`App.tsx:29-31`） |
| `*` | `routes/NotFoundPage.tsx`（36 行） | `apps/web-rs/src/pages/not_found.rs`（已存在，14 行） | F0 | — |

### 1.2 与 `web-rs` 现状的差异

- `apps/web-rs/src/app.rs:6` 注释写 `/project/:projectId/:sessionId`，实际注册为 `/project/:book_id` 与 `/project/:book_id/:chapter_id`（第 25-26 行）——**注释待修正**。
- 现状路由无 `PageFade`/`ScrollToTop`/命令面板热键；这些属 F1。
- 现状 `Project` 页只读章节正文，未接停靠面板/编辑器（`pages/project.rs` 文件头自述）。

---

## 2. 页面与组件清单

> 批次按 `docs/architecture/frontend-rust-rewrite.md` §5：F1 壳层、F2 书架、F3 编辑器、F4 面板 A、F5 面板 B、F6 AI、F7 可视化、F8 插件 UI。
> 「共享依赖」只列跨文件复用的组件/store，页面私有样式/小组件不展开。

### 2.1 应用入口与路由

| 文件 | 行数 | 职责 | 批次 | 共享依赖 |
|---|---:|---|---|---|
| `apps/web/src/App.tsx` | 186 | BrowserRouter、路由表、插件路由、命令面板热键、空闲预取 | F0/F1 | `plugin/registry`、`routes/prefetch`、`CommandPalette`、`ToastProvider` |
| `apps/web/src/main.tsx` | 131 | 挂载、主题/字体应用、`X-Project-Id` getter、`import.meta.glob` 收集并挂载全部 Web 插件 | F1/F8 | `plugin/host`、`data-core/apiClient`、`ui-kit/themeStore` |
| `apps/web/src/routes/paths.ts` | 28 | `PATHS` / `PROJECT_ROUTES` 常量 | F1 | — |
| `apps/web/src/routes/Lazy.tsx` | 60 | `lazyRoute` + 延迟 180ms 的 `RouteFallback` | F1 | — |
| `apps/web/src/routes/prefetch.ts` | 115 | 路由/面板 chunk 预取表、`prefetchProjectEntry` | F1 | `plugin/moduleEntries` |
| `apps/web/src/routes/PageFade.tsx` | 53 | 按路由段重放入场淡入 | F1 | — |
| `apps/web/src/routes/ScrollToTop.tsx` | 21 | 路由切换滚动复位 | F1 | — |
| `apps/web/src/routes/NotFoundPage.tsx` | 36 | 404 | F0 | — |

### 2.2 页面

| 文件 | 行数 | 职责 | 批次 | 共享依赖 |
|---|---:|---|---|---|
| `pages/LandingPage.tsx` | 314 | 落地页：导航/Hero/功能区/CTA；GSAP 时间线 + 1 个 ScrollTrigger.batch | F0/F2 | `utils/gsap`、`styles/landing.css` |
| `pages/BookshelfPage.tsx` | 890 | 手写/AI 双书库切换（localStorage `nm:bookshelf-library`）、搜索/排序、章节计数、增删改、进项目清空项目级 store | F2 | `BookCard`、`BookCover`、`AddBookModal`、`useCachedQuery`、`data-core` 各 store |
| `pages/ProjectIndexPage.tsx` | 296 | `/project` 空态：列书架、创建第一章、自动 redirect | F2 | `databaseService.saveChapter`、`useChapterStore` |
| `pages/SettingsPage.tsx` | 353 | 设置六分类；通用目标/快捷键/安全加密/插件/更新 | F1/F6 | `AppearancePanel`、`AIConfigPanel`、`PluginManagerSection`、`PluginSettingsSections`、`UpdateSection`、`encryptionService` |

### 2.3 项目壳与停靠系统（最高复杂度区）

| 文件 | 行数 | 职责 | 批次 | 共享依赖 |
|---|---:|---|---|---|
| `components/shell/ProjectLayout.tsx` | 582 | 项目壳：URL→项目恢复、`useSyncService`、面板候选池（内置 ∪ 插件，按 key 去重）、模式过滤、auto 工作台分流、顶栏/状态栏、`nm:open-panel`/`nm:open-settings` 事件桥、manual 默认三栏种子 | F1/F3 | `DockShell`、`panelOpenStore`、`themeStore`、`statusBar`、`issues`、`WorkbenchMissing`、`plugin/registry` |
| `components/shell/DockShell.tsx` | 1158 | dockview 停靠内核：外部 panels→布局、标签堆叠、悬浮组、拖拽落点、分屏、底部面板细条、活动栏、PanelGuard | **F1** | `dockview`/`dockview-react`、`dock/layout`、`dock/DockPanelContent`、`DocTabs`、`DocSplitDropZone` |
| `components/shell/DocTabs.tsx` | 925 | 中心文档标签行；基础标签「章节正文」+ 全部已打开面板；`+` 候选菜单；预览/固定；分屏栏位 | **F1** | `panelOpenStore`、`plugin/registry`、`useChapterStore`、`useOutlineStore`、`DocSplitDropZone` |
| `components/shell/PanelMenu.tsx` | 129 | 顶栏面板下拉（第三入口） | F1 | `FloatingPanelDef` |
| `components/shell/panelSections.ts` | 64 | 活动栏分区词汇表「写作/资料/工具/其它」 | F1 | — |
| `components/shell/bottomSections.tsx` | 83 | 底部面板分区的第三方注册表（`useSyncExternalStore`） | F1/F8 | — |
| `components/shell/issues.tsx` | 154 | 底部问题清单（真实 data issue 汇总） | F1 | — |
| `components/shell/statusBar.ts` | 132 | 保存态、时钟、项目字数同步、模式标签 | F1 | `chapterLocalCache` |
| `components/shell/PanelFallback.tsx` | 31 | 面板加载态 | F1 | — |
| `components/shell/WorkbenchMissing.tsx` | 65 | auto 模块缺席占位 | F1 | — |
| `components/shell/rewriteRequest.ts` | 48 | 「重写」请求缓冲（面板 lazy 未挂载时补消费） | F1 | — |
| `components/shell/dock/DockPanelContent.tsx` | 145 | dockview 通用面板渲染器 + 面板级 ErrorBoundary | F1 | — |
| `components/shell/dock/CenterGraphPanel.tsx` | 92 | 中心图表面板（xyflow） | F1/F7 | `@xyflow/react` |
| `components/shell/dock/DocSplitDropZone.tsx` | 239 | 标签拖到左右边缘 → 分屏落点层 | F1 | — |
| `components/shell/dock/layout.ts` | 215 | 纯函数：候选池→布局桶、`addPanel` 规格、初始布局步骤 | F1 | `dock/types` |
| `components/shell/dock/types.ts` | 206 | `FloatingPanelDockMeta`、`resolveDockMeta`、`DockShellApi` | F1 | `plugin/types` |
| `components/shell/dock/dock-theme.css` | 1010 | dockview 主题（`--dv-*`→`--vscode-*`） | F1 | — |
| `components/shell/dock/dock-tokens.css` | 28 | dock token | F1 | — |
| `components/shell/project-shell.css` | 898 | 壳层视觉（顶栏/活动栏/标签/状态栏/底部） | F1 | — |

### 2.4 通用 UI

| 文件 | 行数 | 职责 | 批次 | 备注 |
|---|---:|---|---|---|
| `components/ui/AddBookModal.tsx` | 1061 | 新建/编辑书向导：手写/AI 两套、流派、开书设定 `NovelBrief`、GSAP 进出场 | F2 | 依赖 `novelGenres` |
| `components/ui/BookCard.tsx` | 406 | 书卡：封面、菜单、章节数、意图预取 | F2 | `BookCover`、`useGlassRipple` |
| `components/ui/BookCover.tsx` | 476 | 确定性程序化封面（id 哈希 → 8 套中国风 SVG） | F2 | 零网络 |
| `components/ui/CommandPalette.tsx` | 195 | Ctrl+K：实体搜索 + 插件命令（按模式过滤） | F1 | 各实体 store、`plugin/registry` |
| `components/ui/novelGenres.ts` | 114 | 流派分类/展示名 | F2 | — |
| `components/ui/ErrorBoundary.tsx` | 3 | 再导出 `ui-kit/ErrorBoundary` | F1 | — |
| `components/ui/ToastProvider.tsx` | 4 | 再导出 `ui-kit/ToastProvider` | F1 | — |
| `hooks/useCachedQuery.ts` | 1 | 再导出 `data-core/hooks/useCachedQuery` | F2 | — |
| `hooks/useGlassRipple.ts` | 3 | 再导出 `ui-kit/useGlassRipple` | F2 | — |
| `utils/gsap.ts` | 3 | 再导出 `ui-kit/gsap` | — | — |
| `utils/errors.ts` | 3 | 再导出 `ui-kit/errors`（toast 事件） | F1 | — |
| `utils/safeConfirm.ts` | 3 | 再导出 `ui-kit/safeConfirm` | F1 | — |

### 2.5 设置页子面板

| 文件 | 行数 | 职责 | 批次 | 依赖端点/接口 |
|---|---:|---|---|---|
| `components/settings/AIConfigPanel.tsx` | 535 | AI 提供商/模型/Key/温度等；测试连接 | F6 | `/ai/config`、`/ai/config/test`、`/ai/models` |
| `components/settings/AppearancePanel.tsx` | 224 | 主题 5 档 × 明暗 × 字体覆盖 | F1 | `ui-kit/themeStore` |
| `components/settings/PluginManagerSection.tsx` | 367 | 插件列表/启停/晋升/隔离、全局依赖检查 | F8 | `/plugin-manager` 及其动作（代理到 sidecar） |
| `components/settings/PluginSettingsSections.tsx` | 81 | 渲染插件 `registerSettingsSection` 注册的区块 | F8 | `plugin/registry` |
| `components/settings/UpdateSection.tsx` | 327 | 桌面更新器（`window.desktopAPI.updater*`） | F9 | Electron preload；Tauri 后重写 |

### 2.6 插件基础设施（kernel 侧）

| 文件 | 行数 | 职责 | 批次 | 备注 |
|---|---:|---|---|---|
| `apps/web/src/plugin/types.ts` | 275 | 扩展点类型：`FloatingPanelDef`、`CommandDef`、`PluginRouteDef`、`SettingsSectionDef`、`EditorExtensionDef`、`EditorToolbarItemDef`、`SelectionActionDef`、`ChatRailDef`、`WorkbenchDef`、`BuiltinPanelDef` | F8 | 与 `packages/core/src/web.ts` 镜像 |
| `apps/web/src/plugin/registry.ts` | 430 | Zustand 注册表 + 稳定排序 + 模式过滤（`filterByProjectMode`） | F8 | 11 类扩展点 + capability |
| `apps/web/src/plugin/host.ts` | 243 | `apply(ctx)` 宿主、`DisposerBag`、带鉴权 `ctx.api`、`registerBuiltinPanelAsContext` 垫片 | F8 | — |
| `apps/web/src/plugin/moduleEntries.ts` | 135 | 构建期 glob 解析 manual/auto 模块入口（避免模块缺席 ENOENT） | F1/F8 | — |
| `packages/core/src/web.ts` / `plugin-context.ts` | — | `WebPluginContext` 契约来源 | F8 | 待确认是否随前端一起 Rust 化 |

### 2.7 数据/服务层（React 侧的「模型 + 同步引擎」）

| 文件 | 行数 | 职责 | 批次 | 备注 |
|---|---:|---|---|---|
| `apps/plugins/shared/data-core/src/api/apiClient.ts` | 443 | fetch 封装：`{data}` 解包、`{error}` 映射、超时、Abort、`X-Project-Id`、`resolveApiUrl` | F0/F1 | `web-rs/services/api.rs` 已有等价实现 |
| `.../api/queryClient.ts` | 319 | 内存查询缓存/失效/去重（`query`/`mutate`/`setQueryData`） | F2 | Rust 建议 `LocalResource` + 自建缓存 |
| `.../data/databaseService.ts` | 895 | 15 类实体 CRUD、章节回收站、角色合并、地点坐标、时间线去重、统计、快照、级联删除 | F2–F5 | **行为基准** |
| `.../data/syncService.ts` | 428 | store 订阅→自动 POST/PUT/DELETE；项目切换恢复；竞态/批量删除保护 | F1–F5 | **高风险，行为基准** |
| `.../data/chapterLocalCache.ts` | 56 | 章节正文本地缓存 | F3 | — |
| `.../data/chatHistoryCache.ts` | 112 | 聊天历史缓存 | F6 | — |
| `.../data/localUserData.ts` | 143 | 按项目/登出清理 localStorage，注册 `registerLocalDataCleaner` | F1 | — |
| `.../editor/entityDetector.ts` | 83 | 正文→纯文本、实体检测辅助 | F3/F4 | — |
| `.../editor/rhythmService.ts` | 151 | `/ai/analyze-rhythm`，失败回退本地启发式 | F6 | — |
| `.../editor/styleService.ts` | 218 | `/ai/analyze-style` | F6 | — |
| `.../skills/skillRegistry.ts` | 193 | `/ai/skills` 技能元数据与图标 | F6 | — |
| `.../hooks/useCachedQuery.ts` | 133 | 缓存查询 hook（同步输出旧值 + 后台刷新） | F2 | — |
| `.../hooks/useCurrentProjectId.ts` | 26 | 当前项目 id | F1 | — |
| `apps/web/src/services/security/encryptionService.ts` | 211 | IndexedDB + AES-256-GCM 本地加密 | F1 | 待确认是否保留 |

---

## 3. Zustand store 清单

> 「对应 Rust 建议」中，信号= `RwSignal`/`LocalResource`；本地存储= `web_sys::Storage`；服务端= `LocalResource` + 写回 action。

### 3.1 领域实体 store（`apps/plugins/shared/data-core/src/stores/entityStores.ts`，587 行）

所有实体 store 都是「数组 + `set/add/update/delete`」，**无持久化中间件**；持久化由 `databaseService` + `syncService` 负责。

| Store | 状态字段 | 关键方法 | Rust 建议 |
|---|---|---|---|
| `useProjectStore` | `currentProject`, `projects` | `setProject`, `setProjects`, `updateProject` | 全局 `RwSignal<Option<Project>>` + `RwSignal<Vec<Project>>`；`provide_context` |
| `useChapterStore` | `chapters`, `currentChapterId`, `liveWordCount` | `setChapters`, `setCurrentChapter`, `add/update/delete`, `reorderChapters`, `setLiveWordCount` | `RwSignal<Vec<Chapter>>` + `current_chapter_id`；live 字数单独 signal |
| `useCharacterStore` | `characters` | `set/add/update/delete`, `add/update/removeRelation`, `getCharacterById` | `RwSignal<Vec<Character>>`；关系写回需级联清理 |
| `useItemStore` | `items` | `set/add/update/delete`, `add/removeItemRelation` | 同上 |
| `useCreditStore` | `creditTransactions` | `set/add/update/delete` | 同上 |
| `useLocationStore` | `locations` | `set/add/update/delete`；删除时清关系 | 同上 |
| `useEventStore` | `events` | `set/add/update/delete` | 同上 |
| `useForeshadowStore` | `foreshadows` | `set/add/update/delete`, `getActive/Overdue/Warning`、`getForeshadowThreshold` | 同上 + 纯函数阈值 |
| `useEarmarkStore` | `earmarks` | `set/add/update/delete`, `getByChapter/Foreshadow/Type`, `link/unlink` | 同上 |
| `useAnnotationStore` | `annotations` | `set/add/update/delete`, `getByChapter` | 同上 |
| `useOutlineStore` | `nodes` | `set/add/update/delete`, `getTree` | 同上 |
| `useTimelineStore` | `events` | `set/add/update/delete` | 同上 |
| `useNoteStore` | `notes` | `set/add/update/delete` | 同上 |

### 3.2 其余 store

| Store / 文件 | 状态字段 | 持久化 key | 对应 Rust 建议 |
|---|---|---|---|
| `useStatsStore`（`data-core/src/stores/statsStore.ts`，63 行） | `todayWordCount`, `dailyGoal`, `lastWriteDate` | `novelmuse:stats` | `RwSignal` + localStorage；跨日归零逻辑保留 |
| `useReferenceStore`（`.../referenceStore.ts`，154 行） | `books`, `activeBookId`, `isOpen`, `processing` | 服务端 `/references` | `LocalResource<Vec<ReferenceBook>>`；`isOpen` 可并入 UI 状态 |
| `useOutlineNotepadStore`（`.../outlineNotepadStore.ts`，186 行） | `dataByProject: Record<projectId, {coreConflict, chapterDetails, sections, updatedAt}>` | `novel-outline-notepad:v1:{projectId}` | `RwSignal<HashMap<String, OutlineNotepadData>>` + localStorage |
| `useEditorStore`（`.../editorStore.ts`，22 行） | `editor: Tiptap Editor \| null` | 无 | **不建议 Rust 化**：作为 JS 桥句柄保存（`JsValue`/`send_wrapper`） |
| `usePanelOpenStore`（`apps/web/src/stores/panelOpenStore.ts`，793 行） | `keys`, `activeKey`, `previewKey`, `baseOpen`；上限 `MAX_OPEN_PANELS=5`（注释与实现） | `novelmuse.panelOpen.v1` | `RwSignal<PanelOpenState>` + localStorage；命令式单例 `getPanelNavigation()` 用全局句柄 |
| `useThemeStore`（`apps/plugins/shared/ui-kit/src/themeStore.ts`，366 行） | `theme`（5 档）、`mode`（light/dark）、字体覆盖 `ui/reading/display` | `novelmuse:theme`、`novelmuse:fonts`、（typography 另有 `typography.settings`） | `RwSignal` + 写 `<html data-theme class=dark style=color-scheme>` + localStorage |
| `useChapterJumpStore`（`manual/workbench/web/stores/chapterJumpStore.ts`，25 行） | `jumpSignal`, `jumpAnchor` | 无 | `RwSignal<u32> + Option<String>`；跨组件跳转 |
| `useEntityDetectionPrefs`（`manual/.../entityDetectionPrefs.ts`，57 行） | `itemAutoDetect` | `nm.manual.entityDetection.itemAutoDetect` | `RwSignal<bool>` + localStorage |
| `useAIRedstoneStore`（`auto/workbench/stores/aiRedstoneStore.ts`，239 行） | `features`（9 个布尔）、`allFrozen`、`pendingAbortControllers: Map` | 无（会话内） | `RwSignal<AIFeatures>` + `AbortController`（web-sys） |
| `useAIStore`（`auto/workbench/stores/aiStore.ts`，278 行） | `config`（baseUrl/apiKey/model/provider/温度…）、5 个 LRU 缓存 | 无（配置走 `/ai/config`） | `RwSignal<AIConfig>` + `HashMap` 缓存 |
| `useChatHistoryStore`（`auto/workbench/stores/chatHistoryStore.ts`，170 行） | `histories: Record<key, {messages, updatedAt}>`；30 天 TTL、最多 100 条/键、thinking 不落盘 | `novelmuse_chat_histories` | `RwSignal` + localStorage（或 IndexedDB）；防抖落盘 |
| `useWorkspaceStore`（`auto/workbench/stores/workspaceStore.ts`，211 行） | `tabs`, `active`, `previewKey`, `paneOpen`, `paneWidth`, `mru` | `novelmuse:workspace:ai`（`persist` 中间件） | `RwSignal` + localStorage；仅 auto 模式 |
| `cascadeCleanFlag`（`data-core/src/stores/cascadeCleanFlag.ts`，29 行） | `active` 模块级标记 | 无 | 全局 `AtomicBool` / 上下文标志 |

---

## 4. API 端点清单

### 4.1 合同与模型文件

- 前端实体模型：`packages/shared/src/index.ts`（642 行）——`Project`(57)、`Chapter`(74)、`Character`(91)、`Item`(128)、`CreditTransaction`(196)、`Location`(264)、`StoryEvent`(307)、`Foreshadow`(321)、`Earmark`(371)、`ReferenceBook`(406)、`Annotation`(423)、`OutlineNode`(463)、`TimelineEvent`(483)、`Note`(497)、`WritingStats`(508)、`Snapshot`(518)、`AIConversation/Messages`(528+)、`NovelBrief`(38) 等。
- Rust 实体/请求响应模型：`apps/server-rs/crates/domain/src/<feature>.rs`（每模块内联 `Row` / `Body` / 响应结构）。
- AI 合同：`apps/server-rs/crates/ai-api/src/<feature>.rs`；前端 DTO 在 `apps/web/src/services/api/aiConfigService.ts`（283 行）。
- 统一响应：成功 `{ "data": ... }`，错误 `{ "error": { "code", "message" } }`（`apiClient.ts:326-332`、`web-rs/src/services/api.rs:48-101`）。

### 4.2 领域实体（Rust 已实现）

> 调用方若未特别注明，均来自 `apps/plugins/shared/data-core/src/data/databaseService.ts` 的泛型 CRUD（`ENTITY_API_MAP`，104-120 行）与 `syncService.ts`。

| Feature | 方法 + 路径 | Rust 模块 | 前端调用方 / 备注 |
|---|---|---|---|
| Projects | `GET/POST /api/projects`；`GET/PUT/DELETE /api/projects/{id}` | `domain/projects.rs:16-20` | `BookshelfPage.tsx:173,265,272,315`、`ProjectLayout.tsx:260`、`ProjectIndexPage.tsx:40`；模型 `Project` |
| Chapters | `POST /api/chapters`；`GET/PUT/DELETE /api/chapters/{id}`；`POST /api/chapters/{id}/restore`；`PUT /api/chapters/{id}/reorder`；`GET /api/chapters/projects/{pid}`；`GET /api/chapters/projects/{pid}/count`；`GET/DELETE /api/chapters/projects/{pid}/trash`；`DELETE /api/chapters/{id}?hard=true` | `domain/chapters.rs:17-31` | `databaseService.ts:336-395`、`BookshelfPage.tsx:205`、`ProjectIndexPage.tsx:101`、`web-rs` 已接 list |
| Characters | `GET/POST /api/characters`；`GET/PUT/DELETE /api/characters/{id}`；`GET /api/characters/projects/{pid}`；`GET /api/characters/search`；`POST /api/characters/merge-similar`；`POST /api/characters/{id}/merge/{target}`；`POST /api/characters/{id}/relations`；`DELETE /api/characters/{id}/relations/{target}` | `domain/characters.rs:24-44` | `databaseService.ts:401-446`、`CharacterManager.tsx`；模型 `Character` |
| Items | `GET/POST /api/items`；`GET/PUT/DELETE /api/items/{id}`；`GET /api/items/projects/{pid}` | `domain/items.rs:20-24` | `databaseService.ts:467-470`；模型 `Item` |
| Credits | `GET /api/credits/projects/{pid}`；`POST /api/credits`；`GET/PUT/DELETE /api/credits/{id}` | `domain/credits.rs:31-35` | `databaseService.ts:481-484`；`CreditLedger.tsx` |
| Locations | `GET /api/locations/projects/{pid}`；`POST /api/locations/assign-coords`；`POST /api/locations`；`GET/PUT/DELETE /api/locations/{id}` | `domain/locations.rs:25-32` | `databaseService.ts:495-507`；`LocationManager.tsx`、`StoryMap.tsx` |
| Events | `GET /api/events/projects/{pid}`；`POST /api/events`；`GET/PUT/DELETE /api/events/{id}` | `domain/events.rs:20-24` | `databaseService.ts:528-531` |
| Foreshadows | `GET /api/foreshadows/projects/{pid}`；`GET .../active`；`GET .../overdue`；`POST /api/foreshadows`；`GET/PUT/DELETE /api/foreshadows/{id}` | `domain/foreshadows.rs:28-45` | `databaseService.ts:542-545`；`ForeshadowManager.tsx` |
| Earmarks | `GET /api/earmarks/projects/{pid}`；`POST /api/earmarks`；`GET/PUT/DELETE /api/earmarks/{id}` | `domain/earmarks.rs:25-29` | `databaseService.ts:556-559` |
| Annotations | `GET /api/annotations/projects/{pid}`；`POST /api/annotations`；`GET/PUT/DELETE /api/annotations/{id}` | `domain/annotations.rs:36-45` | `databaseService.ts:570-573`；编辑器批注 |
| Outline | `GET /api/outline/projects/{pid}`；`POST /api/outline`；`GET/PUT/DELETE /api/outline/{id}` | `domain/outline.rs:27-31` | `databaseService.ts:584-587`；`OutlineManager.tsx` |
| Timeline | `GET /api/timeline/projects/{pid}`；`POST /api/timeline`；`POST /api/timeline/dedupe`；`GET/PUT/DELETE /api/timeline/{id}` | `domain/timeline.rs:31-36` | `databaseService.ts:598-614`；`TimelineView.tsx` |
| Notes | `GET /api/notes/projects/{pid}`；`POST /api/notes`；`GET/PUT/DELETE /api/notes/{id}` | `domain/notes.rs:23-27` | `databaseService.ts:635-638`；`NoteManager.tsx` |
| References | `GET /api/references/projects/{pid}`；`POST /api/references`；`GET/PUT/DELETE /api/references/{id}` | `domain/references.rs:23-30` | `referenceStore.ts:57,77,106,123,141`；`ReferenceReader.tsx` |
| Snapshots | `GET /api/snapshots/chapters/{chapter_id}`；`POST /api/snapshots`；`GET/DELETE /api/snapshots/{id}` | `domain/snapshots.rs:29-37` | `databaseService.ts:713-715`、`EditorPage.tsx:511`、`useEditorInstance.ts:131`；⚠ 泛型 `loadSnapshots(projectId)` 打 `GET /snapshots?projectId=`，与 Rust 路由不匹配，**待确认**是否死路径 |
| Stats | `GET /api/stats/projects/{pid}`；`GET .../summary`；`POST /api/stats`；`DELETE /api/stats/{id}` | `domain/stats.rs:30-36` | `databaseService.ts:646-695`；`WritingDashboard.tsx`；summary 目前无 UI 调用（**待确认**） |
| Search | `POST /api/search` | `domain/search.rs:84` | **前端 0 调用点**（`CommandPalette` 只搜本地 store）→ 待确认是否暂不迁 |
| Credits 合并/地点坐标 | 见 Characters / Locations | 同上 | — |

### 4.3 AI 端点（Rust 已实现）

| Feature | 方法 + 路径 | Rust 模块 | 前端调用方 |
|---|---|---|---|
| 配置 | `GET/POST /api/ai/config`；`POST /api/ai/config/test`；`GET /api/ai/models` | `ai-api/config.rs:30-32` | `aiConfigService.ts:261-282`、`AIConfigPanel.tsx`、`aiClient.ts:160,202` |
| 对话 | `POST /api/ai/chat`；`POST /api/ai/chat-stream`（SSE） | `ai-api/chat.rs:51-52` | `chatService.ts:67,118,171`、`ChatPanel.tsx:1137`、`AiChatPanel.tsx:213` |
| 扫描/提取 | `POST /api/ai/scan`；`POST /api/ai/scan-timeline-stream`（SSE）；`POST /api/ai/extract-events-stream`（SSE） | `ai-api/scan.rs:38-40` | `scanService.ts:136,193,372`、`aiCapabilityProvider.ts:151,257`、`useAutoEntityDetection.ts` |
| 幽灵文本 | `POST /api/ai/ghost` | `ai-api/ghost.rs:31` | `useGhostText.ts:177` |
| 风格/节奏 | `POST /api/ai/analyze-style`；`POST /api/ai/analyze-rhythm`；`POST /api/ai/analyze-timeline` | `ai-api/analysis.rs:33-37` | `styleService.ts:164`、`rhythmService.ts:113`、`StyleAdvisor.tsx` |
| 一致性/大纲 | `POST /api/ai/check-outline`；`POST /api/ai/check-consistency` | `ai-api/analysis.rs:33-34` | `ChatPanel.tsx:1075`、`OutlineCheckModal.tsx` |
| 生成 | `POST /api/ai/generate-character`；`POST /api/ai/generate-plot` | `ai-api/generate.rs:27-28` | `CharacterManager.tsx:324` |
| 网关 | `POST /api/ai/gateway` | `ai-api/gateway.rs:32` | `aiCapabilityProvider`（间接） |
| 技能 | `GET /api/ai/skills`；`GET /api/ai/skill-market`；`GET /api/ai/skill-library`；`POST /api/ai/skill-library/install`；`DELETE /api/ai/skill-library/{id}`；`GET /api/ai/skill-targets`；`GET /api/ai/skill-targets/{agentId}`；`PUT .../toggle`；`PUT .../toggle-all` | `ai-api/skills.rs:172-183` | `skillRegistry.ts:89`、`skillLibrary.ts:99-147`、`AgentSkillsPanel.tsx` |

### 4.4 插件与宿主端点（**Rust 不实现，代理到 Bun sidecar**）

| 路径 | Rust 处理 | 插件实现 |
|---|---|---|
| `GET /api/health` | `server/src/main.rs:126` | 返回插件状态（`main.rs:203`） |
| `/api/plugins`、`/api/plugins/*` | `plugin-host/src/lib.rs:68-70` 全量代理；未启动返回 503 | 各插件 `server/index.ts` |
| `/api/plugin-manager`、`/api/plugin-manager/*` | `plugin-host/src/lib.rs:72-74` 代理 | `apps/server/src/plugin/manager.ts` |
| `/api/plugins/bookscan/*` | 代理 | `apps/plugins/manual/novel.bookscan/server/index.ts:449` |
| `/api/plugins/publish/*` | 代理 | `apps/plugins/manual/publish/server/index.ts:516`；前端 `publish/web/api.ts:106-153` |
| `/api/plugins/typography/settings` | 代理 | `apps/plugins/shared/typography/server/index.ts:56`；前端 `typography/web/index.tsx:109-144,314-328` |
| `/api/plugins/worldbuilding` | 代理 | `apps/plugins/manual/worldbuilding/src/server/index.ts:86`；前端 `worldbuilding/src/web/index.tsx:37,62,143` |
| `/api/plugins/autowrite/*` | 代理 | `apps/plugins/auto/novel.autowrite/server/index.ts:41`；前端 `pipelineSession.ts:188`、`memorySession.ts:55,66`、`DiscussionTimelinePanel.tsx:39`、`AutoWriteWorkbench.tsx:747`、`discussionSession.ts:42` |
| `/api/plugins/autowrite/chapters/health` | 代理 | `ChapterHealthPanel.tsx:50` |

---

## 5. 插件 Web 面清单

### 5.1 七个 Web 入口

| 插件 id | 入口文件 | 行数 | 注册的扩展点 | 依赖的宿主 UI | 迁移难度 |
|---|---|---:|---|---|---|
| `novel.manual.workbench` | `apps/plugins/manual/workbench/web/index.tsx` | 161 | `registerProjectPanel × 13`（`panels.tsx`）；`registerBuiltinPanel('chapters')`；`registerBuiltinPanel('ai-chat')`；`registerBottomPanelSection('quick-phrase')`；`registerCapability × 3`（ai.scan / ai.timelineExtract / ai.quickPhrases）；公开导出 `ChapterEditor` / `EditorPage` / `preload()` | `ProjectLayout` 候选池、`DockShell` 面板宿主、`DocTabs`、底部面板、`panelOpenStore`、kernel 惰性路由、`data-core` stores、`ui-graph`、`ui-kit` | **极高**（≈26k 行 + Tiptap + 图谱 + 地图） |
| `novel.auto.workbench` | `apps/plugins/auto/workbench/web/index.tsx` | 191 | `registerProjectPanel × 8`；`registerWorkbench({modes:['auto']})`；`registerCapability × 3`；`ctx.effect` 注册本地数据清理 | `ProjectLayout` auto 分支（`WorkbenchDef` 槽）、`DockShell`（auto 分支不渲染，**消费点待确认**）、`AutoWriteWorkbench` | **极高**（≈13k 行 + SSE + 图谱） |
| `novel.publish` | `apps/plugins/manual/publish/web/index.tsx` | 52 | `registerProjectPanel`（发布中心）；`registerSettingsSection`（plugins 分类）；`registerCommand` | `DockShell` 面板、`PluginSettingsSections`、`CommandPalette` | 中 |
| `novel.bookscan` | `apps/plugins/manual/novel.bookscan/web/index.tsx` | 26 | `registerCommand`（打开拆书页扫榜导入区，`nm:bookscan:open` 事件） | `CommandPalette`；实际 UI 在 `ReferenceReader.tsx` | 低（入口）/ 中（UI 在 ReferenceReader） |
| `novel.autowrite` | `apps/plugins/auto/novel.autowrite/web/index.tsx` | 67 | `registerSkillIcons`（21 个技能图标） | 技能栏/技能选择器（`data-core/skills`、`ChatPanel`） | 低（Web 面）；服务端很重 |
| `novel.typography` | `apps/plugins/shared/typography/web/index.tsx` | 419 | `registerProjectPanel`（字体排版）；`registerSettingsSection`（general 分类）；`registerCommand`（循环字号） | `DockShell` 面板、`PluginSettingsSections`、`CommandPalette`、`ui-kit/themeStore` | 中（样式注入 + 全局 CSS 变量） |
| `novel.worldbuilding` | `apps/plugins/manual/worldbuilding/src/web/index.tsx` | 158 | `registerProjectPanel`（势力）；`registerCommand`；`registerEditorExtension`（势力名高亮）；`registerSelectionAction`（选区建势力） | `DockShell` 面板、`CommandPalette`、Tiptap 编辑器扩展、选区菜单 | 低–中（示例量级） |

### 5.2 手写台子面板（`panels.tsx`，101 行；注册 13 个）

| key | 组件文件 | 行数 | 职责 | 批次 | 风险 |
|---|---|---:|---|---|---|
| `reference` | `web/editor/ReferenceReader.tsx` | 288 | 参考书/拆书/扫榜导入 | F4 | 中（文本分章、AI 拆书） |
| `notes` | `web/notes/NoteManager.tsx` | 276 | 笔记 CRUD | F4 | 低 |
| `stats` | `web/stats/WritingDashboard.tsx` | 325 | 写作统计仪表盘 | F4/F7 | 中（图表） |
| `outline` | `web/outline/OutlinePage.tsx` → `OutlineManager.tsx` | 5 + 710 | 网文大纲模板 + 自由分区；localStorage | F4 | 低–中 |
| `timeline` | `web/timeline/TimelinePage.tsx` → `TimelineView.tsx` / `TimelineFlowChart.tsx` | 5 + 434 + 419 | 时间线视图/流程图 | F4/F7 | 中 |
| `characters` | `web/knowledge/CharacterManager.tsx` | 586 | 角色 CRUD、合并、关系、AI 生成 | F5 | 高（EntityForm 989 行） |
| `locations` | `web/knowledge/LocationManager.tsx` + `LocationRelationsEditor.tsx` | 272 + 247 | 地点 CRUD/关系 | F5 | 中 |
| `foreshadows` | `web/foreshadow/ForeshadowManager.tsx` + `EarmarkDialog.tsx` | 301 + 277 | 伏笔/书角 | F5 | 中 |
| `items` | `web/knowledge/ItemManager.tsx` + `ItemGraph.tsx` | 470 + 625 | 物品 CRUD/流转图 | F5/F7 | 高 |
| `credits` | `web/knowledge/CreditLedgerPanel.tsx` → `CreditLedger.tsx` | 89 + 716 | 系统积分流水/结余 | F5 | 中 |
| `relationGraph` | `web/knowledge/RelationGraph.tsx` | 688 | 角色/物品/地点关系图（xyflow + force） | F7 | **极高** |
| `storyMap` | `web/knowledge/StoryMap.tsx` + `flatMap.ts` / `mapProjection.ts` | 1029 + 341 + 41 | 自绘世界地图（canvas/SVG，**非 Leaflet**） | F7 | **极高** |
| `export` | `web/export/ExportDialog.tsx` + `services/data/exportService.ts` | 172 + 239 | 导出书稿 | F5 | 中（格式化/批注剥离） |

### 5.3 编辑器子模块（手写台，F3 核心）

| 文件 | 行数 | 职责 |
|---|---:|---|
| `web/editor/ChapterEditor.tsx` | 175 | 路由入口：设置当前章节，纠正失效 URL 一次 |
| `web/editor/EditorPage.tsx` | 811 | 编辑页布局：Tiptap `EditorContent`、标题/元信息、选区菜单、伏笔警告、风格建议、面板栏、快捷键、GSAP |
| `web/editor/hooks/useEditorInstance.ts` | 568 | 创建 Tiptap 实例、扩展装配、自动保存、快照、字数、AI 扩展、插件扩展注册 |
| `web/editor/hooks/usePageView.ts` | 499 | A4 稿纸分页（CSS columns + zoom + 翻页坐标） |
| `web/editor/hooks/useGhostText.ts` | 295 | 停笔 1500ms → `POST /ai/ghost`；接受/丢弃 |
| `web/editor/SelectionMenu.tsx` | 562 | 选区气泡菜单 + 插件选区动作 |
| `web/editor/FindReplaceBar.tsx` | 353 | 查找替换 |
| `web/editor/PluginEditorToolbar.tsx` | 85 | 插件工具栏条目 |
| `web/editor/EditorPanelRail.tsx` | 51 | 编辑器内面板栏 |
| `web/editor/annotationBlocks.ts` | 289 | 批注块序列化/渲染 |
| `web/editor/jumpHighlight.ts` | 412 | 从时间线跳到正文并高亮 |
| `web/editor/extensions/*` | 168+236+90+29+110+75+154 | 批注、批注块、自定义高亮、GhostText、JumpHighlight、LeadCharacterHighlight |
| `web/editor/chapterMeta.ts` / `externalContent.ts` / `utils/chapter.ts` / `utils/openChapter.ts` | 129 / 39 / 32 / 51 | 章节元信息、外部内容事件、章节工具 |
| `web/editor/panels/QuickPhrasePanel.tsx` / `StyleAdvisor.tsx` / `quickPhraseHeuristic.ts` | 343 / 113 / 74 | 快捷短语、风格建议 |
| `web/hooks/useAutoEntityDetection.ts` / `useEntityChapterSync.ts` / `useLatestChapterPolling.ts` / `useScanProcessors.ts` | 898 / 255 / 669 / 891 | 自动实体识别/同步/轮询/扫描处理器 |

### 5.4 AI 工作台子面板（`auto/workbench`）

| 文件 | 行数 | 职责 | 风险 |
|---|---:|---|---|
| `web/discuss/AutoWriteWorkbench.tsx` | 1465 | auto 模式三栏工作台：交流流/世界状态/正文；分隔条；SSE 接线 | 高 |
| `web/discuss/ChatPanel.tsx` | 1617 | 多智能体对话、SSE、Markdown/DOMPurify、技能/工具/Agent、大纲填入 | 高 |
| `web/discuss/services/chatService.ts` / `sseStream.ts` / `aiClient.ts` | 294 / 75 / 245 | `/ai/chat`、`/ai/chat-stream` SSE、AI 配置 | 高 |
| `web/discuss/OutlineFillDialog.tsx` / `OutlineCheckModal.tsx` / `ContinueWriteModal.tsx` | 522 / 177 / 165 | AI 大纲/一致性/续写弹窗 | 中 |
| `web/pipeline/PipelineGraphPanel.tsx` | 1007 | 7 阶段流水线图谱 + SSE + 闸门决策 | **极高** |
| `web/pipeline/ChapterPlanGraphPanel.tsx` | 552 | 本章计划图谱 | 高 |
| `web/memory/MemoryGraphPanel.tsx` | 542 | 记忆审计图谱 | 高 |
| `web/entities/EntityOverviewPanel.tsx` + `services/scanService.ts` | 180 + 582 | 实体总览 + 扫描 | 高 |
| `web/health/ChapterHealthPanel.tsx` + `HealthScatter.tsx` | 411 + 125 | 章节体检（`plugins/autowrite/chapters/health`） | 中 |
| `web/skills/AgentSkillsPanel.tsx` / `AgentSkillList.tsx` / `SkillLibraryPanel.tsx` / `SkillSwitch.tsx` | 512 / 191 / 46 / 86 | 技能库/智能体开关 | 中 |
| `web/manuscript/ManuscriptPanel.tsx` | 241 | 正文只读 | 低 |
| `web/pipeline/PipelinePanel.tsx` | 762 | ⚠ 文件头自述「已停用，仅测试在用」 | 死代码（待拍板） |

### 5.5 共享图元/UI 库

| 包 | 文件 | 行数 | 内容 | 风险 |
|---|---|---:|---|---|
| `ui-graph` | `GraphShell.tsx` | 454 | xyflow 画布、Controls/MiniMap、2D/3D 切换、`html-to-image` 懒加载导出 | 高 |
| | `Graph3D.tsx` | 701 | three.js + OrbitControls + d3-force-3d + Canvas Sprite 标签 | **极高** |
| | `BubbleNode/EntityNode/StageNode/enhancedEdges` | 219/175/214/386 | 自定义节点/边 | 高 |
| | `forceLayout.ts` / `useForceLayout.ts` | 179 / 217 | 确定性力导向布局 | 中 |
| `ui-kit` | `themeStore.ts` | 366 | 主题/明暗/字体 | 中 |
| | `ToastProvider.tsx` / `ErrorBoundary.tsx` / `errors.ts` | 358 / 373 / 312 | Toast/错误边界/错误分类 | 中 |
| | `aiBars.tsx` | 536 | 快捷语/技能选择栏（纯展示） | 中 |
| | `primitives/*` | 约 1,150 | ApprovalCard/PromptBar/Signal/StreamingText/TaskRow/ThinkingTrace/ToolChip | 低–中 |
| | `gsap.ts` / `useGlassRipple.ts` / `safeConfirm.ts` | 178 / 63 / 15 | 动效/涟漪/确认框 | 中（GSAP） |

---

## 6. 高风险项

| # | 风险 | 证据（文件） | 影响 | 建议 |
|---|---|---|---|---|
| H1 | **Tiptap/ProseMirror 编辑器** | `manual/workbench/web/editor/*`（`useEditorInstance.ts` 568、`EditorPage.tsx` 811、`SelectionMenu.tsx` 562）、扩展 7 个 | 内容编辑、IME、选区、撤销、批注 NodeView、A4 分页、GhostText 全靠它 | 按架构文档 F3：**先做 JS 桥**（Rust 持有编辑器句柄，Tiptap 继续以 JS 运行），不要直接重写 ProseMirror |
| H2 | **dockview 停靠系统** | `DockShell.tsx` 1158、`DocTabs.tsx` 925、`dock/*`；依赖 `dockview@8.4.0` | 标签堆叠、悬浮组、拖拽落点、Splitter、分屏、portal 渲染 | 先冻结**交互契约**（`dock/types.ts` 已是契约层）；Rust 侧建议自研最小停靠内核或保留 JS dock 宿主（iframe/Web Component）。不要逐行移植 dockview |
| H3 | **关系图/图谱（xyflow + three + d3-force-3d）** | `RelationGraph.tsx`、`ItemGraph.tsx`、`LocationGraph.tsx`、`PipelineGraphPanel.tsx`、`MemoryGraphPanel.tsx`、`GraphShell.tsx`、`Graph3D.tsx` | 交互复杂、three 打包 1.18MB、Canvas/SVG/WebGL | F7 独立批次；2D 先做 SVG/Canvas 替代，3D 可延后或保留 WebGL JS 模块 |
| H4 | **地图（自绘，不是 Leaflet）** | `StoryMap.tsx` 1029、`flatMap.ts` 341、`mapProjection.ts` 41；全仓无 `leaflet` import | 地图生成、经纬度投影、缩放/平移、角色/事件标记 | 用 Canvas/SVG 重写渲染层；先迁数据与投影纯函数（可单测） |
| H5 | **GSAP / 动画** | `LandingPage.tsx`、`EditorPage.tsx`、`AddBookModal.tsx`、`ui-kit/gsap.ts`、`ToastProvider.tsx`；`@gsap/react` | 入场、滚动触发、弹窗、Toast | 优先 CSS/WAAPI 替代；保留降级（`prefers-reduced-motion`） |
| H6 | **插件运行时（动态第三方插件）** | `plugin/host.ts`、`main.tsx:82-110`、`apps/plugins/local/`、`docs/architecture/frontend-rust-rewrite.md §6` | 第三方插件是 React/TS，无法编译进 WASM | **必须保留 iframe 插件宿主 + postMessage 协议**；内置 7 个 Web 面全 Rust，动态插件走兼容层 |
| H7 | **AI SSE 流** | `chat-stream`、`scan-timeline-stream`、`extract-events-stream`；`chatService.ts`、`scanService.ts`、`aiCapabilityProvider.ts` | 流式解析、Abort、错误恢复 | `gloo-net` + `web_sys::ReadableStream`；先写统一 SSE 解析器并做端到端对拍 |
| H8 | **自动同步引擎** | `syncService.ts` 428、`databaseService.ts` 895 | 项目切换竞态、批量删除保护、软删回收站、级联清理 | 行为基准不可改；建议先写 Rust 版对拍测试（尤其 A→B 快速切换、POST 未完成即删除） |
| H9 | **本地持久化与迁移** | 26 个 localStorage key（见 §3.2） | 刷新丢项目、草稿、打开面板、主题、聊天历史 | Rust 侧统一 `storage` 模块，键名逐字保留；F1 前先做 key 兼容测试 |
| H10 | **Markdown/HTML 安全渲染** | `ChatPanel.tsx`（`react-markdown` + `DOMPurify`） | AI 输出渲染/XSS | Rust 需等价 sanitizer；不能降级为直接 `innerHTML` |
| H11 | **Electron 桌面能力** | `UpdateSection.tsx`、`types/desktop-api.d.ts` | 更新器/文件系统 | F9 随 Tauri 重做，前端只保留接口抽象 |
| H12 | **auto 工作台与 DockShell 的关系不明** | `ProjectLayout.tsx:426-434`、`auto/workbench/web/index.tsx:78-92` | 8 个 auto 面板可能无消费点 | 迁移前需产品/代码 owner 确认；否则 F8 可省去这 8 个面板的 Rust 化 |

---

## 7. 建议的并行切分

> 协调者仍独占 `apps/web-rs/src/app.rs`、`services/api.rs`、`components/mod.rs`、`Cargo.toml`（沿用 `frontend-rust-rewrite.md §7`）。

| 轨道 | 批次 | 负责范围 | 依赖/前置 |
|---|---|---|---|
| A 壳层 | F1 | `ProjectLayout`/`DockShell`/`DocTabs`/`PanelMenu`/`panelSections`/`bottomSections`/`statusBar`/`panelOpenStore`/`themeStore`/`CommandPalette`/`Toast` | **先裁决 H2（dockview 策略）**；其余轨道等它的 `PanelHost` 接口 |
| B 书架+设置骨架 | F1/F2 | `BookshelfPage`/`BookCard`/`BookCover`/`AddBookModal`/`ProjectIndexPage`/`SettingsPage` 通用分类 | 仅依赖 `api.rs` + `models.rs`，可与 A 并行 |
| C 编辑器 | F3 | `ChapterEditor`/`EditorPage`/Tiptap 桥/扩展/分页/GhostText/选区菜单 | **最早启动**的 spike（H1），产出一份桥接契约 |
| D 资料面板 A | F4 | 参考书/笔记/统计/大纲/时间线 | 依赖 C 的编辑器事件（跳转高亮）与数据层 |
| E 资料面板 B | F5 | 角色/地点/物品/伏笔/系统积分/批注/导出 | 依赖数据层；实体 CRUD 可独立并行 |
| F AI | F6 | AI 配置/对话/SSE/技能/插件管理 | 依赖 C 的编辑器句柄（「应用到正文」）、A 的面板宿主 |
| G 可视化 | F7 | 关系图/物品图/地点图/地图/3D/图表 | 独立批次，但体量大，建议单独 owner |
| H 插件 UI | F8 | Rust 注册表 + 7 个 Web 面 + iframe 动态插件宿主 | 依赖 A 的面板/设置/命令宿主；H6 需架构先行 |
| I 桌面 | F9 | Tauri 外壳/更新器 | 最后 |

**推荐并行起点（互不阻塞）**：B（书架/设置）、C（编辑器桥 spike）、H（插件注册表骨架）可同时开工；A 的接口冻结后再开 D/E/F；G 由独立 owner 从第 1 周开始做数据/布局纯函数迁移。

---

## 8. 待确认清单

1. 「26 个插件 Web 入口」是否应理解为「26 个运行时插件、其中 7 个有 Web 面」？（建议按后者写入迁移范围。）
2. auto 模式下 `registerProjectPanel × 8` 是否还有实际渲染消费点（`ProjectLayout` auto 分支不渲染 `DockShell`）。
3. `Search`（`POST /api/search`）当前无前端调用，是否纳入本期迁移。
4. `Snapshots` 泛型读取 `GET /snapshots?projectId=` 与 Rust 路由 `/snapshots/chapters/{id}` 不一致，是否存在兼容别名或死路径。
5. `Stats summary` 已有 Rust 路由与前端 service，但无 UI 调用；是否保留。
6. `ChatRail` 扩展点在 Dock 重构后无宿主消费点（`auto/workbench/web/index.tsx:23-27` 注释自述），Rust 注册表是否保留。
7. `PipelinePanel.tsx`（762 行）文件头自述「已停用，仅测试在用」，是否物理删除。
8. `apps/web/src/plugins`（历史路径，现不存在；旧 React 插件清单）中 `novel.autowrite` 的 `webEntry` 在 `plugin.json` 中缺失（仅 `web.inject`），当前靠目录 glob 挂载；Rust 清单应以目录为准还是补 manifest。
9. 第三方动态插件（`apps/plugins/local/`）的 iframe 协议是否在 F8 同期设计，还是先冻结宿主接口。
10. `react-markdown`/`DOMPurify` 的 Rust 等价物尚未选型（`pulldown-cmark` + `ammonia` 候选，需安全评审）。

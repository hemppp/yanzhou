# 前端 Rust/WASM 重写（Leptos）

> 日期：2026-12-09
> 决策：用户要求「全部重写前端」，与后端 Rust 化保持一致。
> 约束：**所有改动不提交**；保留运行时动态插件能力（插件 Web 面见 §6）。

---

## 1. 目标与范围

把 `apps/web`（React 19 + TypeScript，约 1.8 万行）与 `apps/plugins/*/web`（React，约 4.7 万行）迁移到 Rust/WASM：

- 新前端：`apps/web-rs`（Leptos 0.8 CSR + leptos_router）。
- 后端：继续使用 `apps/server-rs`（Rust），API 合同不变。
- 桌面端：后续用 Tauri 2 替换 Electron（`apps/desktop-tauri`），复用同一份 `web-rs/dist`。
- 迁移期间 `apps/web` 保留为参考实现，两者可并行构建；Rust server 通过 `WEB_DIST_PATH` 切换。

不在本次范围：Python agents 微服务、TS 插件服务端代码（仍由 Bun sidecar 运行）。

---

## 2. 技术栈

| 层 | 选型 |
|---|---|
| UI | Leptos 0.8（CSR）、`leptos_router` |
| 构建 | `cargo build --target wasm32-unknown-unknown` + `wasm-bindgen-cli 0.2.130` |
| HTTP | `gloo-net`（fetch），统一封装在 `src/services/api.rs` |
| 序列化 | serde / serde_json |
| 样式 | `apps/web-rs/tailwind.config.js` 继承 `apps/web` 主题，content 扫描 `apps/web-rs/src/**/*.rs`；`build.mjs` 调用 tailwindcss CLI 生成 `dist/assets/web-rs-tailwind.css` |
| 测试 | `cargo check --target wasm32-unknown-unknown`；UI 冒烟用 Playwright/浏览器预览（后续） |

> 工具链：需已安装 Rust（含 `wasm32-unknown-unknown` target 与 `wasm-bindgen`），并在 shell 中启用对应工具链（例如 `source <你的 rust-env.sh>` 或 `rustup target add wasm32-unknown-unknown`）。当前环境安装步骤见 `apps/web-rs/README.md`。

构建（先构建旧前端以提供样式/字体，再构建 web-rs；详见 `apps/web-rs/README.md`）：

```bash
pnpm --filter @novel/web build
node apps/web-rs/build.mjs
```

产物：`apps/web-rs/dist`。本地运行 Rust server：

```powershell
$env:WEB_DIST_PATH="G:\zhouyan\apps\web-rs\dist"
$env:DB_PATH="G:\zhouyan\.tmp\web-rs\novelmuse.db"
apps\server-rs\target\debug\novel-server-rs.exe
```

---

## 3. 目录与职责

```
apps/web-rs/
├── Cargo.toml
├── index.html
├── build.mjs
├── src/
│   ├── lib.rs            # wasm 入口（只做挂载，不改）
│   ├── app.rs            # 路由表（协调者维护）
│   ├── models.rs         # API 数据模型（按模块追加）
│   ├── services/
│   │   ├── mod.rs
│   │   └── api.rs        # fetch / 解包 / X-Project-Id（协调者维护）
│   ├── components/       # 跨页面 UI 原语（按钮/弹层/Toast/图标）
│   └── pages/            # 页面与面板
│       ├── landing.rs
│       ├── bookshelf.rs
│       ├── project.rs
│       ├── settings.rs
│       └── not_found.rs
└── dist/                 # 构建产物（不入库）
```

后续按功能拆 `src/features/{chapters,characters,...}`，每个 feature 一个目录，避免并行冲突。

---

## 4. 约定

1. **API**：成功 `{ "data": ... }`，错误 `{ "error": { "code", "message" } }`；字段 camelCase；时间戳毫秒。
2. **项目上下文**：项目级接口自动带 `X-Project-Id`；页面进入项目时调用 `services::set_current_project_id`。
3. **异步**：使用 `LocalResource` / `Action`；不要阻塞渲染；错误必须渲染为可见提示，不静默吞掉。
4. **样式**：优先复用 React 版的 Tailwind class 名与设计 token，保证视觉一致；新增 class 必须同步加入 Tailwind 扫描。
5. **组件**：页面私有组件留在页面文件；跨页复用才放 `components/`。
6. **禁止**：不要在 `web-rs` 中引用 React/TS 包；不要修改 `apps/web`（参考实现）；不要提交。

---

## 5. 分批计划

> 说明：下表为迁移期批次记录（2026-12-09 起），后续批次追加在 §5 下方。**当前交付状态以 [`apps/web-rs/README.md`](../../apps/web-rs/README.md) 为准**；本表 F7–F9 行已按当前交付对齐。

| 批次 | 内容 | 状态 |
|---|---|---|
| **F0 骨架** | Leptos 工程、路由、API 客户端、落地页、书架列表/新建、项目壳、设置骨架 | 已完成（可运行；落地页/书架/新建作品/项目章节列表已实测） |
| **F1 壳层** | 顶栏面包屑 + 活动栏（分区/飞出标签）+ dockview 标签行 + 底部面板细条 + 状态栏 | 已完成（结构与 React `ProjectLayout` 一致） |
| **F2 书架完整** | 搜索、排序、封面、删除/重命名、空态、预取 | 已完成（搜索/排序/8 套程序化封面/新建/编辑/删除/空态） |
| **F3 编辑器** | 正文编辑器（先 JS 桥接 TipTap）、自动保存、字数、章节创建/切换 | 已完成（TipTap vanilla 桥接、120ms 防抖自动保存、切章重挂、字数同步） |
| **F4 面板 A** | 章节、大纲、时间线、笔记、参考书 | 已完成（含快照） |
| **F5 面板 B** | 角色、地点、物品、事件、伏笔、 earmarks、批注 | 已完成（含角色合并、地点分配坐标） |
| **F6 AI** | AI 对话、SSE、配置、技能库、插件管理、章节提案 | 已完成（提案确认会写入章节） |
| **F7 可视化** | 关系图（SVG 自绘力导向）、地图（自绘 SVG）、统计、积分、搜索、导出 | 已完成（见 `apps/web-rs/README.md` 与 `features/{graph,map,stats,credits,search,export}`） |
| **F8 插件 UI** | Rust 注册表 + 内置插件 Web 面迁移 + iframe 兼容动态插件 | 已完成（注册表/7 个 Web 入口描述/iframe 兼容层；插件总数口径 26，见 `plugins-inventory.md`） |
| **F9 桌面** | Tauri 2 壳、更新器、打包，替换 Electron | 已完成（`apps/desktop-tauri`：Tauri 2 为当前发布壳，更新器/打包已落地；未做项见其 README） |

每批完成标准：`cargo check` 通过；页面可交互；与 React 版关键流程一致；文档更新。

配套调研：

- `docs/architecture/frontend-port-inventory.md`：React 页面/组件/store/API/插件 Web 面的逐项迁移清单。
- `docs/architecture/frontend-editor-dock-bridge.md`：TipTap / dockview-core 的 JS 桥接设计与风险。

F0 实测：Rust server 托管 `apps/web-rs/dist`，落地页、书架（读取 + 新建）、项目壳（章节列表）均可访问；创建的作品能在书架回显。启动方式见 `apps/web-rs/README.md`。

第一批并行迁移（2026-12-09）实测：

- 书架：搜索/排序/8 套程序化封面/新建/编辑/删除。
- 创作台：章节栏（新建/切换/重命名/重排/回收站）+ TipTap 编辑器，输入后 120ms 防抖 `PUT /chapters/:id`，实测正文与 43 字字数落库；切章重挂编辑器避免写回旧章。
- 资料页签：大纲/时间线/笔记/参考书/快照/角色/地点/物品/事件/伏笔/书角/批注。
- 设置：通用/外观/AI 配置（`GET/POST /ai/config`）/插件管理（`/plugin-manager`，503 可见）/更新探测。
- 插件：Rust 注册表 + 7 个内置插件描述（现为 8 个，见 `builtin.rs`）+ iframe 动态插件兼容层骨架。

当前验证：`cargo check --target wasm32-unknown-unknown` 0 error（仅未接线项的 dead_code 警告）；`verify:web:rs` PASS（含 CSP、`nm-engine.js`、Tailwind 产物检查）。

第二批（2026-12-10）在并行：

- F1 壳层：dockview-core 桥接 + Rust `DockHost`（JS 回调捕获 `Owner` 后 `mount_to`，面板句柄存 thread_local，dispose 时 drop）。
- F6 AI：对话面板、章节提案、SSE 流（`chat-stream` / `scan-timeline-stream` / `extract-events-stream`）。
- F7：统计、积分、导出、搜索、关系图（SVG 自绘力导向）、自绘地图。
- F9：`apps/desktop-tauri` Tauri 2 壳（与 Electron 并存）。
- 设置补「安全」分区；落地页补编辑器预览卡片与远山装饰。

已由协调者完成：全局 Toast、Ctrl/Cmd+K 命令面板、CSP（含 `wasm-unsafe-eval`）、web-rs 专用 Tailwind 产物。

第二批实际落地（2026-12-10，子代理被中止后由协调者收尾）：

- **壳层**：`features/shell` 提供 `ResizableSidebar` / `ResizableDock`，宽度持久化；创作台为「章节栏（可拖）| 正文/页签 | AI 停靠栏（可开关、可拖）」三栏。
- **AI**：`features/ai`（`models` / `sse` / `chat`）+ `services::stream::post_sse`（fetch + ReadableStream 增量），实测 SSE 错误帧能正确落到消息气泡；`sse` 有 6 个纯函数单测。
- **数据面板**：统计（`stats`，12 枚成就）、积分（`credits`，按后端真实契约要求持有者/章节/枚举）、导出（`export`，本地 Markdown/TXT 下载）、搜索（`search`，联网搜索）。
- **可视化**：关系图（`graph`，SVG + 自写力导向，实测 4 节点 3 边）、世界地图（`map`，等距投影，实测 3 地点）。
- **设置**：新增「安全」分区，Web Crypto AES-256-GCM + PBKDF2 600k，密文写 IndexedDB（与旧版同库表），实测往返验证通过。
- **落地页**：补编辑器预览卡片与远山装饰。
- **插件注册表**：创作台页签由注册表驱动（13 个手写台面板 + 7 个插件描述），未实现面板显示明确占位。

第三批（2026-12-10）：

- **停靠壳层**：`js/dock.ts`（dockview-core vanilla）+ `features/shell/dock.rs`（`DockHost`、`open_panel`）。标签堆叠、关闭、拖出分屏、布局 JSON 持久化（`nm:web-rs:dock:*`）全部可用；左侧页签调 `open_panel` 按需打开。
- **AI**：章节提案 `ChapterProposalDialog` 已接入 SSE 的 `tool_result.entity`，确认后 `PUT /chapters/:id` 写库（实测 200）。
- **技能库**：`features/skills`（技能库/写作 agent/智能体三页签），手写台与 auto 各一个 key（`skill-library` / `skills`，避免注册表按 key 覆盖）。
- **Auto 工作台**：`features/auto` 8 个面板（流水线/讨论回看/本章计划/实体与设定/记忆审计/技能库/正文阅读/章节体检）；sidecar 未启动时统一 503 提示。
- **Tauri**：`src/updater/*`（manifest/semver/SHA-256/zip 防穿越/备份切换，17 个单测）+ `desktop_api.rs`（9 个 Tauri 命令 + `window.desktopAPI` 初始化脚本注入）+ `layout.rs`（userData 布局单源）+ `capabilities/main-remote.json`（127.0.0.1 远程源的 ACL）。

第四批（2026-12-10，界面布局对齐）：

- **壳层重写**：`shell-topbar`（返回 + 面包屑「项目名 / 章节名」+ 重写/夜间/设置）、`ActivityBar`（按 section 分组的图标竖栏 + 悬停飞出标签 + `aria-pressed`）、dockview 标签行、`BottomPanel`（28px 细条 + 展开区）、`StatusBar`（保存态/总字数/模式/时钟）。
- **图标**：`build-icons.mjs` 从 lucide-react 抽取路径数据生成 `src/components/icons.rs`（32 个），`Icon` 组件用 SVG 字符串注入，零运行时依赖。
- **CSS 修正**：React 版把 dockview 标签行 `display:none`（它自己另渲染标签行），web-rs 需要还原；同时补 `.dock-main` 尺寸上下文。
- **静态资源缓存**：Rust server 对 `WEB_DIST_PATH` 统一下发 `Cache-Control: no-cache`（产物文件名不带哈希，此前重新构建后样式不生效，已实际踩坑）。

第五批（2026-12-10，与 React 版逐项对拍 UI）：

用同一份 DB 同时跑 React（`apps/web/dist`，端口 3836）与 web-rs（端口 3834）做像素级对照，修正：

- **活动栏分组与顺序**：写作（章节 / AI 对话 / 字体排版）、资料（势力 / 参考书 / 笔记 / 大纲 / 时间线 / 角色 / 地点 / 伏笔 / 物品 / 系统积分 / 地图）、工具（发布中心 / 统计 / 关系图 / 导出）—— 与 React 实测 DOM 完全一致。
- **「章节」回归活动栏与标签**：此前被特殊过滤掉；React 里它是普通面板（`builtinPanel`），默认打开。
- **移除 React 不存在的面板**：手写台的「技能库」占位、bookscan 的「扫榜拆书（TODO）」占位（React 只注册命令）。
- **标签行右侧按钮**：`分屏`（addGroup + moveTo，实测拆出第二组）与 `+`（候选面板菜单），与 React 同位置。
- **中心标签名**：`编辑区`（React `DockShell.tsx:504` 的 title），不再是「正文」。
- **AI 面板**：标题条 33px（sparkles + 工具开关 + 智能体名 + 清空），底部工具条（拆书 + 「Enter 发送 · Shift+Enter 换行」），与 React `AiChatPanel` 一致。
- **图标**：`build-icons.mjs` 扩到 37 个 lucide 图标。

第六批（2026-12-10，功能补齐）：

- **编辑器增强**：`FindReplaceBar`（Ctrl+F，实测 1/1 匹配）、`SelectionMenu`（选区气泡：加粗/斜体/下划线/高亮/批注）、`GhostText`（停笔 1500ms 调 `/ai/ghost`，Tab 接受；无 key 静默）。JS 侧 `EditorHandle` 新增 find/replace/format/ghost 方法。
- **导出**：6 种格式（Markdown / HTML / 纯文本 / PDF 打印 / DOCX / EPUB-html）+ 「砚舟整包」`.yanzhou.json`（项目 + 12 类数据）；另有**按章文件夹导出**（见第十四批）。
- **插件面板**：发布中心（平台/预检/发布包/记录）、字体排版（字号/行高/字重/字距/颜色，实时写 CSS 变量）、势力（`/api/plugins/worldbuilding`，不可用时降级角色+标签）。
- **自动实体识别**：`features/detection`（`/ai/scan` → 候选列表 → 勾选写入角色/地点/物品/事件），默认关闭「保存后自动」；面板从标签行「+」打开（不进活动栏，保持图标集合与 React 一致）。
- **技能市场**：技能库面板新增第四页签（`/ai/skill-market`，已安装标记 + 安装）。
- **命令面板**：接入注册表的全部面板与插件命令（实测 25 条）。
- **编辑器面板响应式修复**：`render_panel` 的 editor 分支此前只在挂载时求值一次 `selected`，异步选中章节后不刷新。

第七批（2026-12-10，闭环最后几项）：

- **批注数据层**：选区菜单派发带 payload 的 `nm:selection-annotate`（text/from/to/chapterId/x/y）→ `AnnotationDialog`（说明必填、5 色选择）→ `POST /api/annotations`（type=custom，offset 用 ProseMirror 位置）。实测写入成功、`GET /api/annotations/projects/:id` 可回读。
- **Auto 写操作**：流水线 `start` / `advance`（SSE，带 `X-Project-Id` 的独立 SSE 客户端）/ `decision`（批准/打回必填批注/放弃）；记忆冲突裁决（采用/保留/丢弃 + 备注）。所有写操作后回读服务端真相，错误按后端 code 原样显示。
- **快捷短语**：底部面板展开区（角色 5 / 地点 3 / 物品 3 + 自定义，localStorage），点击插入光标处；细条计数随增删刷新，实测 7 条，与 React 版一致。
- 开发期发现的响应式 bug：编辑器面板 `render_panel` 只在挂载时求值 `selected`，异步选中章节不刷新 → 已改为响应式。

第八批（2026-12-10，收尾）：

- **Tauri 可实际构建**：`cargo build` 成功产出 `novel-desktop-tauri.exe`。修掉 MinGW 的
  `export ordinal too large`（`[lib] crate-type` 收窄为 `["rlib"]`，桌面端不需要 cdylib）。
- **编辑器章节头**：标题 + `N 字 · 最后修改 HH:MM · 本章 D{n} · 批注 N`（与 React EditorPage 一致）。
- **批注正文高亮**：JS `AnnotationHighlights` 扩展用 Decoration 渲染（不进文档/undo/onChange），
  Rust `AnnotationLayer` 拉取并跟随章节切换；实测正文出现 `nm-annotation` 标记（title=批注说明）。
- **Auto 专用工作台**：`AutoWorkbench` 三栏（对话 / 8 个看板 / 可编辑正文）+ 顶栏模式徽标 + 底部状态条；
  项目模式为 auto 时替换手写台壳（手写壳隐藏但保持挂载）。

第九批（2026-12-10，最后几项）：

- **A4 页面视图**：`PageView` 包裹 + `PageViewToggle`（章节头开关，偏好 `nm:web-rs:page-view`）。CSS 分栏分页（`column-width/column-fill`），纸面 + 页码 + 上一页/下一页 + PageUp/PageDown；页数由 `scrollWidth` 推算，500ms 轮询重算。实测纸面与页码正常。
- **批注重锚定**：JS 侧建立「全文纯文本 ↔ PM 位置」映射，`selectedText` 不匹配时在 ±200 字符窗口内重找、失败再全文找，仍找不到则跳过；统计 `window.__nmAnnotationDrift`。
- **跨文本节点查找替换**：匹配基于全文纯文本（含跨 mark/段落），字符区间再映射回 PM 位置；替换从后往前，跨节点用 `replaceWith`（会丢 marks，已在注释说明）。
- **「重写」按钮真正可用**：顶栏重写 → 把当前正文（去标签）排队给 AI 对话面板 → 面板消费并发送。修掉一个真实崩溃：监听器 `forget()` 后面板卸载仍被触发导致 WASM panic，改为 cleanup 时注销并 drop。
- **字体排版启动生效**：`apply_saved_typography()` 在 wasm 入口调用，未打开过排版面板也会应用已保存设置。

第十批（2026-12-10，1:1 功能对比）：

同一份 DB（`.tmp/web-rs/novelmuse.db`）同时跑 React(3836) 与 web-rs(3834)，逐页对照 DOM 后修正：

- **书架书库切换**：补齐「手写台 / AI 自动写作」分段控件（`nm:bookshelf-library`），auto 库显示「模块还未上线」占位；**修复列表未按 `project.mode` 过滤**（此前手写台会显示 AI 项目）。
- **基础标签标题**：改为当前章节名（如「第一章 夜雨」），随切章更新（`set_panel_title`）；无章节回落「章节正文」。
- **设置插件区块**：`PluginSettingsSections` 按 category 渲染注册表里的插件设置（通用分区出现「字体排版」）。

实测对齐：落地页、书架、创作台壳层（面包屑/活动栏 3 组 18 项/状态栏/底部条）、编辑器章节头、设置 6 分区、AI 设置文案逐字一致。

剩余差异（不影响功能）：标签行 DOM 实现不同（React 自带 `.shell-doctabs` vs dockview 原生）；Rust 会恢复上次布局而 React 首次只开 3 个标签；GSAP 动效未移植。

第十一批（2026-12-10，动效层）：

统一在 `apps/web-rs/styles/web-rs.css` 增加动效层（纯 CSS，复用现有结构类，不改组件逻辑）：

| 目标 | 动画 | 参数 |
|---|---|---|
| 页面入场（落地页/书架/设置/项目壳） | `nm-fade-up` | 160ms，`cubic-bezier(.28,1,.22,1)`，opacity 0.4→1 + 4px —— 与 React `PageFade` 逐参数一致 |
| 停靠面板内容 | `nm-fade-in` | 220ms ease-out |
| 新开面板 | `nm-rise-in` | 260ms，8px 上浮 |
| 活动栏图标 | `nm-fade-in` + 18ms 逐项 stagger（最多 8 项） | hover 上移 1px、按下 scale .97 |
| 命令面板 / 对话框 | 遮罩 `nm-fade-in` + 卡片 `nm-pop-in` | 160/220ms，scale .97→1 |
| 菜单（「+」文档标签、标签右键） | `nm-menu-in` | 160ms，origin 右上 |
| Toast | `nm-slide-in-right` | 220ms，16px 右滑入 |
| 底部面板展开 | `nm-sheet-in` | 220ms，6px 下浮 |
| 书架卡片 | `nm-rise-in` + 40ms 逐项 stagger | hover 上移 2px |
| 设置导航 / 卡片 | `nm-fade-in`（30ms stagger）/ `nm-rise-in` | — |
| 按钮 | 统一 `transition` + 按下 scale .985 | — |

全部在 `prefers-reduced-motion: reduce` 下降级为「仅透明度、无位移/缩放」，过渡时长压到 1ms。

实测：`.bs-main` 为 `nm-fade-up 0.16s cubic-bezier(.28,1,.22,1)`，卡片 `nm-rise-in 0.26s`，活动栏 delay 0/18/36/54ms，命令面板 `nm-pop-in 0.22s`，设置导航 0/30/60ms，减弱动效规则已注入样式表。

第十二批（2026-12-10，AI 对话可用性）：

- **未配置 API Key 的提示**：发送前先 `GET /ai/config` 预检（Ollama 免 Key），未配置时在用户消息下直接提示「请到设置 → AI 设置填写服务商密钥」，不再只显示后端 SSE 里笼统的「流式对话失败」。配置接口不可达时不阻断原流程。
- 说明：后端（TS 与 Rust）都**有意**不向前端透传上游错误细节（`safeInternal` / `stream_error_message` 脱敏），所以前端预检是正确做法。

实测：无 Key 时点发送 → 用户消息下出现明确提示（仅一次，不重复）；设置页 AI 分区可正常填写 baseUrl / Key / 模型。

第十三批（2026-12-10，AI 对话布局 1:1 + 面板高度）：

- **输入区还原 React 卡片结构**：`shrink-0 border-t px-2.5 pb-2.5 pt-2` 外壳 → 圆角卡片（`rounded-window border border-paper-line bg-paper shadow-card`）→ 文本域（`px-2.5 pt-2.5`，`max-height:120px`）→ 工具行（「拆书」chip + 28px 圆形发送键，流式时换成方形停止键）→ 底部提示条（`Enter 发送 · Shift+Enter 换行`）。DOM 层级与 React 实测逐层一致，面板高度 846px 时三段分别为 33 / 699 / 114。
- **面板高度塌陷（根因）**：`.dv-content-container` 是 block 流，面板元素写 `height:100%` 解析不到，面板只有 215px 而容器 846px。改为 `position:absolute;inset:0;display:flex;flex-direction:column`，并在样式表给 `.dv-groupview > .dv-content-container` 补 `position:relative` 建立定位上下文——否则绝对定位以 `.dv-groupview` 为基准，会盖住顶部 33px 的标签行。
- **`view!` 宏的属性里不能出现裸 `>`**：`disabled=move || a >= b` 会让标签在 `>` 处提前闭合，剩下的 `= b)` 变成文本节点直接渲染到页面上（页面视图页码条曾出现 `= page_count.get() on : click = move | _ | go_page(1) >›`）。加括号写成 `move || (a >= b)` 即可。已全仓扫过，只此一处。

实测：AI 对话面板头部 33px、消息区自适应撑满、输入卡片贴底；页面视图页码条只显示 `‹ 1 / 1 ›`。

第十四批（2026-12-11，整书按章文件夹导出）：

- **新增导出形态**：整本书打包成一个 ZIP，解压后是「书名」文件夹，里面按顺序放 `第一章 夜雨.md`、`第二章 晴.md`……每章一个文件。与原有的「整本单文件」并存：单文件适合通读投稿，文件夹适合逐章修改。
- **三种格式**：Markdown / 纯文本 / HTML（PDF 是一次性打印，没有按章落盘的语义，故不提供）。
- **章名规则**：标题本身以「第」开头就原样用；否则补 `第N章` 前缀，1–10 用中文数字、11 起用阿拉伯数字——与后端 `chapters.rs` 新建章节时的自动命名同口径。同名章节追加 `(1)`、`(2)` 保证 ZIP 内路径唯一。
- **下载走 Blob 不走 data: URL**：整本书正文有几 MB，`data:` URL 会被浏览器长度限制截断。ZIP 打包在 JS 引擎（`js/download.ts`，fflate 8 kB）里同步完成，Rust 通过 `window.__nmEngine.downloadZip(filename, entries)` 调用。
- 新增 `features/export/folder.rs`（渲染 + 命名 + 打包调用，7 个单测）。

实测：3 章的项目导出得到 `Rust 前端验证/第一章 夜雨.md`、`第二章 晴.md`、`第三章 风起.md`，ZIP 头 `PK\x03\x04`，解压后正文与章节标题正确；HTML 版保留正文标记并内联阅读样式；纯文本版用 `====` 分隔标题与正文。

第十五批（2026-12-11，大纲编辑器改左右分栏）：

- **布局改成主从两栏**：左栏 288px 宽，按 `order` 升序列出「序号 + 类型徽标 + 标题 + 故事时间 + 内容摘要」，顶部有搜索框；右栏是选中节点的编辑表单（大纲名字 / 类型 / 故事时间 / 大纲内容），新建也走右栏（表单清空，保存即创建，`order` 自动取 max+1）。
- **新增「故事时间」字段**（`outline_nodes.story_time`）：与 `chapters.story_time` 同口径的自由文本，不做格式校验，作者可写「第三天 黄昏」「雨夜前」。空串按「未填写」处理，入库为 NULL。
- **数据链路同步**：drizzle schema（`packages/db/src/schema.ts`）、`project_tables.sql`、`packages/shared` 的 `OutlineNode`、TS 后端 zod schema（`modules/outline.ts`）、Rust 后端（`domain/outline.rs` 的 SELECT / INSERT / UPDATE）、两处兼容补列（`project-db.ts` 与 `db/src/lib.rs` 的 `apply_project_compat_patches`）全部补齐，旧项目库打开时自动 `ALTER TABLE` 加列。
- 搜索覆盖标题 / 说明 / 故事时间 / 标签。

实测：新建 3 个节点（幕 / 场景），左栏显示序号与 `⏱ 故事时间`；点选后右栏回填；改故事时间保存后接口读回一致；新建自动排到第 3 位；搜索「雨停」只剩 1 条；删除后右栏回到空态。API 对拍 PASS=111 / DIFF=0。

第十六批（2026-12-12，跳转去加载态：GET 缓存 + 预取）：

问题定位：WASM 前端本来就是单包，路由切换本身零成本；用户看到的「加载一下」**全部来自重新发数据请求**。书架是 `1 + N` 串行请求（项目列表 + 每本书的章节数），3 本就 92 ms；进项目页要再等 `/projects/:id` 与 `/chapters/projects/:id`。

- **新增 `services/cache.rs`**：按路径缓存 GET 响应体原文，TTL 30 秒；命中即同步反序列化，零网络。任何写请求（POST/PUT/DELETE）成功后 `invalidate_all()`，保证「改完再读」永远是新数据。
- **缓存键只认路径**，不再拼「当前项目 id」：绝大多数项目级接口把 pid 写在路径里（`/chapters/projects/{pid}`）或资源 id 全局唯一。原先拼 pid 会导致「从项目页回书架后，`/projects` 的键变成 `<pid>:/projects`」，与预取写入的 `/projects` 对不上。只有靠 `X-Project-Id` 选数据的 `/plugins/autowrite/*` 才加前缀。
- **预取**：
  - 落地页挂载后 `requestIdleCallback({timeout:600})` 预取 `prefetch_bookshelf()`（项目列表 + 全部章节数）。★ 必须带 `timeout`：落地页有滚动/淡入动效，主线程很难进入 idle，不带超时的回调实测 1.5 s 内都不触发。
  - 书架卡片 `mouseenter` / `pointerdown` 预取该书的 `/projects/:id` 与 `/chapters/projects/:id`。
- **书架 N+1 改并发**：`load_shelf` 的章节数从串行 `for … await` 改为 `futures::future::join_all`。新增 `futures` 依赖（仅组合子）。
- **同路径请求合并**：`thread_local` 里放 `HashMap<缓存键, Shared<LocalBoxFuture>>`。项目页「快捷短语」与其计数条、「批注层」与章节头批注数会同时请求同一路径，合并后只发一次（实测 `/characters` 由 2 次降为 1 次）。
- 顺手修掉 `fetch_text` 的 panic 隐患：原写法对 `decode_text::<Value>` 用 `unwrap_err()`，若非 2xx 响应体恰好是合法 `{data}` 会 panic。

实测（本机，3 本书）：
- 落地页 → 书架：**21 ms，期间 `/api` 请求 0 条**（改前 ~92 ms + 「正在整理书架…」）。
- 书架悬停 → 点击进项目：预取 2 条，点击后**主数据 0 请求**，51 ms 内推出 `第一章 夜雨` 与编辑器；无任何加载文字。
- 项目页 → 返回书架：29 ms 出卡片；因自动保存会主动失效缓存，这里重新请求属于正确行为。
- 页面内新建项目后列表立即包含新书（失效生效），从接口直接建的项目也会被带出。

第十六批续（设置页 / 创作台预取）：

- **设置页**：首屏是「通用」（纯本地项、不发请求），切到 AI / 会员 / 插件分区才各自拉数据。
  新增 `cache::prefetch_settings()` 预取 `/ai/config`、`/license`、`/plugin-manager`：
  挂在设置页挂载时（直接访问 URL 也生效），并挂在书架顶栏「设」与创作台顶栏齿轮的
  `mouseenter` / `pointerdown`（意图预取）。
- **`/plugin-manager` 单独走缓存**：它的响应没有 `{data}` 外层，不经 `api_get`，
  所以 `fetch_plugin_list` 自己读写 `cache`；`plugin_action`（插件开关）成功后主动
  `invalidate_all()`，避免开关后列表仍是旧状态。
- **创作台**：`prefetch_project` 从 2 条扩到 8 条 —— 进项目后立刻挂载的面板都要用：
  项目元信息、章节列表、章节回收站、参考书（AI 对话）、批注（高亮层）、
  角色 / 地点 / 物品（快捷短语）。其它标签页属于用户主动打开，不预取。

实测：
- 书架悬停「设」→ 点击：预取 3 条，**48 ms 打开设置页、0 请求**；
  此后切「AI 设置 / 会员 / 插件」三个分区均**0 请求、无 Spinner**（87–128 ms 完成渲染）。
- 直接访问 `/settings`：挂载后触发 3 条预取，同样无分区加载态。
- 书架悬停书卡 → 点击进创作台：预取 8 条，**87 ms 出编辑器、0 请求**。

第十七批（2026-12-12，书架顶栏响应式）：

问题：书库切换（手写台 / AI 自动写作）在 `styles/web-rs.css` 里是**绝对定位 + translate 居中**，
不参与顶栏排版，窗口变窄时直接压住右侧搜索框。React 版在 `≤900px` 有「退回网格」的媒体查询，
web-rs 漏了这一段。

- **顶栏改三列网格**：`grid-template-columns: minmax(0,1fr) auto minmax(0,1fr)`，
  品牌 / 书库切换 / 操作区各占一列；`.bs-library` 去掉绝对定位，改 `justify-self:center`。
  中间列恒为 auto，视觉仍居中，但只会被挤开、不会覆盖。
- **搜索框可伸缩**：`.bs-search { flex:0 1 auto; min-width:0; max-width:220px }`，
  输入框 `min-width` 由 120px 收到 0。
- **≤900px**：隐藏「墨香书阁」副标题与 GH 图标，宽度让给搜索框。
- **≤720px**：搜索框折叠成放大镜图标；点开浮出输入框（绝对定位，不推动布局），
  自动聚焦，Esc 或失焦且为空即收起；展开时书库切换 `visibility:hidden`（保留宽度，
  避免中间列塌陷导致右侧整块左移）。
- **≤560px**：右上三个按钮的固定宽度超过两侧列宽，顶栏改两行，
  书库切换独占第二行居中。

实测（视口 1440/1000/785/740/680/520）：书库切换与搜索框（或折叠按钮）均无重叠；
1000px 时 `elementFromPoint` 命中搜索框输入区；680/520px 折叠按钮可展开、聚焦、Esc 收起；
搜索过滤功能正常（输入「Rust」剩 1 张卡）。`cargo check` 无错，16 个单测与 `verify-web-rs` 通过。

第十八批（2026-12-12，新手引导）：

新增 `features/tour`：聚光灯式分步导览。

**只自动播一次，而且播在写作界面**（用户要求）：首次进入任意作品的创作台时播放
「创作台导览」共 13 步，之后不再自动出现；首页与书架的导览只在用户主动点击时才播。

- **创作台 13 步（唯一自动）**：顶栏 → 重写 → 活动栏三组 → 标签行 → 分屏 → 「+」打开功能 →
  编辑器 → AI 对话 → 大纲 → 资料库 → 快捷短语 → 状态栏 → 其余功能汇总。
  第 8–10 步会先 `open_panel` 打开对应面板再定位。
- **首页导览 10 步（手动）**：欢迎语 → 开始创作/看功能 → 创作台预览 → 三件事总览 →
  沉浸式写作 → 知识图谱 → 伏笔与一致性 → 然后呢 → 设置与命令面板 → 本地优先。
- **书架 8 步（手动）**：两个书库 → 搜索 → 排序 → 作品卡片 → 新建 → 设置 → 命令面板。
- **实现要点**：
  - 镂空高亮用单块 `box-shadow: 0 0 0 9999px` 实现；底层 blocker 拦截误触。
  - 每步给**候选选择器列表**，取第一个可见（`width/height > 1`）的元素 —— 书架搜索框在
    ≤720px 折叠成图标时，`.bs-search` 不可见，会自动退到 `.bs-search-toggle`。
  - ★ 测量用 `setTimeout` 而不是 `requestAnimationFrame`：预览面板/后台标签页隐藏时
    rAF 被浏览器暂停，实测导览完全不出；定时器在后台仍会执行。最多重试 3 次（间隔 90ms），
    仍不可见则自动跳过该步。
  - 目标几乎占满屏幕时提示卡居中浮出，避免定位到视口外。
  - 键盘：Esc 跳过，← 上一步，→ / Enter 下一步。
- **跨页启动**：锚点只在对应页面存在，所以在别的页面点「首页导览 / 书架导览」会先写
  `nm:web-rs:tour:pending` 再跳转，目标页由 `resume_pending()` 接着播放；
  「创作台导览」没有固定 URL，不在项目页时返回 `false`，设置页 / 命令面板会弹提示。
- **入口**：首次进入创作台自动一次（延迟 1200ms，等章节与面板挂载）；
  设置 → 通用「新手引导」三个按钮；命令面板（Ctrl/Cmd+K）搜「导览」。
- 持久化 `nm:web-rs:tour:{home|bookshelf|project}`，跳过也算看过。

实测：首次进入创作台自动播放 13 步，播完写入 `nm:web-rs:tour:project=1`；
再次进入同一作品、刷新首页、进入书架均不再自动播放；在书架从命令面板点「首页导览」
会跳回 `/` 并播放，在首页点「书架导览」会跳到 `/bookshelf` 并播放；在书架点
「创作台导览」保持原页并提示。`cargo check` 无错，16 个单测与 `verify-web-rs` 通过。

第十八批续（点章节不跳转）：

- **根因**：章节行只 `selected.set(...)`，不碰标签区。编辑区标签被关掉、或在其它标签
  后面时，点章节完全没有可见反馈；新建的章节也不会出现在编辑区那份列表里
  —— 章节栏与编辑器各自持有独立的 `chapters` 资源，面板的 `refetch` 刷不到页面那份。
- **修复**：章节行点击改成 `selected.set(id)` + `open_panel("editor")`（关掉就重新打开、
  在别的标签后面就聚焦）；新建成功后同样自动切到正文。
- **共享资源**：`ChaptersPanel` 新增可选属性 `chapters_shared`，项目页把自己的
  `chapters` 资源传进去 —— 新建 / 删除 / 重命名 / 重排后两边看到的是同一份列表。

实测：编辑区标签关闭时点章节会重新打开并加载该章正文（标题同步）；连续切两章内容正确；
新建章节后自动跳到新章；删除当前章会回到「选择一个章节」空态。
`cargo check` 无错，16 个单测与 `verify-web-rs` 通过。

第十九批（2026-12-12，前端丰富：数据展示 / 写作体验 / 视觉）：

**书架与数据展示**
- **全库概览条**（`.bs-overview`）：作品数、总字数、章节数、连续写作天数、
  今日目标环形进度（`18 / 2000 字`）、最近 7 天迷你柱状图（今天高亮）。
  ≤900px 收紧间距，≤640px 隐藏柱状图。
- **今日字数改为前端累计**：`writing_stats` 表在后端**没有任何写入方**，`/stats/summary`
  的 `todayWords` 恒为 0，不能用作概览数据。改为自动保存时按「本次字数 − 上次字数」
  记增量写入 `novelmuse:stats`（跨天自动归档到 `history`，保留 60 天）。
  切章时同步 `last_words`，避免把整章字数当成今日新增。
- **书卡目标进度**：设了 `targetWordCount` 的书在卡片底部显示一条细进度线。
- **项目总字数实时**：状态栏字数用编辑器里的当前章字数覆盖列表里的旧值，
  自动保存后立即跳变（原来要等重新拉列表）。
- **空书架**：淡墨呼吸装饰环 + 三步上手提示；搜索无结果时保持简洁版空态。

**写作体验**
- **专注模式**：顶栏「专注」按钮 → `.shell-root.is-focus`，收起活动栏、标签行与
  底部面板，正文左右留白；Esc 退出；状态存 `nm:web-rs:focus-mode`，刷新保持。
- **状态栏扩充**：今日 `18 / 2000 字`（未设目标时只显示今日）、本次写作时长与平均速度
  （`12 分钟 · 26 字/分`，满 1 分钟才出现）。

**实测**：概览条 6 项均正确（连续天数按项目 `updatedAt` 去重向前数）；编辑器输入后
状态栏「今日」与总字数即时变化、书卡字数刷新；专注模式进入/退出/Esc 与持久化正常；
目标进度线仅在有目标的书上出现；640px 下概览条与书卡布局正常。
`cargo check` 无错，16 个单测与 `verify-web-rs` 通过。

第十九批续（引导期间点设置没响应）：

- **根因**：导览有一层 `.nm-tour-blocker` 铺满视口（`position:fixed;inset:0;z-index:9999`），
  用来「防止误触」。它同时盖住了顶栏的「设置」齿轮，引导一开着，整个应用的按钮都点不动
  —— 用户看到的现象就是「点设置没响应」。
- **修复**：删掉 blocker，遮罩只负责变暗（`pointer-events:none`）。改为监听 document 的
  `mousedown`：落在 `.nm-tour-card` 之外就关闭导览，**且不阻断这次点击** —— 用户点设置
  会同时离开引导并进入设置页。卡片内的「下一步 / 跳过」不受影响。
- 监听在导览开关变化时装/卸（`sync_outside_close`），组件卸载时一并清掉，不残留。

实测：引导停在第 1 步时点顶栏齿轮 → 进入 `/settings` 且引导自动关闭；
点活动栏「章节」同样生效并关闭；点卡片内「下一步」正常翻页（1/13 → 2/13）。
`cargo check` 无错，16 个单测与 `verify-web-rs` 通过。

第十九批再续（引导「只播一次」的漏网路径）：

- **漏洞**：原先在 `finish_tour`（跳过 / 完成 / 点外部）里才写「已看过」。
  但引导开着时**刷新页面、直接关标签页、或跳转走**都不会走关闭流程，
  下次进来又会自动播一次。
- **修复**：自动播放（`maybe_autostart`）与跨页恢复（`resume_pending`）都在
  **开始播放的瞬间**写标记，先记后播。手动重看不写标记，也不清除它。
- 设置页与命令面板的三套导览仍然可以无限次手动重看 —— 只有「自动弹」是一次性的。

实测：清空标记后首次进创作台自动播放，且标记立刻为 `1`；引导开着时刷新页面不再重播；
去书架再回来、直接再进项目页均不再自动播放。`cargo check` 无错，16 个单测与
`verify-web-rs` 通过。

第十九批三续（进项目回到「正文」首页）：

- **问题**：dockview 会恢复上次保存的布局与活动标签。上次停在「章节」「AI 对话」
  等面板时，从书架点进书看到的是那个面板，不是写作界面。
- **修复**：项目页挂载 350ms 后调 `open_panel("editor")`（等布局恢复完再执行）；
  该标签已存在就激活，被关掉过就重新创建。活动栏高亮与标签顺序不变。

实测：先切到「AI 对话」再回书架重新进书 → 落在「第一章 夜雨」正文；
切到「章节」后刷新页面 → 同样回到正文。`cargo check` 无错，16 个单测与
`verify-web-rs` 通过。

已知缺口：Tauri 安装器打包与代码签名（需 Tauri CLI/证书）、更新器端到端冒烟。

**Tauri 更新范围限制**（重要）：更新器替换的是 `<userData>/app-runtime`（server 负载 + web-dist），**不替换 Tauri 壳二进制**；本壳后端是随包的原生 `novel-server-rs`，因此实际生效的是更新后的 `web-dist`（`WEB_DIST_PATH` 优先指向它）。Rust 后端二进制的在线更新需另行设计。

第十九批四续（第二次进设置就崩，GitHub / 设置都点不动）：

- **现象**：书架 ↔ 设置往返，**第二次**进设置时渲染 panic（release 下表现为
  `tachys suspense` 的 `RefCell already borrowed`，或 `reactive value already
  disposed`），路由已切到 `/settings` 但页面停在书架 —— 看起来就是「设置进不去」；
  离开创作台后任意按键也会触发同类 panic，整页渲染被打断，GitHub 图标同样「点了没反应」。
- **根因一**：插件注册表由 `use_plugin_registry()` 首次调用处创建并
  `provide_context`。`CommandPalette` 在应用层先创建了注册表，但 `register_builtin`
  是设置页第一次挂载时调用的 —— 注册项里的 `UnsyncCallback` 绑定的是**设置页
  owner**；离开页面后回调失效，第二次进设置页 `is_initialized()` 已为 true、跳过
  注册，直接渲染这些失效回调 → 访问已释放的 reactive value。
- **修复一**：注册表创建 + `register_builtin` 统一上移到 `app::App` 根 owner
  （页面只从 context 取），回调生命周期与整个应用一致。
- **根因二**：创作台的 window 级监听（专注模式 Esc、短语计数、批注数）捕获页内
  信号，离开页面后未摘除；此前用路由 Effect 统一清理，但项目页直接跳项目页时
  新旧监听的安装/清理次序不确定，可能误删新页监听。
- **修复二**：监听按**代次**（`next_listener_gen` / `CURRENT_LISTENER_GEN`）登记，
  `on_cleanup` 只摘自己那一代（`dispose_listeners_of(gen)`）；Esc 重装前仍全量
  清理旧监听。移除未接线的 `RouteCleanup`，清理统一放在项目页自己的 `on_cleanup`。
- **实测**：书架 ↔ 设置连续 3 次往返 0 panic；进项目 A → 返回 → 按 Esc →
  进项目 B → 返回 → 按 Esc 0 panic；专注模式点开后 Esc 可退出；GitHub 图标
  `elementFromPoint` 命中自身且点击正常。`cargo check` 无错，16 个单测与
  `verify-web-rs` 通过。

第十九批五续（落地页文案与「了解更多」）：

- 题字去掉行末逗号：「挥笔方遒」/「书写壮阔篇章」两行纯文字。
- 「了解更多」不再直接进书架，改为原地弹出**功能介绍面板**
  （`landing-more-*`）：六条功能说明 + 「进入书架」行动按钮；遮罩、×、
  Esc 三种方式关闭，不打断首屏。进入书架仍可用「进入」按钮。
- 面板采用**头部/底部固定、仅功能清单滚动**的布局：窄窗口下「进入书架」
  始终可见（此前它随内容滚到面板底部之外，表现为「点了解更多进不去」）。
- 入场动效压到 **0.12s 纯位移**（去掉透明度渐入、缩小遮罩毛玻璃强度）：
  点击后第一帧面板就是全不透明的文字，不再有「点了等一下才出来」的观感。
- 实测：点「了解更多」URL 保持 `/`，面板 6 条、焦点落入对话框；
  375×812 与桌面宽度下「进入书架」都在视口内且可跳转；三种关闭方式均生效；
  `verify-web-rs` 通过。

第十九批六续（移除会员体系，2026-12-13）：

- **前端**：设置页删除「会员」分区（`features/settings/license.rs` 删除）、
  预取不再请求 `/license`、落地页与引导文案去掉「会员 / 离线激活」表述。
- **后端**：删除 `novel_db::license`、`novel_db::quota`、`/api/license*` 路由与
  `scripts/issue-license.mjs`；`guard_ai_call` / ghost / search 去掉每日额度与
  会员豁免，只保留分钟级限流；db crate 移除 base64 / hmac / sha2 依赖。
- **口径**：AI / 搜索 / 续写**不限次**；限流仍为 AI 20 次/分、ghost 40 次/分、
  搜索 10 次/分。
- **验证**：`cargo check --workspace` 通过；`verify-web-rs` 改为断言
  `/api/license` 返回 404 且书源正常。

---

## 6. 插件 Web 面策略

React 版插件通过 `ctx.registerProjectPanel/registerCommand/...` 注册扩展点，宿主用 React 组件渲染。Rust 版：

- 定义 Rust 侧注册表（`features/plugins/registry.rs`）：面板、命令、设置区块、编辑器扩展、选区动作、能力。
- **仓库内 26 个插件**（口径见 `docs/architecture/plugins-inventory.md`；其中 7 个带 Web 入口）的 Web 面逐批迁移为 Leptos 组件（F8）。
- **运行时第三方插件**无法把 React 组件编译进 WASM：保留一个隔离的 `iframe` 插件宿主，由 TS 侧提供与 `WebPluginContext` 等价的 postMessage 协议；这是兼容层，不影响内置插件全 Rust。
- 服务端插件仍走 Bun sidecar（见后端文档）。

---

## 7. 并行开发约定（子代理）

- 一个代理只写自己负责的目录/文件；**不要**同时修改 `app.rs`、`services/api.rs`、`components/mod.rs`、`Cargo.toml`，这些由协调者合并。
- 需要新增路由/依赖时，在交付说明中列出，由协调者统一改。
- 所有代码必须能通过 `cargo check --target wasm32-unknown-unknown`（允许警告）。
- 不要运行 `git commit`；不要改 `apps/web` 与后端。

第十二批（2026-12-10，会员与创作工具 11 项）：

详细口径见 [`monetization-and-creative-tools.md`](monetization-and-creative-tools.md)。

> **2026-12-13：本批的会员 / 每日额度部分已整体移除**，见上方第十九批六续；
> 以下两条仅作历史记录。创作工具部分不受影响。

- ~~**会员（离线激活码）**：`novel_db::license` 验签（HMAC-SHA256，`YZ1.…` 格式）+ 进程内状态缓存；
  `/api/license`（状态 + 今日用量）、`/activate`、`/deactivate`；设置页新增「会员」分区；
  签发脚本 `scripts/issue-license.mjs`（与 Rust 侧同一密钥）。~~
- ~~**每日免费额度**：`novel_db::quota`（主库 `plugin_kv` 按日计数），AI 50 / 搜索 20 / 续写 100；
  会员全部不限次并跳过分钟限流。超限 403 `DAILY_QUOTA_EXCEEDED`。~~
- **创作助手**（新面板 `creative`）：脑洞 / 简介 / 抽卡 / 风格蒸馏四页签；
  后端 `POST /api/ai/inspiration`、`/synopsis`、`/draw`（N 路独立补全，单路失败不影响）。
- **扫榜**（新面板 `bookscan`）：Rust 侧直连晋江 / 番茄 / 七猫 / 起点移动站，30 分钟缓存 + stale 回退。
- **联网搜索**：`SearchPanel` 接入活动栏。
- **AI 对话拆书**：底栏「拆书」改为选书弹窗（列参考书 → 以官方文案发起拆书）。
- **提示音 / 背景图**：设置 → 外观新增两个区块；提示音在 AI 流正常结束时播放。
- **技能上传 / 导出**：技能库顶部「↑ 上传」（JSON 包或 `# 技能名` Markdown）、每行「↓」导出。
- 修复：`/api/license` 的 `usage` 必须包在 `data` 里（前端客户端只解包 `data`）；
  会员面板刷新改用普通信号（`LocalResource` + 刷新会在 dispose 后读资源而 panic）。

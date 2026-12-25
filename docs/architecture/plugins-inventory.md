# 砚舟 插件化清单

> 生成于 **2026-09-15**；**2026-09-29** 插件层按创作模式物理拆分；**2026-12-02 复核**：本地版移除账号体系后核心业务模块 **20 → 18**，运行时插件 **26** 个（18 路由模块 + `novel.worldbuilding` + 管理器 + 6 个目录插件，新增 `novel.publish`）；**2026-12-24 复核**：番茄藏书由 TS 插件 `novel.tomatodl` 迁移为 Rust 内置模块（`apps/server-rs/crates/fanqie`，路由 `/api/fanqie/*`，见 [`docs/design/fanqie-rust-module.md`](../design/fanqie-rust-module.md)），TS 插件目录已移出仓库、不再分发；运行时插件 **27 → 26**、模式插件 **7 → 6**，`apps/plugins/manual/` 目录 **4** 个（3 个带 `plugin.json` 的模式插件 `novel.bookscan` / `publish` / `workbench` + 示例插件 `worldbuilding`）；运行时插件合计 **26** 个（18 核心业务模块 + 1 宿主管理插件 + 1 示例插件 `novel.worldbuilding` + 6 个目录插件）。`apps/plugins/local/` 是运行时动态创建区，不随仓库分发。
> 数据来源：源码静态扫描（模块、行数、路由、模式归属均按当前代码核对；本次复核未启动服务，未取 `GET /api/health` 实测值）。
> 装配入口：`apps/server/src/plugin/host.ts`。HTTP 层由 `@deepseek-ai/dsh-host-webserver` 提供，业务路由经 `lib/hono-adapter.ts` 接入 Hono。
> 模式契约见 [`plugin-standard.md`](./plugin-standard.md) §1.4 / §3.1 / §6。

## 一、总览：26 个插件怎么来的

| 类别 | 数量 | 来源 | 模式归属 | 装配方式 |
|---|---|---|---|---|
| 核心业务模块 | **18** | `apps/server/src/modules/*.ts` | `shared` | 宿主统一包装后 `ctx.plugin()` 挂载 |
| 宿主管理插件 | **1** | `apps/server/src/plugin/manager.ts` | `shared` | 宿主启动时以"插件"身份挂载 |
| 示例插件 | **1** | `apps/plugins/manual/worldbuilding/` | `manual` | **`builtin.ts` 的 `moduleEntry` 静态登记**（该目录无 `plugin.json`，目录扫描不会加载） |
| 模式插件 | **6** | `apps/plugins/{manual,auto,shared}/*/` | `manual` / `auto` / `shared` | 扫描 + `guardian` 隔离审查 |
| | **26** | | | |

> 6 个模式插件（2026-12-24 静态核对）：`manual` = `novel.bookscan`、`novel.manual.workbench`、`novel.publish`（`apps/plugins/manual/` 目录共 4 个，另含示例插件 `worldbuilding`）；`auto` = `novel.autowrite`、`novel.auto.workbench`；`shared` = `novel.typography`。

> 模式归属规则：内置 API 模块与插件管理器为 `shared`（两种模式都复用其数据 / 能力）；
> 目录插件按父目录名推导（`local` → `shared`）。缺省（未声明）一律按 `shared`。
>
> 每个插件的运行时状态可在 `GET /api/health` 的 `plugins[]` 里看到（每项含 `modes`）。
> 被 `HOST_MODE` 过滤的插件为 `status: 'skipped'`（可见，非消失）。

---

## 二、核心业务插件（18 个）

这些是 `apps/server/src/modules/` 下的模块，由宿主包装为 cordis 插件。本地版没有账号体系：`requireAuth` 只注入唯一的本地用户（`middleware/auth.ts`），不存在 `auth` / `admin` 模块。

### 2.1 内容资产类（写作对象的 CRUD）

| 插件 id | 文件 | 行数 | 作用 | 主要路由 |
|---|---|---|---|---|
| `novel.projects` | `projects.ts` | 149 | 项目（书）管理，带用户隔离与输入校验 | `GET/POST /`、`GET/PUT/DELETE /:id` |
| `novel.chapters` | `chapters.ts` | 207 | 章节：含**回收站**（软删/恢复/清空）与重排 | `GET /projects/:pid`、`GET /projects/:pid/trash`、`POST /`、`PUT /:id`、`POST /:id/restore`、`PUT /:id/reorder` |
| `novel.characters` | `characters.ts` | 262 | 角色：含**关系增删**与**相似角色合并** | `GET /search`、`POST /:id/relations`、`POST /merge-similar`、`POST /:id/merge/:targetId` |
| `novel.items` | `items.ts` | 113 | 物品/道具 | 标准 CRUD |
| `novel.locations` | `locations.ts` | 136 | 地点：含**坐标批量分配**（地图用） | 标准 CRUD + `POST /assign-coords` |
| `novel.events` | `events.ts` | 104 | 故事事件 | 标准 CRUD |
| `novel.foreshadows` | `foreshadows.ts` | 141 | 伏笔：含**活跃/逾期**两个专用视图 | `GET /projects/:pid/active`、`GET /projects/:pid/overdue` |
| `novel.timeline` | `timeline.ts` | 128 | 时间线事件：含**去重** | 标准 CRUD + `POST /dedupe` |
| `novel.outline` | `outline.ts` | 88 | 大纲节点（树形） | 标准 CRUD |
| `novel.notes` | `notes.ts` | 86 | 便签笔记 | 标准 CRUD |
| `novel.annotations` | `annotations.ts` | 107 | 正文划词标注 | 标准 CRUD |
| `novel.earmarks` | `earmarks.ts` | 110 | 书角标记（Earmark） | 标准 CRUD |
| `novel.credits` | `credits.ts` | 141 | **系统文**专用：积分流水。结余不入库、前端实时派生 | 标准 CRUD |
| `novel.snapshots` | `snapshots.ts` | 72 | 章节版本快照 | `GET /chapters/:cid`、`POST /`、`DELETE /:id` |
| `novel.references` | `references.ts` | 115 | 参考书（替代早期前端 IndexedDB 方案） | 标准 CRUD |

### 2.2 平台能力类

| 插件 id | 文件 | 行数 | 作用 | 主要路由 |
|---|---|---|---|---|
| `novel.ai` | `ai.ts` | **2100** | **全项目最大的模块**：AI 端点 + 技能库 + 模型配置（见下） | 26 条路由 |
| `novel.stats` | `stats.ts` | 134 | 写作统计（日目标/习惯追踪） | `GET /projects/:pid`、`POST /`、`GET /projects/:pid/summary` |
| `novel.search` | `search.ts` | 33 | 外部搜索代理（DuckDuckGo） | `POST /`（带独立限流） |

> 本地版删除账号体系：原 `novel.auth`（316 行）与 `novel.admin`（240 行）已移除，所有请求由本地单用户服务注入身份。

### 2.3 `novel.ai` 的路由全貌（26 条）

| 分组 | 路由 |
|---|---|
| 分析 | `POST /scan`、`/scan-timeline-stream`、`/extract-events-stream`、`/check-consistency`、`/analyze-style`、`/analyze-rhythm`、`/analyze-timeline`、`/check-outline` |
| 对话 | `POST /chat`、`/chat-stream`（SSE） |
| 生成 | `POST /generate-character`、`/generate-plot` |
| 网关 | `POST /gateway`（转 Python agents 微服务） |
| 配置 | `GET /config`、`POST /config`、`POST /config/test`、`GET /models` |
| 技能库 | `GET /skills`、`GET /skill-market`、`GET /skill-library`、`POST /skill-library/install`、`DELETE /skill-library/:id` |
| 技能开关 | `GET /skill-targets`、`GET /skill-targets/:agentId`、`PUT /skill-targets/:agentId/toggle`、`PUT .../toggle-all` |

> `ai.ts` 用**自己的 Hono 实例**（`aiRouter`）挂到 `/api/ai`，不是 `router.get` 风格 —— 这是全仓唯一这么写的模块。

---

## 三、宿主与示例插件

### `novel.plugin-manager` —— 插件管理器

- **文件**：`apps/server/src/plugin/manager.ts`（宿主启动时以插件身份挂载，刻意演示"管理功能本身也是插件"）
- **模式**：`shared`（未显式声明 → 缺省 `shared`）
- **作用**：查看/开关插件、检查全局依赖
- **路由**：`GET /api/plugin-manager`、`GET /deps`、`POST /:id/enable`、`POST /:id/disable`、`POST /:id/promote`、`POST /:id/re-quarantine`（本地版由宿主统一注入本地用户，无需额外鉴权）

### `novel.worldbuilding` —— 世界观建造师（示例插件）

- **文件**：`apps/plugins/manual/worldbuilding/`（4 个文件：`package.json` + `src/server/index.ts` + `src/web/index.tsx` + `src/web/faction-highlight.ts`）
- **模式**：`manual`（目录 `manual/` + `novelMuse.modes: ["manual"]`；其面板/命令/选区动作仅手写台露出）
- **装载**：该目录**没有 `plugin.json`**，目录扫描不会加载 —— 服务端由 `apps/server/src/plugin/builtin.ts` 的 `moduleEntry` 静态登记，Web 面由 `main.tsx` 的 `staticEntries` 显式 import。它不是"落盘即被发现"的插件形态，迁移时不要按目录插件理解。
- **定位**：**演示完整插件契约**的活样板，注释里逐条列出用到的能力
- **内容**：
  1. `ctx.routes.register` —— 势力 CRUD 路由（数据存 KV，**无需数据库迁移**）
  2. `ctx.ai.tools.register` —— AI 工具 `create_faction` / `list_factions`
  3. `ctx.ai.skills.register` —— 「世界观顾问」技能
  4. `ctx.events.on` —— 订阅章节保存事件，**自动累计势力出场次数**
  5. `ctx.db.kv` —— 插件 KV 存储（项目隔离）

---

## 四、模式插件（`apps/plugins/{manual,auto,shared}/*/`）

这里的 **6 个**插件都有各自的 `plugin.json` manifest；**父目录名 = 适用模式**（`local/` 为运行时 AI 动态创建区，不随仓库分发）。

### 4.1 `novel.autowrite` —— 自动写作引擎（`auto/`，85 个文件，本仓最重插件）

- **manifest 描述**：写作技能框架 —— 承载全部聊天技能（自核心剥离）+ AI 自动写作多代理流转（规划→写作→校对→润色→交付）与治理（自治/审查/台账）
- **模式**：`auto`（目录 `auto/` + `modes: ["auto"]`）—— 仅 AI 写作模式加载，其 `/api/plugins/autowrite/*` 路由在 manual 项目下返回 404 `PLUGIN_MODE_MISMATCH`
- **权限**：`routes`、`db:global`、`db:project`、`ai:tools`、`ai:skills`、`ai:agents`
- **server 注入**：`routes`、`db`、`ai`；**web 注入**：`skills`、`api`
- **实际内容（两层链路）**：

| 子模块 | 位置 | 内容 |
|---|---|---|
| **讨论链路（现役）** | `server/discuss/` | 设计角色讨论 → 定稿官收敛 → 写作官落笔 → 篇幅自检 → 意图门/内容体检 → 监工复核 → 校对门 → 润色门 → 定稿分 → 交付 → 实体沉淀。入口 `POST /api/plugins/autowrite/session`（SSE） |
| **多智能体流水线** | `server/pipeline/` | 八段全实现：`brief→cast→bible→plot→beats→drift→pilot→production`，5 道用户闸门 + 三层偏离核查 + 断点续跑 |
| **分层记忆** | `server/framework/memory/` | L1 全局记忆（唯一写通道 `ingest()`）+ L2 专属记忆（`agent_memory` 表）+ 每 agent 一台"水车" |
| **技能注入** | `server/framework/agent-skills.ts` | 把「用户开关的技能正文」拼进 system 后缀，接到发言点 |
| **技能库** | `server/skills/` | 21 门聊天/审阅技能（角色、伏笔、节奏、世界构建、去 AI 味…） |
| **Web 面** | `web/index.tsx`、`web/api.ts` | 注册 21 个技能图标 + 注入带鉴权 API；`web/chat-wheel.tsx` 已无消费点（孤儿文件，待删） |

### 4.2 `novel.bookscan` —— 扫榜拆书（`manual/`，3 个文件）

- **模式**：`manual`（目录 `manual/` + `modes: ["manual"]`）
- **作用**：抓取公共书榜（晋江 · 全站积分榜/VIP 强推榜；番茄 · 热门总榜与分类榜；七猫 · 大热榜/新书榜），一键把书加入「参考书」（含文案），并可就地 AI 拆书
- **权限**：`routes`、`db:global`
- **缓存**：榜单结果写 `plugin_kv`（key `rankings:*`，TTL 30 分钟）
- **安全**：榜单 URL 全部来自代码内白名单，`assertPublicUrl` 拒绝私网/环回/保留地址（SSRF 防线）

### 4.3 `novel.typography` —— 字体排版（`shared/`，3 个文件）

- **模式**：`shared`（目录 `shared/` + `modes: ["shared"]`）—— 两种模式都加载
- **作用**：调整编辑器文字的显示粗细与颜色（实时预览，**项目无关的用户级设置**）
- **权限**：`routes`、`db:global`
- 路由挂在 `/api/plugins/typography`：宿主对 `/api/plugins/*` **统一要求本地用户上下文**，并校验 `X-Project-Id` 所有权（原 C7「缺 requireAuth」已由宿主兜底修复）

### 4.4 `novel.manual.workbench` —— 手写台（`manual/`，109 个文件）

- **manifest 描述**：手写台大模块 —— 13 个停靠面板（参考书 / 笔记 / 统计 / 大纲 / 时间线 / 角色 / 地点 / 伏笔 / 物品 / 系统积分 / 关系图 / 地图 / 导出）+ 章节面板 + 右栏 AI 对话面板 + 章节编辑器；大类子插件以 `web/<大类>/` 目录体现
- **模式**：`manual`（目录 `manual/` + `modes: ["manual"]`）
- **权限**：`[]`（无服务端权限声明；`server/index.ts` 是刻意 no-op，仅为过 G1 结构门）
- **web 注入**：`projectPanels`、`builtinBubble`、`capability`；入口 `web/index.tsx`
- **近期变更**：「快捷短语」从编辑器正文上方的固定漂移气泡改为**底部面板的一栏**（新 kernel 扩展点 `registerBottomPanelSection`，见 `apps/web/src/components/shell/bottomSections.tsx`）

### 4.5 `novel.auto.workbench` —— AI 写作台（`auto/`，59 个文件）

- **manifest 描述**：AI 写作台大模块 —— AI 对话 + 自动写作工作台 + 技能库 + 流水线 / 记忆 / 正文阅读 / 章节体检面板
- **模式**：`auto`（目录 `auto/` + `modes: ["auto"]`）
- **权限**：`[]`（无服务端权限声明；`server/index.ts` 是刻意 no-op，仅为过 G1 结构门）
- **web 注入**：`projectPanels`、`workbench`、`capability`；入口 `web/index.tsx`（8 个面板 + 工作台壳 + 3 个能力实现）

> 这两个 `workbench` 插件各自带 `plugin.json` 与 web 入口，会被目录扫描加载；但**不在 `pnpm verify:modes` 的断言清单内**（该脚本当前断言 worldbuilding / bookscan / publish / autowrite / typography 五个）。


### 4.6 `novel.publish` —— 发布中心（`manual/`，7 个文件）

- **模式**：`manual`（目录 `manual/` + `modes: ["manual"]`）
- **权限**：`routes`、`db:global`、`db:project`
- **作用**：把定稿章节整理成平台发布包（阅文·起点 / 番茄 / 七猫 / 通用），做发布前预检并记录发布进度；**不保存平台账号、不代登录、不自动提交**
- **服务端路由**（`/api/plugins/publish`）：`GET /platforms`、`GET /preview`、`POST /package`、`GET|PUT /config`、`GET|POST /records`、`DELETE /records/:id`
- **存储**：项目级 KV —— `config`（默认平台、笔名覆盖、作者后台地址覆盖）、`records`（发布记录，上限 500）
- **Web 面**：面板「发布中心」+ 设置区「发布中心」+ Ctrl+K 命令；支持逐章复制、整本 TXT 下载、发布信息/清单复制、作者后台跳转

### 4.7 番茄藏书（已迁移为 Rust 内置模块，不再是插件）

原 `novel.tomatodl`（`manual/`）已按用户决策用 Rust 重写并并入 `apps/server-rs`（`crates/fanqie` + `crates/fanqie-protocol`），不再是 cordis 磁盘插件：路由从 `/api/plugins/tomatodl/*` 改为 `/api/fanqie/*`，不占用插件计数；TS 插件目录及其 `THIRD_PARTY_NOTICES.md` 已移出仓库（归档于 `.tmp/archive/`，不随项目分发），MITNC-1.0 派生内容不再随项目分发。现行设计见 [`docs/design/fanqie-rust-module.md`](../design/fanqie-rust-module.md)；旧 TS 插件设计作为历史保留在 [`docs/design/fanqie-downloader-plugin.md`](../design/fanqie-downloader-plugin.md)（v1.5 起标注已取代）。

---

## 五、插件机制要点

- **契约**：插件 = `{ name, inject, apply(ctx, config) }`，经 `inject` 声明依赖（如 `['routes','db','ai']`），宿主据此做装配顺序与缺依赖报错。
- **manifest**：`plugin.json` 声明 `id / name / description / version / modes / permissions / server.inject / web.inject`，由 `@novel/core` 的 zod schema 校验。
- **模式**：`modes`（`manual`/`auto`/`shared`，缺省 `['shared']`）必须与插件所在模式目录（`manual/auto/shared/local`）一致，否则 G2.5 拒绝（`MODE_MISMATCH`）；运行时跨模式路由 404 `PLUGIN_MODE_MISMATCH`。宿主可用 `HOST_MODE=manual|auto|all` 按机器角色裁剪插件集合（被裁者 `status: 'skipped'`）。
- **生命周期**：`ctx.plugin()` 挂载 → fiber 隔离 → `dispose()` 卸载；禁用清单持久化在 `novel.host/disabled-plugins`。所有工具注册走 `ctx.effect(...)` 包裹，卸载时随 DisposerBag 自动注销。
- **`guardian` 审查**：非内置插件先隔离，**连续 2 个会话零错误才放行**，隔离期累计 3 个错误即熔断禁用（默认值，可用 `NOVEL_GUARDIAN_SESSIONS` / `NOVEL_GUARDIAN_ERRORS` 覆盖；记录在 `plugin_kv` 的 `novel.host/guardian`）。内置插件不进入守护观察，只做路由归因。
- **Web 面收集是构建期行为**：vite 用 `import.meta.glob` 在**构建时**扫描插件 Web 入口 —— **新增插件必须重启 vite**，服务端的 enable/disable 对 Web 面无效。
- **AI 工具白名单**：插件经 `ctx.ai.tools.register` 注册的工具会被宿主自动 `markPluginTool`，**无条件进入所有用户的聊天工具列表**；`create_plugin` / `list_local_plugins` 在启动时与其它内置工具一起注册，本地版没有管理员角色，不存在额外可见性门禁。

---

## 六、前端 UI 插件

**关键认知：前端的 UI 面本身就是插件化的** —— 连宿主自己的工作台面板都是由模块插件注册的（原先硬编码在 `ProjectLayout.tsx` 的 `floatingPanelConfigs` 数组里）。

### 6.1 十四个扩展点（白名单是单点真相）

单点真相：`packages/core/src/manifest.ts` 的 `WEB_SERVICES`（14 项，其中 `api` 不是注册器而是注入能力）。

| manifest 声明 | 插件调用 | 效果 | 去重 key |
|---|---|---|---|
| `projectPanels` | `ctx.registerProjectPanel` | 工作台浮窗面板（`scope: 'editor'` 则进编辑器侧栏） | `key` |
| `commands` | `ctx.registerCommand` | `Ctrl+K` 命令 | `id` |
| `routes` | `ctx.registerRoute` | 顶级路由 | `path` |
| `settings` | `ctx.registerSettingsSection` | 设置页区块（`category`: general/ai/security/plugins/updates） | `key` |
| `editor` | `ctx.registerEditorExtension` | Tiptap 扩展（工厂，每编辑器实例 create） | `key` |
| `toolbar` | `ctx.registerEditorToolbarItem` | 编辑器工具栏按钮 | `key` |
| `selection` | `ctx.registerSelectionAction` | 划词后浮出菜单项 | `key` |
| `skills` | `ctx.registerSkillIcons` | 技能选择器图标（`{技能id: LucideIcon}`） | 技能 id |
| `chatRail` | `ctx.registerChatRail` | AI 聊天浮窗左缘功能气泡栏（单槽）—— **当前无宿主消费点**，注册后不会渲染（见 6.5） | — |
| `workbench` | `ctx.registerWorkbench` | 模块级工作台根组件（按模式单槽；缺席渲染 `<WorkbenchMissing/>`） | — |
| `builtinBubble` | `ctx.registerBuiltinBubble` | 内核内置气泡浮窗（按 `key` 键控多槽）—— **deprecated 旧名** | `key` |
| `builtinPanel` | `ctx.registerBuiltinPanel` | 同上，ADR D9 新名（白名单与旧名并存，宿主两个都实现） | `key` |
| `capability` | `ctx.registerCapability` / `ctx.getCapability` | 跨模块能力（`WEB_CAPABILITIES` 5 项；其中 `ai.outlineFill` / `ai.entityRefresh` 暂无提供方） | name |
| `api` | `ctx.api` | 带鉴权 fetch（自动带 Cookie / 内存令牌与项目头） | — |

> ⚠️ 白名单必须与 `WebPluginContext` 的 `register*` 方法**一一对应**。`manifest.ts` 注释里留着教训：曾经多列了 `sidebar` / `locale` / `store` 等未实现项 —— manifest 校验放行，但插件调不到任何 API，"等于给插件作者一个假承诺"。**新增扩展点要先加 ctx 方法，再加白名单。**

> **模式标注（2026-09-29）**：上表各注册项（`projectPanels` / `commands` / `routes` / `settings` / `editor` / `toolbar` / `selection` / `chatRail` / `workbench` / `builtinPanel`）的 Def 均可带 `modes?: PluginMode[]`；`ctx` 在挂载时会把插件的模式写入未显式声明的条目（`withModes`，见 `apps/web/src/plugin/host.ts`）。消费侧按 `project.mode` 过滤，缺省 `['shared']`。

### 6.2 两路发现机制（注意：都是构建期行为）

| 路 | 登记方式 | 适用 |
|---|---|---|
| **静态清单** | `apps/web/src/main.tsx` 的 `staticEntries` **手写一行**（每条显式带 `modes`） | workspace 包形态插件（如 worldbuilding：无 `plugin.json`，且入口在 `src/web/` 而非 `web/`，glob 覆盖不到） |
| **自动收集** | `import.meta.glob` 覆盖 `apps/plugins/{manual,auto,shared,local}/*/web/index.tsx` | 四个模式目录下的插件 —— **落盘即被发现**；适用模式由父目录名经 `pluginModeFromDir` 推导（`local`→`shared`） |

⚠️ 两者都在 **vite 构建期**完成 —— **新增插件文件后必须重启 vite dev / 重新构建**。服务端对插件 enable/disable 也**不会**摘除已注册的 Web 面 UI。

### 6.3 挂载前先对齐宿主状态 + 按项目模式过滤

`mountAllWebPlugins()` 会先拉 `/api/health`：Server 端状态**非 `ok`**（disabled / error / skipped）的插件，Web 面**直接跳过挂载**（`console.warn` 说明原因）；Server 不可达则放行全部，保证前端仍能打开。目的是避免"面板还在、接口全 404"的僵尸 UI。

注册完成后，消费点（`ProjectLayout` / `AutoWriteWorkbench` 等）用 `useProjectMode()` +
`filterByProjectMode()`（`apps/web/src/plugin/registry.ts`）按当前 `project.mode`（缺省 `manual`）
过滤注册表条目 —— manual 项目不渲染 auto 面板，auto 项目不渲染 manual 面板。

### 6.4 注册表机制（`apps/web/src/plugin/registry.ts`）

- Zustand store 驱动 —— 任何注册/注销立刻触发订阅组件重渲染。
- **按 key 去重**：同 key 重复注册 = 覆盖且**保持原位置**（HMR / 重载友好）。
- **排序**：`order` 升序 → 同 order 按**首次注册序号**稳定排序（未声明 order 的按注册先后，既有 13 个面板顺序因此不变）。
- ⚠️ **卸载函数必须从「当前 state」重新读列表再过滤** —— 早期实现闭包捕获了注册时刻的快照，卸载时用旧快照覆盖，会**连带丢弃此后注册的所有条目**（插件热禁用 / Vite HMR 时必踩）。
- `chatRail` 是单槽（但当前无消费点）；`skillIcons` 是合并 map（注销时按 key 删）。

### 6.5 现状：谁注册了什么

| 插件 | 模式 | 注册的前端 UI |
|---|---|---|
| `novel.manual.workbench` | `manual` | **13 个停靠面板**（参考书 / 笔记 / 统计 / 大纲 / 时间线 / 角色 / 地点 / 伏笔 / 物品 / 系统积分 / 关系图 / 地图 / 导出）+ 章节面板 + AI 对话面板 |
| `novel.auto.workbench` | `auto` | **8 个面板**（流水线 / 讨论回看 / 本章计划 / 实体与设定 / 记忆审计 / 技能库 / 正文阅读 / 章节体检）+ 工作台壳 + 3 个能力实现 |
| `novel.worldbuilding` | `manual` | 面板「势力」+ 命令「新增势力」+ **Tiptap 扩展** + **划词菜单动作**（4 种扩展点，覆盖度最全） |
| `novel.autowrite` | `auto` | 21 个技能图标（`chatRail` 注册已删除；该扩展点当前无宿主消费点） |
| `novel.typography` | `shared` | 面板「字体排版」+ 设置区「字体排版」（通用栏）+ 命令「切换显示粗细」 |
| `novel.bookscan` | `manual` | 命令（1 条） |
| `novel.publish` | `manual` | 面板「发布中心」+ 设置区「发布中心」+ 命令（1 条） |

> 即：一个插件能提供的 UI 形态，从「一个面板」到「接管整个工作台」都有实例可参照 —— 想加什么，先看上表里谁的写法最接近。
> `novel.manual.workbench`（manual）与 `novel.auto.workbench`（auto）**物理互斥**，由消费侧按 `project.mode` 二选一。

### 6.6 消费侧：每个扩展点落在哪个 UI 位置

**注册了不等于显示** —— 宿主里有一对一的消费组件。这是完整的落点清单（以符号名为准）：

| 扩展点 | 消费点 | 渲染成什么 |
|---|---|---|
| `projectPanels` | `components/shell/ProjectLayout.tsx` | 工作台浮窗面板（`scope !== 'editor'`，进顶栏按钮组；`filterByProjectMode` 过滤） |
| `projectPanels`（`scope: 'editor'`） | `apps/plugins/manual/workbench/web/editor/EditorPanelRail.tsx` | **编辑器内的面板栏**（按 `useProjectMode` 过滤） |
| `commands` | `apps/web/src/components/ui/CommandPalette.tsx` | `Ctrl+K` 命令面板 |
| `routes` | `apps/web/src/App.tsx` | 顶级路由表 |
| `settings` | `apps/web/src/components/settings/PluginSettingsSections.tsx` | 设置页区块 |
| `editor` | `apps/plugins/manual/workbench/web/editor/hooks/useEditorInstance.ts` | Tiptap 扩展链 |
| `toolbar` | `apps/plugins/manual/workbench/web/editor/PluginEditorToolbar.tsx` | 编辑器工具栏 |
| `selection` | `apps/plugins/manual/workbench/web/editor/SelectionMenu.tsx` | 划词浮出菜单 |
| `skills` | `apps/plugins/auto/workbench/web/skills/skillsConfig.ts` | 技能选择器图标（经 data-core `useSkillRegistry`，图标由 kernel 转发；未注册的走 `Puzzle` 兜底） |
| `chatRail` | **无消费点** | 注册表仍保留槽位，但 `apps/web/src` 无组件读取 `state.chatRail` —— 插件注册后不会渲染（死扩展点，待清理或恢复消费） |
| `workbench` | `components/shell/ProjectLayout.tsx` | 按模式选用的工作台根组件（缺席渲染 `<WorkbenchMissing/>`） |
| `builtinPanel` / `builtinBubble` | `components/shell/DocTabs.tsx` / `ProjectLayout.tsx` | 内核内置面板槽（`chapters` / `ai-chat`），按 `key` 取用 |
| `capability` | 各消费点按名 `getCapability` | 跨模块能力实现（未注册时入口隐藏或本地兜底） |

> **模式过滤（2026-09-29）**：上述消费点均接入 `useProjectMode()` + `filterByProjectMode()` /
> `entryAppliesToProjectMode()`（`apps/web/src/plugin/registry.ts`），按当前 `project.mode` 过滤后渲染 ——
> 手写台项目不出现 auto 面板/气泡栏，反之亦然。行号会随迭代漂移，**以符号名为准**。

**这些就是「插件化的 UI」的全部落点** —— 反过来说，宿主里只有这些位置可被插件追加/改写；其余 UI（编辑器本体、书架、落地页、设置页壳）仍是硬编码。**同一个 `projectPanels` 有两个落点**（顶栏 vs 编辑器侧栏），靠 `scope` 字段分流，这点容易漏。`chatRail` 目前只有注册表、没有渲染落点，属于待清理的死扩展点。

### 6.7 AI 动态创建的插件也自带 UI

`create_plugin` 工具的代码模板会给新插件生成三种 UI（`apps/server/src/ai/tools/plugin-tools.ts`）：一个 `registerProjectPanel` + 一个 `registerSettingsSection` + 一个 `registerCommand`（用于重新打开自己的面板）。也就是说，AI 对话里一句话建出来的插件，落地就是「面板 + 设置区 + 命令」三件套。落盘目录 `apps/plugins/local/{id}/`，适用模式默认 `shared`。

### 6.8 机制本体有多大

`apps/web/src/plugin/` 整个前端插件机制为 **4 个文件 / 1083 行**：

| 文件 | 行数 | 职责 |
|---|---|---|
| `types.ts` | 275 | 各扩展点的 Def 类型（`FloatingPanelDef` / `CommandDef` / `ChatRailDef` …，均含 `modes?`） |
| `registry.ts` | 430 | Zustand 注册表（去重 / 排序 / 卸载）+ 模式过滤（`useProjectMode` / `filterByProjectMode`） |
| `host.ts` | 243 | `mountWebPlugin()`：把插件的 `apply(ctx)` 接到注册表 + 模式标注（`withModes`）+ 失败隔离 |
| `moduleEntries.ts` | 135 | 构建期 glob 解析模块公开导出（如 `ChapterEditor`），供 kernel 惰性路由 |

> **前端** `apps/web/src/plugin/{builtin,autoBuiltin}.ts` 已删除：面板改由 `novel.manual.workbench` / `novel.auto.workbench` 各自注册。**服务端** `apps/server/src/plugin/builtin.ts` 仍存在（宿主内置模块登记，sidecar 复用；`novel.worldbuilding` 即由此静态登记）。前端插件化不是框架级工程，**1083 行**就能把「14 个扩展点 + 模式过滤 + 去重排序 + 热卸载」做扎实 —— 想扩新扩展点，改动面就在这 4 个文件 + 对应消费组件。



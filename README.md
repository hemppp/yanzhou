# 砚舟

> 以人为核心的长篇小说创作工具 —— 追踪角色、地点、物品与事件，帮作者保持叙事的一致性与深度。

空山雨后 · 水墨主题 · 本地优先（数据全部保留在作者设备上）

---

## 特性

- **沉浸式编辑器** — Typora 风格 Markdown 体验、实时字数
- **知识库** — 角色 / 物品 / 地点 / 事件时间线，含关系图
- **伏笔系统** — 六种伏笔类型、自动阈值、逾期提醒
- **标注系统** — 划词标注实体与伏笔，高亮 + 快速导航
- **AI 辅助** — 实体提取、一致性检查、风格分析、续写建议
- **大纲与笔记** — 树形大纲 + 便签式笔记
- **数据统计** — 写作目标、习惯追踪、成就系统
- **发布中心** — 起点 / 番茄 / 七猫 / 通用平台的发布包、发布前预检与发布记录（不代登录、不自动提交）
- **导出** — Markdown / TXT / Word / PDF（打印）与 `.novelmuse` 项目打包

---

## 技术栈

| 层 | 选型 |
|---|---|
| 前端 | React 19 · TypeScript · Vite 6 · Tailwind 3.4 · Zustand · Tiptap |
| 后端 | **`@deepseek-ai/cordis` 4.0.1 插件基座** · Hono（经薄适配器接入基座 HTTP 层） |
| 数据 | SQLite（Node：better-sqlite3 / Bun：内置 `bun:sqlite`）· 多库：主库 `novelmuse.db` + 每项目一库 `projects/{id}.db` · Drizzle ORM |
| 运行时 | **Node.js 24**（better-sqlite3 编译于 ABI 137，**Node 22 会 `ERR_DLOPEN_FAILED`**）或 **Bun 1.4+**（自动使用 `bun:sqlite`） |
| 工具链 | pnpm workspaces · Vitest · GitHub Actions |

---

## 架构

```
apps/web  (React SPA，生产态由基座静态托管；按 project.mode 过滤插件 UI)
    │  HTTP /api/*   (Hono 路由)
apps/server = cordis Context 宿主
    ├─ 18 个业务模块       projects / chapters / characters / …（modes: shared）
    ├─ novel.ai           tools / skills / agents
    ├─ plugin-manager     插件管理（shared）
    └─ 目录插件（7）       manual: worldbuilding（示例） / novel.bookscan / novel.manual.workbench / novel.publish
                          auto:   novel.autowrite / novel.auto.workbench
                          shared: novel.typography
```

服务端已全面迁移到 cordis 插件基座 —— **18 个 API 模块 + AI 层 + 管理端 + 目录插件**全部以插件形式装配（运行时共 **26** 个插件）；`packages/core` 退化为**纯契约包**。
插件契约：`{ name, inject, apply(ctx, config) }`，通过 `ctx.routes / ctx.db / ctx.ai / ctx.events` 注入能力，`ctx.plugin()` 挂载、fiber 隔离、`dispose()` 卸载。

**插件按创作模式物理拆分**（2026-09）：`apps/plugins/{manual,auto,shared}`（另有运行时动态区 `local/`，不随仓库分发），父目录名即插件适用模式；manifest 新增 `modes` 字段（`manual`/`auto`/`shared`，缺省 `['shared']`）。宿主 `HOST_MODE=manual|auto|all` 可在启动期裁剪插件集合；跨模式请求 `/api/plugins/*` 返回 404 `PLUGIN_MODE_MISMATCH`；目录与 `modes` 不一致由安装门 G2.5 拒绝（`MODE_MISMATCH`）。详见 [`docs/architecture/plugin-standard.md`](docs/architecture/plugin-standard.md)。

详见 [`docs/architecture/`](docs/architecture/)。

---

## 快速开始

**环境要求**：Node **24** 或 Bun **1.4+**、pnpm ≥ 8。

```bash
pnpm install          # 首次安装
pnpm dev              # 仅前端（Vite，默认 5173）
pnpm dev:server       # 仅后端（tsx watch，3774）
pnpm dev:server:bun   # 仅后端（Bun 运行时，自动使用 bun:sqlite）
pnpm dev:all          # 前端 + 后端 + Python agents（可选）
pnpm build && pnpm start:server   # 生产：静态资源由基座托管
```

> Bun 运行时采用源码/目录分发，保留全部动态插件能力；`bun build --compile` 单文件与插件里的 bare import 不兼容，详见 [`docs/architecture/bun-runtime.md`](docs/architecture/bun-runtime.md)。

> ⚠️ **better-sqlite3 是 native 模块**，ABI 必须与「安装依赖时所用的 Node 大版本」一致。
> 切换 Node 大版本后须重跑 `pnpm install` 重新编译，否则启动即 `ERR_DLOPEN_FAILED`，
> 并**被静默降级**为 `status:degraded` —— 不报错，只是插件全部加载失败，极难排查。

> ⚠️ **`VITE_API_BASE_URL` 必须带 `/api` 后缀**（如 `http://localhost:3774/api`）。
> 前端把它当作 API 根（默认 `/api`），相对路径（如 `/projects`）直接拼在其后；
> **漏写 `/api`（如 `http://localhost:3774`）会让请求打到 `http://localhost:3774/projects` → 全部 API 404**（症状隐蔽，易误判为后端故障）。
> 另：`HOST_MODE`（`manual` / `auto` / `all`，未设 = `all`）可在启动期按机器角色裁剪插件集合，见 `docs/architecture/plugin-standard.md`。

**本地版无账号体系**：没有注册/登录/管理员页面，所有请求自动以唯一的本地用户身份执行。

**运行测试**

```bash
pnpm verify:all                     # 全量：两侧单测 + 记忆抽查 + 插件模式/清单门禁（串行）
pnpm -r test                        # 仅单元测试
pnpm --filter @novel/web test:coverage
```

---

## 项目结构

```
apps/
├── web/          React SPA（前端插件注册表 @novel/core/web）
├── server/       cordis 宿主：业务模块 + AI 层 + 管理端
├── desktop/      Electron 桌面壳（便携版打包，见 docs/architecture/desktop-packaging-adr.md）
├── agents/       Python Strands Agents 微服务（可选，docker profile）
└── plugins/            按创作模式物理拆分（父目录名 = 适用模式）
    ├── manual/          仅手写台：worldbuilding（示例）/ novel.bookscan / publish / workbench
    ├── auto/            仅 AI 写作：novel.autowrite / workbench
    └── shared/          两种模式共享：typography（插件）/ data-core · ui-kit · ui-graph（前端共享包）
packages/
├── core/         纯契约包（manifest zod + 类型 + 浏览器安全入口）
├── db/           数据库 Schema 与迁移
└── shared/       共享类型定义
scripts/          验证与运维脚本（verify / desktop / e2e / docker / tools）
docs/             项目文档
```

---

## 文档

| 目录 | 内容 |
|---|---|
| [`docs/architecture/`](docs/architecture/) | 插件架构、多智能体流水线、分层记忆、Skills 库 |
| [`docs/design/`](docs/design/) | [设计系统](docs/design/design-system.md) · 墨韵工艺层 · 工作台设计 |
| [`docs/skills/`](docs/skills/) | 可复用的写作技能定义 |

---

## 贡献

欢迎 Issue 与 PR。

1. Fork 本仓库
2. 创建特性分支 `git checkout -b feature/amazing-feature`
3. 提交（遵循 Conventional Commits：`feat:` / `fix:` / `docs:` / `refactor:` / `test:` / `chore:`）
4. 推送并创建 Pull Request

---

## 许可证

[Apache License 2.0](LICENSE) © 2026 hemppp

---

## 致谢

[React](https://react.dev/) · [Tiptap](https://tiptap.dev/) · [Drizzle ORM](https://orm.drizzle.team/) · [Hono](https://hono.dev/) · [Zustand](https://zustand-demo.pmnd.rs/) · [cordis](https://github.com/deepseek-ai/cordis)

# 砚舟 框架展示树

> 目的：一屏看清「有哪些模块、各自负责什么」，而不是逐个文件罗列。
> 粒度：到模块 / 关键目录层级；只有作为**装配点或契约**的文件才单列。
> 维护：手工维护（2026-12-24 按现行 Rust 栈重写）。新增顶层模块或改变模块职责时同步更新本文件。
> 现行入口：`apps/web-rs`（Leptos/WASM 前端）+ `apps/server-rs`（Rust 后端）+ `apps/desktop-tauri`（Tauri 2 发布壳）。
> `apps/web`（React）、`apps/server`（TS 后端）、`apps/desktop`（Electron）保留为历史/回退实现，见各目录 README。

图例：`[M]` = 应用 / 服务，`[P]` = 插件，`[L]` = 共享库，`[T]` = 工具链，`[H]` = 历史/回退实现。

```text
zhouyan/                                  # 砚舟 monorepo（pnpm workspace + Rust workspace）
│
├─ apps/                                 # 可运行单元
│  │
│  ├─ web-rs/                     [M]     # ★ 主前端：Leptos 0.8 CSR → WASM（Rust）
│  │  ├─ Cargo.toml                       #   novel-web-rs（独立 crate）
│  │  ├─ index.html · build.mjs           #   构建：cargo → wasm-bindgen → 静态资源
│  │  ├─ build-engine.mjs                 #   JS 引擎打包（TipTap / dockview 桥接）
│  │  ├─ js/                              #   JS 引擎桥：editor / dock / content / download / security
│  │  ├─ styles/ · fonts/                 #   样式与字体（构建时合并旧 apps/web 样式）
│  │  └─ src/
│  │     ├─ app.rs · lib.rs · models.rs   #   应用入口与共享模型
│  │     ├─ pages/                        #   路由级页面（落地页 / 书架 / 项目 / 设置）
│  │     ├─ components/                   #   通用组件
│  │     ├─ services/                     #   API 访问与缓存
│  │     └─ features/                     #   ★ 业务特性：shell / editor / writing / entities /
│  │                                      #     ai / auto / bookscan / tomatodl / plugins / graph /
│  │                                      #     detection / export / settings / skills / tour …
│  │
│  ├─ server-rs/                  [M]     # ★ 主后端：Rust（axum + sqlx + SQLite）
│  │  ├─ Cargo.toml                       #   独立 workspace（多个 crate）
│  │  ├─ sidecar/plugin-host.ts           #   Bun sidecar 入口（复用 TS 插件宿主）
│  │  └─ crates/
│  │     ├─ server/                       #   novel-server-rs 二进制入口
│  │     ├─ core/                         #   配置 / 错误 / 公共类型
│  │     ├─ db/                           #   主库 + 项目库连接、迁移与兼容补丁
│  │     ├─ domain/                       #   ★ 业务路由与领域：projects / chapters / volumes /
│  │     │                                #     characters / items / locations / foreshadows /
│  │     │                                #     references / annotations / snapshots / stats …
│  │     ├─ ai/ · ai-api/ · ai-tools/     #   AI 供应商 / 对话与生成路由 / 工具调用
│  │     │                                #   （含 bookscan、inline_ai；字体解密经 fanqie-protocol）
│  │     ├─ fanqie/                       #   novel-fanqie：番茄藏书内置模块（/api/fanqie/* 8 路由、队列 / 缓存）
│  │     ├─ fanqie-protocol/              #   novel-fanqie-protocol：纯协议层（签名 / APP API / 字体映射 / 解析 / 安全 HTTP）
│  │     │                                #   依赖方向：server → fanqie → fanqie-protocol；ai-api → fanqie-protocol
│  │     └─ plugin-host/                  #   /api/plugins/* 反向代理 + Bun sidecar 监管
│  │
│  ├─ desktop-tauri/              [M]     # ★ 桌面发布壳（Tauri 2）
│  │  ├─ tauri.conf.json · tauri.package.conf.json
│  │  ├─ capabilities/                    #   本地/远程 origin ACL（桌面命令）
│  │  ├─ build.rs                         #   自动生成命令权限
│  │  └─ src/                             #   lib / main / layout / desktop_api / server / updater/
│  │
│  ├─ desktop/                    [H]     # 历史/回退桌面壳（Electron）
│  │  ├─ src/                             #   main / preload / server-process / updater / …
│  │  ├─ scripts/                         #   载荷打包（server-payload / plugin-host / rust-server）
│  │  └─ electron-builder.yml
│  │
│  ├─ server/                     [H]     # 旧 TS 后端（Hono + better-sqlite3）：插件宿主实现仍被 sidecar 复用
│  │  └─ src/                             #   modules / services / ai / plugin / lib / middleware
│  │
│  ├─ web/                        [H]     # 旧 React 前端（Vite）：样式/字体仍由 web-rs 构建复制
│  │  └─ src/                             #   components / pages / plugin / services / stores / …
│  │
│  └─ agents/                     [M]     # Python 智能体服务（novelmuse_agents，独立进程）
│     └─ src/novelmuse_agents/
│
├─ apps/plugins/                          # 插件（按模式物理拆分：manual / auto / shared）
│  ├─ manual/                             # —— 手写模式插件 ——
│  │  ├─ workbench/               [P]     # novel.manual.workbench（手写台）
│  │  ├─ novel.bookscan/          [P]     # 书稿扫描插件（web + server）
│  │  ├─ publish/                 [P]     # 发布中心插件
│  │  └─ worldbuilding/           [P]     # 世界观示例插件（src/web + src/server）
│  │
│  ├─ auto/                               # —— 自动写作模式插件 ——
│  │  ├─ workbench/               [P]     # novel.auto.workbench（AI 工作台）
│  │  └─ novel.autowrite/         [P]     # AI 自动写作引擎（web + server）
│  │
│  └─ shared/                             # —— 共享库插件（两模式复用）——
│     ├─ ui-kit/                  [L]     # 基础件 + AI 原语 + 主题（identity.css `--yz-*` 真源）
│     ├─ ui-graph/                [L]     # 关系图 / 图谱组件
│     ├─ data-core/               [L]     # 数据层（api / data / editor / stores / skills）
│     └─ typography/              [P]     # 排版插件（web + server）
│
├─ packages/                              # 框架核心库（非插件）
│  ├─ core/                       [L]     # @novel/core：插件框架核心（manifest / registry / loader / mode）
│  ├─ db/                         [L]     # @novel/db：drizzle schema / 项目库迁移（project_tables.sql）
│  └─ shared/                     [L]     # @novel/shared：跨端共享工具
│
├─ scripts/                       [T]     # 工具链（均以 node 直跑，不参与打包）
│  ├─ verify/                             # ★ 门禁脚本（verify-all / rust / web-rs / 模式分离 / 隔离 …）
│  ├─ e2e/                                #   端到端脚本（核心流 / AI 链 / 模式分离 / UI 集成）
│  ├─ tools/                              #   维护工具（孤儿库清理 / 记忆抽查 / 间距审计 …）
│  ├─ desktop/                            #   桌面自动化（控制端 + MCP 服务）
│  ├─ docker/                             #   Docker 构建 / 停止脚本
│  ├─ media/                              #   宣传片素材生成 / 录制 / 编码
│  └─ migrations/                         #   一次性数据迁移脚本
│
├─ docs/                                  # 文档
│  ├─ architecture/                       #   架构与 ADR（本文件所在目录；含 plugin-standard / rust-rewrite-batches）
│  ├─ design/                             #   设计稿与契约（角色 P0、章节卷、番茄藏书、视觉规范 …）
│  ├─ media/                              #   宣传片脚本与素材
│  └─ skills/                             #   技能说明
│
├─ .github/workflows/ci.yml       [T]     # CI：pnpm -r type-check / lint / test；Rust cargo test --workspace
├─ docker-compose.yml · Dockerfile        # 容器化编排与镜像
├─ pnpm-workspace.yaml                    # workspace 与包解析边界
├─ package.json                           # 根脚本（dev / build / verify:* / e2e:* …）
├─ start-dev.cmd · start-novelmuse.cmd    # Windows 启动脚本（旧栈，历史/回退）
└─ README.md · CHANGELOG.md · LICENSE     # 说明 / 变更日志 / 许可
```

## 三条主线

| 主线 | 组成 | 说明 |
| --- | --- | --- |
| **Rust 全栈** | `apps/web-rs`（Leptos/WASM）+ `apps/server-rs`（axum）+ `apps/desktop-tauri`（Tauri 2） | 当前默认实现与发布形态；旧 `apps/web` / `apps/server` / `apps/desktop` 为历史/回退 |
| **插件体系** | `packages/core` + `apps/server/src/plugin`（sidecar 复用）+ `apps/plugins/{manual,auto,shared}` | 前端面板已迁移到 `web-rs/src/features/plugins`（builtin 登记 + iframe 兼容层）；插件按 `modes` 归属手写 / 自动 |
| **停靠式工作台** | `apps/web-rs/src/features/shell/**` + `apps/web-rs/js/dock.ts` + `apps/plugins/*/workbench` | 面板由插件登记，外壳负责开合、聚焦与布局；插件安装/挂载契约见 `plugin-standard.md` |

## 模块归属速查

- **手写模式**：`manual/workbench`、`manual/novel.bookscan`、`manual/publish`、`manual/worldbuilding`
- **自动模式**：`auto/workbench`、`auto/novel.autowrite`
- **两模式共用**：`shared/ui-kit`、`shared/ui-graph`、`shared/data-core`、`shared/typography`
- **内核（不属任何插件）**：`apps/web-rs/src/**`（除插件相关 features）、`apps/server-rs/crates/**`、`packages/**`
- **插件清单**：`docs/architecture/plugins-inventory.md`（唯一计数口径）

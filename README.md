# 砚舟

> 以人为核心的长篇小说创作工具 —— 追踪角色、地点、物品与事件，帮作者保持叙事的一致性与深度。

空山雨后 · 水墨主题 · 本地优先（数据全部保留在作者设备上）

---

## 现状（2026-12）

- **主线是 Rust 全栈**：后端 `apps/server-rs`（axum + sqlx），前端 `apps/web-rs`
  （Leptos 0.8 / WASM），桌面壳 `apps/desktop-tauri`（Tauri 2）。API 与旧 TS 版
  做过逐端点对拍（0 DIFF）。
- **React / Electron 栈保留**：`apps/web`（React SPA，参考实现）、`apps/server`
  （cordis 插件宿主，同时是 Bun sidecar 的插件源码）、`apps/desktop`（Electron 壳）。
  卷管理（卷 → 章两级结构）仅在 Rust 后端与 `apps/web-rs` 提供；TS 后端与 React 前端不包含卷接口。
- **本地优先**：无账号体系、无激活码、无每日额度；AI / 联网搜索 / 续写不限次，
  只保留分钟级限流防误触。数据全部落在本机 SQLite。
- **动态插件保留**：Rust server 启动时拉起 Bun sidecar 运行 cordis 插件宿主，
  `/api/plugins/*` 反代过去；运行时挂载二十余个插件（开发态 26 个）。

---

## 特性

- **沉浸式编辑器** — 类 Typora 的写作体验，自动保存、实时字数、专注模式
- **章节与大纲** — 卷 → 章两级章节管理（分卷、跨卷移动、卷排序、折叠）+ 左右分栏大纲（含故事时间），跨章引用保持一致
- **资料库** — 角色 / 物品 / 地点 / 事件 / 时间线 / 参考书 / 笔记 / 快照
- **伏笔与批注** — 伏笔状态跟踪、划词标注实体与伏笔、快速导航
- **AI 伴写** — 侧栏对话、选中续写、ghost 预判、实体提取、一致性检查、风格分析
- **创作工具** — 脑洞 / 简介 / 抽卡 / 风格蒸馏，配合扫榜与联网搜索
- **插件系统** — 按手写台 / AI 写作模式拆分，面板自由组合，第三方插件隔离运行
- **发布与导出** — 发布前预检与发布记录；整本书按「文件夹 + 章节」导出
- **数据面板** — 今日目标、连续写作天数、写作时长与速度

---

## 技术栈

### 主线：Rust 全栈

| 层 | 选型 |
|---|---|
| 前端 | **Leptos 0.8（CSR）· WASM** · wasm-bindgen · TipTap / dockview（vanilla bridge） |
| 后端 | **axum** · sqlx（SQLite）· tokio |
| 桌面 | **Tauri 2**（窗口加载内嵌 Rust server 的 origin，同源免 CORS；NSIS 安装包） |
| 插件宿主 | Bun sidecar 运行 cordis 插件（复用 `apps/server` 的 TS 源码） |
| 数据 | 主库 `novelmuse.db` + 每项目一库 `projects/{id}.db`，Drizzle SQL 迁移复用 |

### 旧版 / 参考实现

| 层 | 选型 |
|---|---|
| 前端 | React 19 · TypeScript · Vite 6 · Tailwind 3.4 · Zustand · Tiptap |
| 后端 | cordis 4 插件基座 · Hono |
| 桌面 | Electron（并行保留的旧壳） |
| 运行时 | Node.js 24（better-sqlite3）或 Bun 1.4+（`bun:sqlite`） |

---

## 架构

```
浏览器 / Tauri 窗口
   │  同源请求：/api/* → server-rs；其余路径 → 前端静态产物
   ▼
apps/server-rs  (axum + sqlx；托管 apps/web-rs/dist 并做 SPA 回退)
   ├─ 17 个业务模块   projects / chapters / characters / items / locations /
   │                  events / foreshadows / earmarks / annotations / outline /
   │                  timeline / notes / references / snapshots / stats / search / credits
   ├─ AI 层           config / chat / SSE / tools / agents / scan / analysis / generate / gateway
   └─ 插件 sidecar    拉起 Bun，运行 cordis 宿主（apps/server 的插件源码 + apps/plugins）
                      /api/plugins/*、/api/plugin-manager/* 反代 + AI 技能桥接

前端产物：apps/web-rs (Leptos/WASM CSR) → apps/web-rs/dist
SQLite：  主库（用户 / 设置 / plugin_kv）+ 每项目一库（章节 / 实体 / 快照 / 审计）
```

插件按创作模式物理拆分：`apps/plugins/{manual,auto,shared}`（运行时动态区 `local/`
不随仓库分发）；父目录名即适用模式，`HOST_MODE=manual|auto|all` 可在启动期裁剪。
详见 [`docs/architecture/plugin-standard.md`](docs/architecture/plugin-standard.md)。

Rust 重写的批次、差异与对拍记录见
[`docs/architecture/rust-rewrite-batches.md`](docs/architecture/rust-rewrite-batches.md)
与 [`docs/architecture/frontend-rust-rewrite.md`](docs/architecture/frontend-rust-rewrite.md)。

---

## 快速开始

### 环境要求

- Node **≥ 24**、pnpm **11**（仓库固定 `pnpm@11.8.0`）或 Bun **1.4+**（构建脚本与 TS 插件宿主）
- Rust **stable** + `wasm32-unknown-unknown` target + `wasm-bindgen-cli 0.2.130`
- 桌面打包：Windows WebView2（Win11 自带）+ MSVC 或 MinGW 工具链

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

### Rust 全栈（推荐）

```bash
pnpm install
node apps/web-rs/build.mjs           # 构建前端 → apps/web-rs/dist

# 后端托管前端（默认 127.0.0.1:3774）
export WEB_DIST_PATH=apps/web-rs/dist     # PowerShell: $env:WEB_DIST_PATH='apps/web-rs/dist'
pnpm dev:server:rust
# 打开 http://127.0.0.1:3774
```

常用环境变量：`PORT` / `HOST`、`DB_PATH`、`MIGRATIONS_DIR`、`PLUGINS_ROOT`、
`BUN_BIN`、`WEB_DIST_PATH`、`CORS_EXTRA_ORIGINS`。设置 `PLUGIN_HOST_URL` 会跳过自动拉起 sidecar
（指向外部已运行的插件宿主）；`PLUGIN_HOST_DISABLE=1` 则完全关闭插件路由（降级 503）。
Rust 后端默认只允许回环地址、私有局域网（`10/8`、`172.16/12`、`192.168/16`）与 Tauri 来源跨源访问；
其他部署来源用 `CORS_EXTRA_ORIGINS`（逗号分隔的完整 Origin，精确匹配）显式追加。

### React / Electron（旧版）

```bash
pnpm dev            # 仅前端（Vite，5173）
pnpm dev:all        # 前端 + TS 后端 + Python agents（可选）
pnpm build && pnpm start:server
```

> ⚠️ `VITE_API_BASE_URL` 必须带 `/api` 后缀（如 `http://localhost:3774/api`），
> 漏写会让 API 全部 404。better-sqlite3 的 ABI 必须与安装依赖时的 Node 大版本一致。

### 测试与验证

```bash
cargo test --manifest-path apps/server-rs/Cargo.toml --workspace
cargo test --manifest-path apps/desktop-tauri/Cargo.toml --lib

pnpm verify:rust          # Rust 后端：health → 项目 → 章节闭环
pnpm verify:rust:plugins  # 插件 sidecar / 反代 / 技能桥接
pnpm verify:web:rs        # Rust 前端静态托管 + SPA 回退 + 项目 CRUD
pnpm verify:ui:e2e        # 浏览器端到端冒烟
pnpm verify:all           # 全量（含两侧单测、插件门禁、记忆抽查）
```

---

## 桌面端打包

### Tauri 2（已跑通）

```bash
# 1) 生成载荷：Rust server 二进制 + Bun 插件宿主 + Bun 运行时
pnpm --filter @novel/desktop rust:payload
# 2) 构建前端
node apps/web-rs/build.mjs
# 3) 打包（在 apps/desktop-tauri 内）
cd apps/desktop-tauri && npx --yes @tauri-apps/cli@2 build --config tauri.package.conf.json
```

产物：`apps/desktop-tauri/target/release/bundle/nsis/砚舟_1.4.9_x64-setup.exe`
（完整包约 **62 MiB**，含 Bun 与插件宿主；未做代码签名，SmartScreen 会提示未知发布者）。
更细的载荷说明、打包踩坑与冒烟步骤见
[`apps/desktop-tauri/README.md`](apps/desktop-tauri/README.md)。

### Electron（并行保留）

见 [`apps/desktop/README.md`](apps/desktop/README.md)。

---

## 项目结构

```
apps/
├── server-rs/       Rust 后端（axum + sqlx，crates/: core / db / domain / ai / ai-api / ai-tools / plugin-host / server）
├── web-rs/          Leptos/WASM 前端（构建到 dist/）
├── desktop-tauri/   Tauri 2 桌面壳（内嵌 Rust server + Bun sidecar）
├── web/             React SPA（参考实现）
├── server/          cordis 插件宿主（TS；同时是 Bun sidecar 的插件源码）
├── desktop/         Electron 桌面壳
├── agents/          Python Strands Agents 微服务（可选）
└── plugins/         按创作模式拆分：manual / auto / shared
packages/
├── core/            插件契约包（manifest zod + 类型）
├── db/              Drizzle Schema 与迁移（主库 + 项目库）
└── shared/          共享类型
scripts/             验证与运维脚本（verify / desktop / e2e / tools）
docs/                架构与设计文档
```

---

## 文档

| 目录 | 内容 |
|---|---|
| [`docs/features-detailed.md`](docs/features-detailed.md) | 功能详解：每个模块与每个功能的用法、细节与限制 |
| [`docs/media/`](docs/media/) | 宣传片（27 秒预告 + 109 秒全功能版，SVG 动画） |
| [`docs/architecture/`](docs/architecture/) | 插件标准、Bun 运行时、Rust 重写批次、前端 Rust 重写、桌面打包体积 |
| [`docs/design/`](docs/design/) | [视觉身份](docs/design/yanzhou-visual-identity.md) · 工作台设计 |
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

[Rust](https://www.rust-lang.org/) · [axum](https://github.com/tokio-rs/axum) ·
[sqlx](https://github.com/launchbadge/sqlx) · [Leptos](https://leptos.dev/) ·
[Tauri](https://tauri.app/) · [React](https://react.dev/) ·
[Tiptap](https://tiptap.dev/) · [Drizzle ORM](https://orm.drizzle.team/) ·
[Hono](https://hono.dev/) · [cordis](https://github.com/deepseek-ai/cordis)

# Rust 后端重写：分批执行方案

> 日期：2026-12-09
> 范围：**含 AI 层全量重写**（用户确认）
> 约束：保留运行时动态插件能力（Node/Bun sidecar 过渡，后续再评估 Rust 插件 ABI）
> 工作区：[`apps/server-rs`](../../apps/server-rs)

---

## 0. 先说明

全量重写是一个 **58–68 人周**量级的工程，不可能在单轮对话内完成。本方案把它拆成可编译、可验证的批次，每批都由子代理实现、主线程集成并跑冒烟测试。未完成的批次会在本文档中保持「进行中」状态，不会用占位代码冒充完成。

---

## 1. 工作区结构

```
apps/server-rs/
├── Cargo.toml                 # workspace
├── rust-toolchain.toml
└── crates/
    ├── core/                  # 配置、错误、通用类型
    ├── db/                    # 主库/项目库、迁移、LRU
    ├── domain/                # 业务路由（projects/chapters/...）
    ├── ai/                    # OpenAI 兼容客户端、SSE、上下文装配
    ├── ai-api/                # /api/ai/* 路由（配置、对话、技能、扫描、分析、生成）
    ├── ai-tools/              # 26 个内置 AI 工具
    ├── plugin-host/           # /api/plugins/*、/api/plugin-manager/* 反向代理到 Bun sidecar
    └── server/                # axum 入口、健康检查、优雅退出
```

技术选型：

| 层 | 选型 |
|---|---|
| HTTP | axum 0.8 |
| 异步运行时 | tokio |
| SQLite | sqlx 0.8（运行时查询，避免编译期 DATABASE_URL） |
| 序列化 | serde / serde_json |
| AI | reqwest + OpenAI 兼容 Chat Completions |
| 日志 | tracing |

---

## 2. 批次

| 批次 | 内容 | 状态 |
|---|---|---|
| **B0 脚手架** | workspace、配置、错误、SQLite 主库/项目库、健康检查、projects/chapters 最小闭环 | 已完成 |
| **B1 数据层对齐** | 27 张表字段对齐、Drizzle SQL 迁移、旧库补列、主库→项目库拆分迁移 | 已完成（迁移已接入启动流程） |
| **B2 读多写少模块** | characters / items / locations / events / foreshadows / earmarks / annotations | 已完成 |
| **B3 写作辅助模块** | outline / timeline / notes / references / snapshots / stats / search / credits | 已完成 |
| **B4 AI 层** | provider 配置、tools、skills、agents、SSE 流式、上下文装配 | 已完成（配置、对话、流式、工具、Agent 模式、技能、扫描、分析、生成、gateway） |
| **B5 插件宿主** | Node/Bun sidecar 协议、`/api/plugins/*`、`/api/plugin-manager/*` 代理、共享 SQLite 一致性 | 已完成（自动拉起 + 反代 + 插件管理器 + `/api/health` 透传 plugins + 优雅关闭） |
| **B6 切换** | 前端反代、桌面端打包、与 TS 后端逐接口对拍、回滚开关 | 基本完成（对拍 §4、Vite 反代、桌面端 Rust 引擎与载荷；完整 UI 端到端联调待做） |

后续批次拆分（子代理执行，同一 crate 内串行，避免 `lib.rs` 冲突）：

| 子批次 | 内容 | 前置 |
|---|---|---|
| **B3a** | outline / timeline / notes / references | 已完成 |
| **B3b** | snapshots / stats / search / credits | 已完成 |
| **A1** | `/api/ai/config`、`/config/test`、`/models`、`/skills`、`/skill-market`、`/skill-library*`、`/skill-targets*` | 已完成（`crates/ai-api`，3 测试） |
| **A2** | `/api/ai/chat`、`/chat-stream`、`/ghost` + 工具接线（`/gateway` 移至 A3） | 已完成（35 测试） |
| **A3a** | check-outline / check-consistency / analyze-style / analyze-rhythm / generate-character / generate-plot / analyze-timeline / gateway | 已完成（70 测试） |
| **A3b** | scan / scan-timeline-stream / extract-events-stream + scanner agent | 已完成 |
| **P1** | TS/Rust 接口对拍脚本（`scripts/verify/verify-api-parity.mjs`，已含 AI 端点、回收站/合并/坐标与插件技能内容） | 已完成（默认 111 PASS / 0 DIFF / 6 SKIP；插件模式 116 PASS / 0 DIFF / 1 SKIP，见 §4） |
| **T1** | `crates/ai-tools`：26 个内置工具（含 `create_plugin` 运行时安装） | 已完成（23 passed） |
| **T2** | 业务域 HTTP 集成测试（17 模块 + 时间戳/合并回归） | 已完成（32 passed） |
| **D1** | 桌面端 `NOVELMUSE_SERVER_ENGINE=rust` 开关与打包载荷 | 已完成（tsc + 8 单测） |

每个批次的完成标准：

1. `cargo check` 通过；
2. 对应接口在 Rust server 上返回与 TS 后端一致的状态码与 JSON 形状；
3. 至少一条冒烟测试（创建/读取/更新/删除）通过；
4. 文档更新，明确未覆盖字段。

---

## 3. 兼容约定

- 响应包装：成功 `{ "data": ... }`，失败 `{ "error": { "code", "message" } }`。
- JSON 字段：camelCase；数据库列：snake_case。
- 时间：**SQLite 存 Unix 秒**（与 TS 的 Drizzle `integer(..., { mode: 'timestamp' })` 一致），**API 返回毫秒整数**（TS 在 `base-service.normalizeTimestamps` 中把 `Date` 转毫秒）。`crates/db` 提供 `now_sec()` / `db_ts_to_ms()` 统一收口，避免两套后端读写同一份库时时间错位。
- 项目级接口：`X-Project-Id` 头部或 URL 参数传 projectId。
- 项目库：`data/projects/{projectId}.db`，LRU 最多 5 个连接。
- 本地单用户：`local-user`，无登录/鉴权。

---

## 4. 接口对拍（P1，已落地）

脚本：`scripts/verify/verify-api-parity.mjs`

同时启动两个独立实例（不同端口、不同临时 DB），等待 `/api/health` 就绪后，各自创建项目/章节/实体并逐项比较状态码、外层结构与字段语义：

- TS：`node --import tsx apps/server/src/index.ts`（`PORT` / `DB_PATH` / `HOST` 独立注入）
- Rust：`apps/server-rs/target/debug/novel-server-rs(.exe)`（默认 `PLUGIN_HOST_DISABLE=1`，避免对拍期间拉起 sidecar；设置 `PARITY_WITH_PLUGINS=1` 后改为自动拉起 Bun sidecar）

插件模式（`PARITY_WITH_PLUGINS=1`）：

- 脚本解析 Bun（`BUN_BIN` → `PATH` → `~/.poc-tools/bun`），找不到时安全回退到无插件模式并继续 SKIP 技能内容；
- Rust 子进程不再设置 `PLUGIN_HOST_DISABLE`，改为注入 `BUN_BIN`、独立的 `PLUGIN_HOST_PORT`（默认从 `39023` 起找空闲端口，避开 TS/Rust 端口）与 `PLUGINS_ROOT`（仓库 `apps/plugins`）；
- 两侧使用同一 `PLUGINS_ROOT`，TS 启动时本就加载内置/本地插件；
- Rust `/api/health` 就绪后继续轮询 `/api/ai/skills`，直到返回非空（默认上限 45s）才开始技能场景；超时则 5 个技能内容场景输出 SKIP 并说明原因。

用法：

```bash
# 先确保 Node 在 PATH（本机为 /c/Users/1/.poc-tools/node）
node scripts/verify/verify-api-parity.mjs                    # 默认：Rust 不加载插件
PARITY_WITH_PLUGINS=1 node scripts/verify/verify-api-parity.mjs  # 插件内容对拍
node scripts/verify/verify-api-parity.mjs --help
```

常用环境变量：

| 变量 | 默认值 | 说明 |
|---|---|---|
| `PARITY_TS_PORT` | `39021` | TS 监听端口 |
| `PARITY_RUST_PORT` | `39022` | Rust 监听端口 |
| `PARITY_TS_ENTRY` | `apps/server/src/index.ts` | TS 入口 |
| `RUST_SERVER_BIN` | `target/debug/novel-server-rs[.exe]` | Rust 二进制 |
| `PARITY_TIMEOUT_MS` | `90000` | 启动等待上限 |
| `PARITY_REQUEST_TIMEOUT_MS` | `15000` | 单请求超时 |
| `PARITY_KEEP_DATA=1` | 关闭 | 保留临时数据目录 |
| `PARITY_STRICT_PRESENCE=1` | 关闭 | 把「null vs 字段缺失」计为 DIFF |
| `PARITY_WITH_PLUGINS=1` | 关闭 | Rust 自动拉起 Bun sidecar，真实比较插件技能内容 |
| `PARITY_PLUGIN_HOST_PORT` | `39023` | sidecar 起始端口；被占用时自动顺延 |
| `PARITY_SKILL_READY_TIMEOUT_MS` | `45000` | 等待 Rust `/api/ai/skills` 非空的超时 |
| `BUN_BIN` | 自动探测 | Bun 可执行文件；否则查 `PATH` / `~/.poc-tools/bun` |

退出码：`0` 全部 PASS（允许 SKIP）；`1` 存在 DIFF / Rust 无法启动 / 脚本异常；`2` TS 后端不可用（整体 SKIP，无法对拍）。

覆盖矩阵（每个实体场景各自建项目，使用各自返回的 `projectId`）：

1. projects / chapters：创建、列表、详情、更新、章节计数、404；章节回收站（软删 → 列表 → 详情 404 → 还原）、`PUT` upsert、重排、`?hard=true` 硬删除；每步回读 `projects.currentWordCount`（章节增删改后同步）；
2. characters / items / locations / events / foreshadows / earmarks / annotations / outline / timeline / notes / references / snapshots / credits：创建 + 列表 + 详情；
   - 角色：`merge-similar` 自动合并、`/:id/merge/:targetId` 手动合并（含 `deleteMerged`）；
   - 地点：`assign-coords`（用固定 location id 保证两套后端坐标可逐位比较）；
3. stats：创建 + 列表 + 汇总；**详情 SKIP**（TS 与 Rust 都只有 `DELETE /api/stats/:id`，没有 GET 详情）；
4. AI 配置 / 模型（`ai-config`）：`GET /api/ai/config` 的 `server_env` 默认形状；`POST /api/ai/config` 保存基础配置、采样参数显式 `null` 清除、`clearApiKey`；保存期 SSRF 拦截（400）；`GET /api/ai/models` 无 Key 的失败形状；
5. AI 技能（`ai-skills`）：`GET /skills`、`/skill-market`、`/skill-library`；install → list → delete 流程；`GET /skill-targets`、`/skill-targets/:agentId`、未知 agent 的 404；toggle / toggle-all（含缺少 `skillId` 的 400）；插件模式下额外比较技能注册表全量内容、技能库基线（含 `orphans`）、智能体清单的 `total`/`enabled`、`plot-designer` 名下技能清单与 toggle-all 的 `count`；
6. AI 普通端点（`ai-chat`）：`POST /chat`、`/gateway`、`/ghost`、`/check-outline` 的无 Key / 无外部依赖路径；
7. AI SSE（`ai-sse`）：`POST /chat-stream`、`/scan-timeline-stream`、`/extract-events-stream` 的首帧（agent 身份帧）/错误帧与响应头；读到终止帧后主动断开。

AI 场景的运行方式：脚本强制注入 `OPENAI_API_KEY=''`、`OPENAI_BASE_URL=http://127.0.0.1:<空闲端口>/v1`、`AI_PROVIDER=openai`，并设置 `NO_PROXY` 覆盖回环地址。该端口没有任何监听，出站请求会立刻 `ECONNREFUSED`，因此**不会访问任何真实 AI 服务商**。

归一化规则（只比较语义）：

- `id` / `xxxId` / `xxxIds` 值掩码为 `<id>`（两套后端 id 不同）；
- `xxxAt` 时间戳掩码为 `<ts>`；
- 数组排序后再比较（列表与内嵌数组顺序不稳定）；
- 可选字段的 `null` 与「字段缺失」默认视为等价（TS 常省略 `undefined`，Rust serde 输出 `null`）；需要严格字段存在性时加 `PARITY_STRICT_PRESENCE=1`；
- AI 配置：非空 `apiKeyHint` 统一掩码为 `<hint>`（是否已配置由 `apiKeyConfigured` 判定），其余字段精确比较；
- AI 模型：只比较 `ok` / `status` / `error` 的存在性，不比较错误文案；
- AI SSE：比较 `content-type` 类别、帧序列种类（data/error/done）与首帧；错误帧的 `message` 只按存在性处理；
- AI 技能：默认模式（Rust 不加载插件）只比较本次安装条目的内容与静态智能体元数据，5 个依赖插件注册表的场景 SKIP；`PARITY_WITH_PLUGINS=1` 且技能桥接就绪时，按同一归一化规则比较技能注册表、技能库基线、各 agent 的 `total`/`enabled`、详情技能清单与 toggle-all `count`（技能/数组元素排序后比较，`id` 掩码、`xxxAt` 掩码）。

**当前结果（2026-12-09，真实运行）**

| 组合 | PASS | DIFF | SKIP | 退出码 |
|---|---:|---:|---:|---:|
| 默认（Rust 不加载插件） | 111 | 0 | 6 | 0 |
| 严格字段存在性（`PARITY_STRICT_PRESENCE=1`，无插件） | 111 | 0 | 6 | 0 |
| 插件模式（`PARITY_WITH_PLUGINS=1`） | 116 | 0 | 1 | 0 |
| 插件 + 严格（`PARITY_WITH_PLUGINS=1 PARITY_STRICT_PRESENCE=1`） | 116 | 0 | 1 | 0 |

- 插件模式实测 Rust 技能桥接就绪：22 项技能；5 个原 SKIP 场景全部 PASS（技能注册表、技能库 22 条 baseline、13 个 targets 的 `total`/`enabled`、`plot-designer` 详情技能清单、toggle-all `count`）。
- 安全回退已验证：`PARITY_WITH_PLUGINS=1` 但找不到 Bun 时自动回退，结果仍为 `111/0/6`；技能桥接超时（模拟 sidecar 启动失败）时输出 WARN 并把 5 个内容场景 SKIP，结果 `111/0/6`。
- 已修复的差异：
  - `ai-config.ssrf_block`：Rust 新增 `AppError::Validation`（400 `VALIDATION_ERROR`），SSRF 校验分支已对齐 TS。
  - 创建/PUT-upsert 响应的可选字段：Rust 按响应类型局部移除 `null` 键（`common::omit_null_keys`），模拟 TS `undefined` 被 `JSON.stringify` 丢弃；列表/详情仍保留 `null`。涉及 projects/chapters/characters/items/locations/foreshadows/earmarks/annotations/outline/notes。
  - 章节回收站/重排/硬删除/级联清理、`PUT` upsert、回收站详情 404、`storyTime` 忽略与 `order` 服务端计算、默认标题重生成、`projects.currentWordCount` 同步。
  - 数据库时间戳统一为「库秒 / API 毫秒」；TS 旧库可直接由 Rust 读写（`verify:rust:db-compat`）。
  - `/api/plugin-manager/*` 经 sidecar 反代，`/api/health` 透传插件状态；未知 `/api/*` 返回 404 JSON 而不是 SPA fallback 的 200 HTML。
- SKIP 说明：默认/严格模式的 6 个 SKIP 为 `stats.detail`（两侧都无该路由）+ 5 个插件依赖项；插件模式下只剩 `stats.detail`。TS 与 Rust sidecar 均由同一份仓库插件代码注册 22 个技能并种入 `skill_library`，因此内容可直接对拍。

实现注意（踩坑）：

- TS 的项目库路径固定为仓库根 `data/projects/{projectId}.db`，不受 `DB_PATH` 影响；脚本记录本次创建的 project id，结束后删除对应 `.db` / `-wal` / `-shm`，避免污染真实数据。
- TS 启动会探测系统代理、加载全部内置插件，通常需 5–15 秒；Rust 需 `MIGRATIONS_DIR` 指向 `packages/db/drizzle`。
- Windows 清理使用 `taskkill /T /F`；脚本先写 `novelmuse:shutdown` 走优雅关闭，超时再强杀进程树。

---

## 5. 当前缺口（截至 2026-12-09）

- 17 个业务模块已全部移植；全工作区 **190 个测试**通过。章节补齐回收站闭环（还原、清空、重排、`?hard=true`、软删级联清理、30 天自动清理、`PUT` upsert、回收站详情 404、`currentWordCount` 同步），角色补齐自动/手动合并，地点补齐 `assign-coords`；项目 `DELETE` 同步删除项目库文件，`PUT` 支持 upsert。
- 时间戳格式：SQLite 存 **Unix 秒**、API 返回**毫秒**，与 TS/Drizzle 完全一致；`now_sec()` / `db_ts_to_ms()` 统一收口，并用 `verify:rust:db-compat` 实测「TS 写库 → Rust 读取」与「Rust 写库仍为秒」。
- 动态插件：Rust 启动时自动拉起 Bun sidecar；sidecar 现在同时挂载内置插件与插件管理器，Rust 反代 `/api/plugins/*` 与 `/api/plugin-manager/*`（Settings 插件管理页可用），`/api/health` 透传 `plugins`（实测 26 条）；技能桥接已完成（sidecar `/internal/ai/skills`，22 项技能、13 个 targets）；`create_plugin` 运行时安装已完成（sidecar `POST /internal/plugins/mount`）。插件 ABI 未迁移（仍依赖 Bun），这是有意的过渡方案。
- AI 层：核心库、A1/A2/A3（配置、对话、流式、工具、扫描、分析、生成、gateway）全部完成；`enableAgent` 用 Chat Completions tool loop 复刻默认工具面（实体工具 + `read_chapter` / `list_chapters` + `web_search`）、system prompt、15 轮上限与事件帧；SDK 特有 handoffs/tracing/guardrails 未使用（TS 侧也未启用）。
- 前端：`apps/web` 构建产物由 Rust 托管（`/`、静态资源、SPA 路由）；`verify:ui:e2e` 用 UI 实际使用的 `@novel-plugins/data-core` 服务层跑项目/章节/角色 CRUD 与回收站还原；开发态可用 `NOVELMUSE_API_TARGET` 把 Vite 代理切到 Rust。
- 桌面端：已支持 `NOVELMUSE_SERVER_ENGINE=rust`（默认 TS），握手打印实际监听端口；sidecar 打包载荷已完成（plugin-host 约 56 MiB，含可选 Bun 约 166 MiB）。
- 对拍：默认/严格 **111 PASS / 0 DIFF / 6 SKIP**，插件/插件严格 **116 PASS / 0 DIFF / 1 SKIP**（仅 `stats.detail`，两侧都没有该路由）。
- 仍存差异（已知且不影响正常 UI 流程）：
  - TS zod v4 校验错误外层形状（`{success:false,error:{name:'ZodError',message}}`）未逐字复刻；Rust 统一返回 `{error:{code,message}}`，前端 ApiClient 同时兼容。畸形 JSON 的 axum 提取错误为 422 text/plain，而 TS 为 400 JSON。
  - 插件 ABI：仍是 Bun sidecar，不是 Rust 原生插件运行时。
  - 真实浏览器 DOM e2e：当前环境无浏览器，只做到前端服务层 e2e。
  - 极端边界：实体 `PUT` upsert 时 TS 允许 body.id 覆盖 path id；Rust 一律用 path id。旧版 Rust 误写的毫秒行与秒行同列混存时排序可能偏移（读取本身有阈值兼容）。
- 主库→项目库历史数据拆分迁移已接入启动流程（失败降级不阻断）。
- 前端重写（2026-12-09 晚，用户改口）：由「暂不重写」改为**全部重写前端**。新工程 `apps/web-rs`（Leptos 0.8 CSR + wasm-bindgen），F0 骨架已可运行（落地页、书架、新建作品、项目章节列表），`verify:web:rs` 通过；详细分批与并行约定见 [`frontend-rust-rewrite.md`](frontend-rust-rewrite.md)。Electron 与 TS 插件 sidecar 暂保留。
- 未替换现有 TS 后端（二者可并行运行），所有改动未提交。

---

## 6. 风险

1. **AI 层体量最大**（约 2.5 万行，占后端 56.5%），其中 tools/skills/agents 与 `@openai/agents` 的语义对齐是主要风险。
2. **插件 ABI**：现有插件依赖 Cordis + Hono + TypeScript 动态 import；Rust 全量替换前必须保留 sidecar，否则破坏「保留动态插件」约束。
3. **双写一致性**：sidecar 与 Rust 同时访问 SQLite 时必须统一 WAL、busy_timeout 与迁移时机。
4. **接口对拍成本**：22 个 router、约 119 个 handler，需要逐条比对请求/响应。

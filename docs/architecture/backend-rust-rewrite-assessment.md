# 砚舟后端 Rust 重写评估

> **状态：历史评估（2026-12-09）。结论已被后续决策推翻** —— 后端 Rust 重写已完成并成为现行默认实现。
> 现行架构与批次进度见 [`rust-rewrite-batches.md`](./rust-rewrite-batches.md) 与 [`apps/server-rs/README.md`](../../apps/server-rs/README.md)；本文仅作决策过程记录保留。
>
> 评估日期：2026-12-09 · 基线：`main@a3360bd`（v1.4.1）
> 范围：`apps/server` + `packages/{core,db,shared}` + `apps/plugins/*/server`
> 不含：`apps/web`（React 前端）、`apps/desktop`（Electron 壳）、`apps/agents`（Python AI 微服务）

---

## 0. 结论摘要

| 问题 | 结论 |
|---|---|
| 能不能用 Rust 重写后端？ | **能，但是一个有条件的 6–10 个月工程**，不是「翻译一遍代码」 |
| 值不值得？ | 若目标是**单二进制、去 Node 运行时、降低内存/启动时间**：值得评估；若目标是**性能**：不值得，瓶颈在 LLM 网络与编辑器 |
| 最大障碍 | **插件系统**（26 个插件 + 运行时动态创建 TS 插件），其次是 **AI 编排流水线的行为回归** |
| 规模 | 后端非测试代码约 **44,100 行**，其中 **56.5% 是 AI 编排**（约 24,900 行） |
| 推荐路径 | ~~先冻结插件动态加载~~（已否决：保留插件）→ **不建议整体重写**；优先 Tauri / Bun / Node SEA 解决分发与资源占用（§9） |
| 粗估工作量 | 单人 **9–12 个月**；3–4 人团队 **4–6 个月**（不含前端与桌面壳） |

> **2026-12-09 决策更新：保留运行时动态插件（AI 创建/热插拔）。** 原方案 A（放弃动态插件）出局。在插件继续以 TypeScript 运行（Hono + Drizzle + `@novel/core` + Node API）的前提下，Rust 只剩「自建 Node 兼容运行时」或「保留 Node 边车」两条路，两者都会抵消重写收益。**修订结论：不建议整体重写后端**，优先 Tauri / Bun / Node SEA。详见 §9。

---

## 1. 后端清点（事实）

### 1.1 代码规模（非测试行）

| 子系统 | 行数 | 说明 |
|---|---:|---|
| `apps/server/src`（非 AI） | 11,766 | 入口、18 个业务模块、24 个 service、中间件、插件宿主 |
| `apps/server/src/ai` | 8,777 | 9 个 agent、工具注册、provider 工厂、上下文构建 |
| `apps/plugins/auto/novel.autowrite/server` | 16,120 | 多智能体写作流水线（最大单块） |
| 其它模式插件 server | 1,275 | bookscan / publish / typography / workbench |
| `packages/db` | 3,819 | 27 张表、双引擎适配、项目分库、迁移 |
| `packages/core` | 1,693 | 插件契约、安装门、事件/钩子、模式 |
| `packages/shared` | 642 | 领域类型（前后端共享 DTO） |
| **合计** | **44,092** | |

AI 相关合计 24,897 行（8,777 + 16,120），占 **56.5%**；CRUD 与基础设施仅约 19,195 行。

### 1.2 接口与协议面

- 22 个路由前缀（18 个核心模块 + 6 个模式插件），约 **119 个 handler**，47 种相对路径模式；
- 49 处 `zValidator` 请求校验；
- 231 处 Drizzle 查询调用点；
- 响应约定：成功 `{ data: ... }`，失败 `{ error: { code, message } }`；
- 流式：SSE，`data: {json}\n\n` + 15 秒 `: keepalive` 注释行；前端按 JSON 对象解析，未使用命名 event；
- 19 个环境变量（`PORT`/`DB_PATH`/`HOST_MODE`/`OPENAI_*`/`OLLAMA_*`/`CUSTOM_AI_*`/`HTTP_PROXY`/`SSRF_*` …）。

### 1.3 数据层

- SQLite，**双引擎**：默认 `better-sqlite3`（WAL），可用 `NOVELMUSE_DB_ENGINE=sqljs` 回退 `sql.js`（WASM，整库 export 落盘）；
- **27 张表**（`plugin_kv`、`users`、`projects`、`chapters`、`characters`、`items`、`locations`、`story_events`、`foreshadows`、`earmarks`、`annotations`、`outline_nodes`、`timeline_events`、`notes`、`snapshots`、`agent_memory` …）；
- **多库架构**：主库 `novelmuse.db` + 每个项目一个 `projects/{id}.db`，运行时按项目打开/缓存/关闭；
- 迁移逻辑一部分在 `packages/db/src/migrate-to-project-dbs.ts`，一部分在插件宿主 `plugin/migrations.ts`。

### 1.4 插件系统（关键）

- 26 个运行时插件：18 个核心模块（内置）+ 1 个插件管理器 + `novel.worldbuilding` + 6 个目录插件；
- 插件形态：内置（TS 直接注册）、目录（`apps/plugins/{manual,auto,shared,local}/<id>/{plugin.json,server/index.ts,web/index.tsx}`）、npm/workspace 包；
- **`apps/plugins/local/` 是 AI 对话运行时动态创建插件的目录** —— 这是「应用内生成并热加载 TypeScript 服务端代码」的产品能力；
- 宿主基于 `@deepseek-ai/cordis 4.0.1` + `dsh-host-webserver`，提供 `ctx.routes / db / ai / events / effect` 扩展点；
- 安装门 `novel-plugin-standard/1.0`（manifest 校验、目录↔模式一致性、依赖排序）与 Guardian（错误归因、隔离、熔断、自动放行）；
- 前端插件 UI 在 Vite 构建期通过 glob 收集，**不依赖服务端下发 JS**；服务端插件负责路由、AI 工具、事件订阅。

### 1.5 运行时与桌面契约

- Node.js 24 固定（`better-sqlite3` 编译于 ABI 137，Node 22 会 `ERR_DLOPEN_FAILED`）；
- Electron 主进程 spawn 本 server：`PORT=0` 随机端口 → stderr 端口握手 → `/api/health` 就绪探针；
- 退出：父进程向 stdin 写 `novelmuse:shutdown\n`，5 秒预算；Windows 信号不可用，只能靠该协议；
- stdout/stderr EPIPE 保护（壳退出后避免自激异常循环）。

### 1.6 测试现状

- 全仓库 59 个测试文件、11,557 行；其中：
  - 插件（主要是 autowrite 流水线）7,742 行；
  - `apps/server` + `packages` 仅 1,990 行（约 10 个文件）；
  - 前端约 1,825 行。
- **后端核心的契约测试覆盖很薄**，多数行为没有可执行的规格。重写前必须先补 characterization tests，否则「改对了没有」无法判断。

---

## 2. 组件可移植性矩阵

| 子系统 | 行数（约） | Rust 难度 | 主要工作 / 风险 |
|---|---:|---|---|
| HTTP 路由 / 中间件 / 静态托管 | 1,500 | **低** | axum + tower-http；CORS、5MB 限制、安全头、SPA fallback 机械移植 |
| 请求校验（zod 49 处） | 融入模块 | **低** | serde + garde/validator；错误码与消息需逐条对齐 |
| 本地用户 / 项目归属 / 项目作用域 | 600 | **低** | 本地单用户，无真实鉴权，去掉 JWT/bcrypt 历史依赖 |
| SQLite 数据层（27 表 / 231 查询） | 3,819 | **中** | sqlx 或 rusqlite；多项目分库、迁移、KV、时间戳/布尔序列化要逐字段对齐 |
| CRUD 模块 + service（17 个） | 7,600 | **中低** | 机械但量大；业务规则（合并相似角色、伏笔阈值、事件去重、章节回收站）需逐条复刻 |
| AI provider / SSE / 工具调用循环 | 8,777 | **中高** | 自研 agent loop 替代 `@openai/agents`；OpenAI/Ollama/自定义、流式 tool_calls、thinking 侧信道、断路器、SSRF/代理 |
| autowrite 多智能体流水线 | 16,120 | **高** | 讨论编排、闸门、记忆水车、质量门、18 个技能提示词；逻辑可移植，但行为验证成本高 |
| 插件宿主 / 安装门 / Guardian / 扫描器 | 3,000+ | **极高** | cordis 无 Rust 对应；动态 TS 插件无法直接运行 |
| 目录插件（6 个） | 1,275 | **中** | 若放弃动态插件，可编译为原生模块；publish/bookscan 有独立业务逻辑 |
| 桌面进程协议（stdin/握手/EPIPE） | 200 | **低** | tokio/std 均可实现，但必须保持字节级兼容 |
| 代理 / SSRF / 限流 / 熔断 | 700 | **低中** | reqwest、tower-governor、自研 IP 段校验；注意 DNS 解析后的二次校验 |

---

## 3. Rust 技术映射

| 现有 | Rust 方案 | 备注 |
|---|---|---|
| Hono 4 + `@hono/node-server` | **axum** + tower / tower-http | 中间件模型接近；SSE 用 `axum::response::sse` |
| zod 4 | **serde** + garde / validator | 需复刻 code/message，前端依赖错误码 |
| Drizzle ORM + better-sqlite3 | **sqlx**（SQLite）或 **rusqlite** | sqlx 可编译期校验 SQL；多库动态路径更适合 rusqlite + 连接池 |
| sql.js 回退 | 不需要 | Rust 自带 SQLite，去掉 WASM 回退与 Node 24 ABI 约束 |
| `@deepseek-ai/cordis` | **无对应** | 必须产品决策：原生模块化 / WASM 插件 / 嵌入 JS 运行时 |
| `@openai/agents` | **自研轻量 agent loop** + `async-openai` | 工具注册表、流式累积、最大轮次、Abort 语义要逐一复刻 |
| undici ProxyAgent | reqwest + 系统代理 | `HTTP(S)_PROXY`/`NO_PROXY` 语义要对齐 |
| bcryptjs / jsonwebtoken | 不需要（本地版） | 仅历史遗留 |
| vitest | `cargo test` + insta / 录制回放 | 先建契约测试夹具 |
| tsx watch | cargo-watch / bacon | 开发体验 |
| Node 子进程 sidecar | 单个 Rust 二进制 | Tauri sidecar 直接内嵌；桌面协议保持兼容 |

---

## 4. 三个硬问题

### 4.1 插件系统：决定项目成败

现有插件是 **TypeScript 模块 + cordis 生命周期 + Hono 路由注册**。Rust 没有等价物。只有三种选择：

| 方案 | 做法 | 代价 | 风险 |
|---|---|---|---|
| **A. 放弃动态插件** | 18 个模块 + 6 个目录插件编译进 Rust；去掉本地/AI 创建插件、插件管理器、Guardian | 4–5 人周 | **产品能力丢失**：AI 造插件、第三方插件生态、热插拔全部消失 |
| **B. 嵌入 JS 运行时** | `rquickjs` / `deno_core` 运行预编译 JS；在 Rust 里重建 `ctx.routes/db/events/kv` 与 Hono 兼容路由 | 10–14 人周 | 高风险：Node API 不可用、cordis 语义重建、性能与维护成本；TS 需先编译 |
| **C. 保留 Node 插件边车** | Rust 核心 + Node 进程只跑插件；跨进程注册路由/事件 | 6–8 人周 | 运维复杂、双运行时、失去单二进制目标；不推荐 |

**结论：如果不先回答「还要不要运行时插件」，就不应该启动重写。** 这是本评估的第一决策点。

> **决策（2026-12-09）：保留运行时动态插件。** 方案 A 出局；修订路线、工作量与建议见 §9。

### 4.2 AI 编排：代码可翻译，行为难验证

- 约 24,900 行 AI 代码中，真正难的不是 Rust 语法，而是：
  - 提示词顺序、上下文裁剪、工具 schema、流式增量与取消语义；
  - autowrite 的阶段状态机、用户闸门、质量门、记忆水车、偏离检测；
  - 模型输出非确定性 ⇒ 无法用「输出完全一致」做验收。
- 可用的验证手段：mock provider、录制真实 SSE 会话回放、对**结构/闸门/状态迁移**做断言，对文本质量做人工抽检。
- **Rust 不会让 AI 更快**（瓶颈是网络与模型），却会让提示词迭代变慢（编译、JSON 处理更笨重）。这是反对「连 AI 一起重写」的最强论据。

### 4.3 API 兼容：没有 OpenAPI，只能靠契约测试

- 119 个 handler、47 种路径模式，前端（含 26 个插件的 UI）直接消费 JSON；
- 易错点：时间戳（Drizzle `integer timestamp` 的毫秒语义）、布尔 0/1、`null` vs 缺失字段、camelCase、错误码、SSE 心跳与结束标记；
- 当前后端契约测试仅约 2,000 行，**不足以保护重写**；
- 必须先做：录制现状响应夹具 → 生成契约测试 → Rust 实现逐条通过。

---

## 5. 工作量估算

假设：熟悉 Rust 的高级工程师；以现有 TS 代码为规格；可参考现有测试与文档；使用 AI 辅助编码。

| 阶段 | 内容 | 人周 |
|---|---|---:|
| P0 | 契约基线：录制 47 条路径的请求/响应 + SSE 会话，建回归夹具 | 2 |
| P1 | 基础设施：axum、配置、日志、错误、CORS、静态托管、健康检查、限流、SSRF/代理、优雅关闭、stdin 协议 | 3 |
| P2 | 数据层：27 表、项目分库、迁移、KV、事务与序列化兼容 | 3 |
| P3 | 18 个模块 + 24 个 service 的 CRUD 与业务规则 | 5 |
| P4 | AI 核心：provider、SSE、工具循环、9 个 agent、上下文构建、技能库 | 8 |
| P5 | autowrite 流水线：讨论编排、闸门、记忆、质量门、18 个技能提示词 | 10 |
| P6 | 插件方案 A（原生模块）：6 个目录插件 + worldbuilding + 模式过滤 | 5 |
| P7 | 兼容与交付：契约测试全绿、e2e、Windows 打包、桌面 sidecar、Docker | 5 |
| P8 | 集成缓冲（经验值 15–20%） | 4 |
| **合计** | 方案 A（放弃动态插件） | **45 人周** |

- **单人**：约 10–12 个月（含缓冲与联调）。
- **3–4 人**（数据/CRUD、AI 核心、autowrite、插件与基础设施并行）：约 **4–6 个月**，依赖 P0 先行。
- 若选方案 B（嵌入 JS 运行时）：**+10–14 人周**，且高风险。
- 不含：React 前端改造、Electron→Tauri、Python agents 重写。

---

## 6. 迁移路径选项

| 路径 | 说明 | 评价 |
|---|---|---|
| **A. Big bang（推荐，若确定要做）** | 新分支完整重写，契约测试驱动，一次性切换 | 后端仅 4.4 万行，边界清晰；避免长期双栈。风险集中在后期联调 |
| **B. Strangler（绞杀者）** | Rust 先接管部分路由，Node 继续服务其余 | 共享同一批 SQLite 文件，**双写者/双宿主**协调复杂；插件宿主无法拆分；不推荐 |
| **C. 混合边车** | Rust 做 CRUD/DB，Node 保留 AI + 插件 | 两套运行时、DB 所有权与事件跨进程；省下的只是 1.9 万行，收益最低 |
| **D. 不重写** | Tauri 换壳 / Bun `--compile` / Node SEA | 单二进制、体积、启动的收益可低成本拿到；若动机只是这些，**优先选 D** |

---

## 7. 风险登记

| 风险 | 概率 | 影响 | 缓解 |
|---|---|---|---|
| 插件能力丢失引发产品倒退 | 高 | 高 | 先做产品决策；方案 A 需明确公告；或预算方案 B |
| AI 输出/流程行为回归 | 高 | 高 | 录制回放 + 结构断言 + 人工抽检；灰度开关；保留旧实现一两个版本 |
| API JSON 形状漂移 | 中 | 高 | P0 契约夹具；逐字段对照；前端契约测试 |
| SQLite 多库/迁移语义差异 | 中 | 中 | 复用现有 DB 文件做对拷测试；迁移脚本双向校验 |
| Rust 团队经验不足 | 中高 | 高 | 至少 2 名熟手；PoC 先行；避免边学边写核心流水线 |
| 双栈过渡期维护成本 | 中 | 中 | Big bang + 短切换窗口；不同时改前端 |
| 桌面集成回归（端口/退出/EPIPE） | 中 | 中 | 字节级复刻协议；Windows 真机 e2e |
| 工期超支 | 高 | 中 | 分阶段 Go/No-Go；PoC 设 kill criteria |
| 提示词迭代变慢 | 中 | 中 | AI 层评估保留 TS 边车（但与单二进制目标冲突，需取舍） |

---

## 8. 建议

### 8.1 先回答三个问题

1. **运行时插件还要不要？**（AI 创建插件、第三方插件、热插拔）
2. **重写的真实动机是什么？** 单二进制/去 Node/内存/启动 → 有解；性能 → 本项目不需要。
3. **能否接受 4–6 个月、3–4 人、零用户可见新功能？**

任一答案为「否」，不建议重写。

### 8.2 若继续：4 周 PoC

**范围**：数据层（27 表读写 + 项目分库 + 迁移）+ `/api/health` + 静态托管 + `projects`/`chapters`/`characters` 三组 CRUD + Electron sidecar 替换。

**验收指标**：

- 范围内容接口契约测试 **100% 通过**（与现实现逐字节对比 JSON）；
- 冷启动 < 100 ms；空闲 RSS < 40 MB；二进制 < 20 MB；
- Windows x64 真机：端口握手、`/api/health`、stdin 关闭、5 秒退出全部通过；
- 现有 SQLite 数据文件可直接打开，无需迁移。

**Kill criteria**：插件方案仍未定；契约差异 > 10%；实际工时 > 估算 1.5 倍。

### 8.3 若动机只是分发与资源占用

优先考虑：

- **Tauri 2 替换 Electron**：安装包与内存显著下降，1–3 周；
- **Bun `--compile` / Node SEA**：单二进制，1–2 周；
- 两者都不动业务代码，收益接近「重写后端」的大部分非功能目标。

---

## 9. 决策更新（2026-12-09）：保留运行时动态插件

产品决策：**保留运行时动态插件**（AI 对话创建插件、目录插件扫描、热插拔）。因此 §4.1 的方案 A（放弃动态插件）不再可选。

### 9.1 插件运行时的真实依赖（决定可行性）

对 `apps/plugins/*/*/server` 的静态清点：

| 依赖 | 出现次数 | 含义 |
|---|---:|---|
| `@novel/core` | 31 | 插件契约、事件、模式 |
| `@novel/db` | 15 | **直接 import Drizzle schema / 操作符** |
| `hono` | 4 | 插件自带 Hono 路由 |
| `node:crypto` | 4 | Node API |
| `child_process` | 1 | `novel.bookscan` 调用外部命令 |
| `ctx.db` | 42 | 其中大量 `ctx.db.project()` / `global()` 返回 **Drizzle 实例**，插件执行任意查询；`ctx.db.kv` 为插件 KV |
| `ctx.ai` | 20 | `agents.run` / `complete` / `skills` / `skillTargets` |
| `ctx.routes` / `ctx.effect` / `ctx.logger` | 21 | 宿主扩展点 |

此外，`create_plugin` 生成的插件代码固定 `import { Hono } from 'hono'` 与 `@novel/core`，使用 ESM/TypeScript、`ctx.db.kv`、`ctx.ai.tools.register`、`ctx.events.on`。

**结论：要「不改插件代码」地保留插件，运行时必须支持**：ESM + TypeScript、npm 模块解析、Hono / Web `Request`/`Response`/`ReadableStream`、与 Drizzle 兼容的**同步** SQLite 驱动、Node 的 `crypto`/`child_process` 子集、cordis 生命周期与宿主扩展点。这已经是一台「Node 兼容运行时」，不是嵌一个 JS 引擎那么简单。

### 9.2 修订后的三条路线

| 路线 | 架构 | 修订工作量 | 风险 | 评价 |
|---|---|---:|---|---|
| **R1. 嵌入 JS 运行时** | Rust HTTP/SQLite/AI + `deno_core`/QuickJS 运行插件；为 Drizzle 提供同步 FFI 驱动；`ctx.ai` 桥接 Rust | **58–68 人周**（原 45 − 原生插件 5 + 运行时 12–18 + 兼容适配 6–10） | **极高** | 等于自建 Node 兼容层；26 个插件 + AI 生成代码逐个验证；V8 仍占 20–40 MB RSS，单二进制收益被侵蚀 |
| **R2. Node 插件边车** | Rust 核心 + Node 进程保留插件宿主与 DB/AI | 25–31 人周（含桥接） | 高 | **架构矛盾**：插件 `ctx.db` 直接跑 Drizzle，DB 必须留在 Node；`ctx.ai` 也在 Node ⇒ Node 边车 ≈ 旧后端，Rust 核心只剩 HTTP/静态，收益很小 |
| **R3. 改插件 ABI** | 插件改为 WASM / 声明式 DSL，Rust 原生加载；重写 6 个目录插件与 AI 造插件能力 | 55–70 人周 | **很高** | **产品变更**：AI 不能再生成 TS 插件，第三方插件生态需迁移；这是重做插件平台，不是重写后端 |

**关键矛盾（必须理解）**：插件通过 `ctx.db.project()` 拿到 Drizzle 实例并**同步**执行任意查询。跨进程/跨语言要维持这个同步 API，只能阻塞式 FFI（R1）或重写 Drizzle 驱动（仍属 R1）；HTTP/IPC 是异步的，无法直接替代。这不是「桥接几个函数」，而是重做数据访问层。

### 9.3 修订建议

1. **不建议整体重写后端。** 保留动态插件后，Rust 化要么自建 Node 兼容运行时（R1），要么留下 Node 边车（R2），两者都把「单二进制、低内存、去 Node」的核心收益抵消掉；R3 则是重做插件平台。
2. **优先解决真实痛点**：
   - 桌面分发 / 内存：**Tauri 2 替换 Electron**（1–3 周，保留 Node sidecar）；
   - 单文件分发：**Bun `--compile` / Node SEA** 做 1–2 周 PoC，重点验证「运行时从磁盘动态加载 TS 插件」是否可用；
   - 性能热点（全文检索、文本处理、导入导出）：Rust 以 NAPI / sidecar 形式局部接入。
3. **若仍要推进 R1/R2**：先做 **2–3 周技术 Spike**，只验证一件事——在 Rust 进程内运行一个**未修改**的 AI 生成插件（Hono 路由 + `ctx.db.kv` + `ctx.ai.tools.register` + TS 动态导入）。Spike 不通过就停止，不要进入全量重写。
4. **修订 Go/No-Go**：只有同时满足「接受自建并长期维护 Node 兼容运行时」「4–5 名熟手」「6–8 个月周期」「插件兼容性可接受降级」才进入 R1；否则保留 TS 后端，用 Tauri / Bun 解决分发问题。

### 9.4 与原始估算的差异

原报告 45 人周的前提是「放弃动态插件、原生移植 6 个目录插件」。保留插件后：

- 原生移植 5 人周 → 变为运行时 + 兼容适配 18–28 人周；
- 总工作量 45 → **58–68 人周**（R1），风险从「中高」升为「极高」；
- 单二进制 / RSS 收益下降：嵌入 V8/QuickJS 后仍有 JS 引擎开销，Node 的 ABI/运维问题部分保留。

---

## 10. 附录：关键文件索引

| 关注点 | 文件 |
|---|---|
| 启动与桌面协议 | `apps/server/src/index.ts` |
| Hono 装配 / CORS / 限制 | `apps/server/src/lib/app-factory.ts` |
| 插件宿主（cordis） | `apps/server/src/plugin/host.ts` |
| 插件安装门 / 守护器 | `packages/core/src/install.ts`、`apps/server/src/plugin/guardian.ts` |
| 插件扫描与模式 | `apps/server/src/plugin/local-scanner.ts`、`packages/core/src/mode.ts` |
| 数据库 Schema（27 表） | `packages/db/src/schema.ts` |
| 主库/项目库/迁移 | `packages/db/src/index.ts`、`project-db.ts`、`migrate-to-project-dbs.ts` |
| AI provider / 代理 / SSRF | `apps/server/src/ai/providers/provider-factory.ts`、`lib/proxy-agent.ts`、`lib/ssrf-guard.ts` |
| AI 工具循环 | `apps/server/src/ai/agents/chat-agent.ts`、`ai/tools/registry.ts` |
| 写作流水线 | `apps/plugins/auto/novel.autowrite/server/` |
| 前端 API 契约 | `apps/plugins/shared/data-core/src/api/apiClient.ts`、`packages/shared/src/index.ts` |
| 桌面进程管理 | `apps/desktop/src/server-process.ts` |

# Bun 运行时支持（目录分发）

> 日期：2026-12-09 · 基线：`main@a3360bd`（v1.4.1）
> 目标：让后端在 **Bun 运行时**下原生运行，保留现有动态插件与 SQLite 数据层
> 形态：源码/目录分发（不是 `bun build --compile` 单文件）
> 结论：**已实现并验证**。Bun 下自动使用内置 `bun:sqlite`；Node 下继续使用 better-sqlite3。

---

## 0. 结论摘要

| 项目 | 结果 |
|---|---|
| Bun 下数据库引擎 | ✅ 自动选择 `bun-sqlite`（`bun:sqlite` + `drizzle-orm/bun-sqlite`） |
| Node 下数据库引擎 | ✅ 保持 `better-sqlite3`（无回归） |
| WAL / busy_timeout / foreign_keys | ✅ 两种引擎均由统一兼容层设置 |
| 主库 + 每项目独立库 | ✅ 创建、读写、LRU、迁移均正常 |
| 动态插件 | ✅ 从磁盘加载，`ctx.db.kv` 全局/项目作用域均可用 |
| 原生引擎 init 失败回退 sql.js | ✅ 已修复并实测（旧实现只捕获适配器创建失败） |
| `bun build --compile` 单文件 | ❌ 仍不兼容外部动态插件的 bare import（见 `bun-single-file-poc.md`） |
| Electron 桌面壳切换到 Bun | ⏳ 未做（仍用 `process.execPath` + tsx） |

---

## 1. 实现结构

### 1.1 新增 `packages/db/src/native-engine.ts`

把「当前运行时用哪个 SQLite 驱动」收口到一个薄抽象层：

- `isBunRuntime()`：检测 `process.versions.bun`
- `detectNativeEngine()`：Bun → `'bun-sqlite'`，Node → `'better-sqlite3'`
- `loadNativeEngine()`：动态加载
  - Bun：`bun:sqlite` + `drizzle-orm/bun-sqlite`
  - Node：`better-sqlite3` + `drizzle-orm/better-sqlite3`
- `applyPragmas()` / `execPragma()`：兼容两种 API
  - better-sqlite3 有 `db.pragma('journal_mode = WAL')`
  - `bun:sqlite` **没有** `.pragma()`，只能用 `db.exec('PRAGMA journal_mode = WAL')`
- `tableInfo()`：`PRAGMA table_info(<table>)` 的统一封装
- `checkpoint()`：`PRAGMA wal_checkpoint(TRUNCATE)` 的统一封装

模块名以变量形式持有（`const BUN_SQLITE: string = 'bun:sqlite'`），避免 TypeScript 在编译期静态解析另一运行时才有的模块。

### 1.2 改造点

| 文件 | 改动 |
|---|---|
| `packages/db/src/adapter.ts` | `DbEngine` 增加 `'bun-sqlite'` |
| `packages/db/src/better-sqlite3-adapter.ts` | 文件名保留；引擎标识动态化；init 改用 `loadNativeEngine()`；`.pragma()` 全部替换为兼容函数 |
| `packages/db/src/project-db.ts` | 项目库连接改用同一原生引擎；`table_info` / checkpoint 走兼容函数 |
| `packages/db/src/migrate-to-project-dbs.ts` | 迁移连接改用原生引擎；PRAGMA 与 checkpoint 走兼容函数 |
| `packages/db/src/index.ts` | 引擎选择按运行时决定；`initDatabase` 捕获 **init 失败**并回退 sql.js；`getMainSqlite()` 同时支持两种原生引擎 |
| `package.json` / `apps/server/package.json` | 新增 Bun 启动脚本 |

### 1.3 引擎选择与回退

启动顺序：

1. `NOVELMUSE_DB_ENGINE=sqljs` → 强制 sql.js
2. 否则按运行时选择原生引擎：
   - Bun → `bun-sqlite`
   - Node → `better-sqlite3`
3. 原生驱动加载失败 → 回退 sql.js
4. 原生驱动加载成功但 `init()` 失败（文件损坏、ABI 不匹配等）→ 关闭原生连接，回退 sql.js

第 4 步是本次修复的关键：旧实现只捕获「适配器创建失败」，而 better-sqlite3 在 Bun 下是**创建成功、init 失败**，于是启动后 `/api/health` 返回 `database: unavailable`。

---

## 2. 使用方式

### 2.1 开发 / 直接运行

```bash
# 仓库根目录
pnpm dev:server:bun      # bun --watch apps/server/src/index.ts
pnpm start:server:bun    # bun apps/server/src/index.ts

# 或直接
bun apps/server/src/index.ts
```

Node 路径保持不变：

```bash
pnpm dev:server
pnpm start:server
```

### 2.2 环境变量

| 变量 | 作用 |
|---|---|
| `DB_PATH` | 主库路径；项目库仍固定在 `<repo>/data/projects/{projectId}.db` |
| `PLUGINS_ROOT` | 插件根目录（默认 `apps/plugins`） |
| `NOVELMUSE_DB_ENGINE=sqljs` | 强制回退 sql.js（两种运行时都适用） |
| `PORT` / `HOST` | 监听地址 |

启动日志会明确打印实际引擎：

```
[DB] 已切换到 bun-sqlite 引擎（WAL 增量写入）
```

或

```
[DB] 已切换到 better-sqlite3 引擎（WAL 增量写入）
```

---

## 3. 验证结果（2026-12-09）

环境：Windows 11 Pro x64、Bun 1.4.5、Node 24.23.0、better-sqlite3 12.11.1。

### 3.1 Bun 运行时

| 检查项 | 结果 |
|---|---|
| `/api/health` | 200，`database: connected` |
| 引擎日志 | `bun-sqlite` |
| 插件 | 26 / 26 `ok` |
| 创建项目 | 201，主库落盘 |
| 创建章节 | 201，项目库 `data/projects/{id}.db` 生成 |
| 章节列表 | 200，正文可读回 |
| 重启后持久化 | ✅ 项目与章节均保留（WAL 落盘正常） |
| 动态插件（磁盘 TS） | 加载成功，状态 `ok` |
| 插件全局 KV | 计数 1 → 2 |
| 插件项目级 KV | 计数 1 → 2（写入项目库） |

### 3.2 Node 回归

| 检查项 | 结果 |
|---|---|
| 引擎日志 | `better-sqlite3` |
| 插件 | 26 / 26 `ok` |
| 项目 / 章节 CRUD | 200 / 201，读写正常 |

### 3.3 回退验证

向 `DB_PATH` 写入非 SQLite 内容后，用 Bun 启动：

```
[DB] 已切换到 bun-sqlite 引擎（WAL 增量写入）
[DB] bun-sqlite 初始化失败，回退 sql.js： file is not a database
```

`/api/health` 仍返回 `database: connected`，26 个插件全部 `ok`。

---

## 4. 兼容性说明

1. **`bun:sqlite` 没有 `.pragma()`**
   已由 `native-engine.ts` 的 `execPragma()/tableInfo()/checkpoint()` 统一处理。新增代码不要直接调用 `.pragma()`。

2. **Drizzle 驱动不同**
   Bun 使用 `drizzle-orm/bun-sqlite`，Node 使用 `drizzle-orm/better-sqlite3`。两者查询构造器 API 一致，`DrizzleDb` 类型继续复用。

3. **事务 API**
   `bun:sqlite` 与 better-sqlite3 都支持 `db.transaction(fn)`；插件迁移代码无需改动。

4. **`getMainSqlite()` 语义变化**
   现在返回「任一原生引擎的原始连接」，不再只限 better-sqlite3。sql.js 下仍返回 `null`。

5. **脚本仍是 Node-only**
   `scripts/` 与 `packages/db/check-migration.cjs` 直接 `import Database from 'better-sqlite3'`，需要用 Node 运行。

6. **单文件编译仍不可行**
   `bun build --compile` 会切断外部动态插件对 bare specifier（`hono`、`@novel/core`）的解析。目录分发不受影响。

---

## 5. 未覆盖

- Electron 桌面壳仍以 `process.execPath` + tsx 拉起 server；若要在桌面端改用 Bun，需要把 Bun 二进制纳入打包布局并调整 `ServerProcessController.spawnChild()`。
- Web 生产构建与静态托管。
- SSE / AI 对话（需要真实 provider 与 API Key）。
- Linux / macOS 验证。
- 大项目下的 WAL 写性能基准。

---

## 6. 回滚

任一运行时都可显式回退：

```bash
NOVELMUSE_DB_ENGINE=sqljs pnpm start:server
```

或在桌面端继续使用原有 Node 启动方式。数据文件格式不变（标准 SQLite），三种引擎可互换读取。

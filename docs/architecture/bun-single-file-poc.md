# Bun 单文件 PoC 报告

> 日期：2026-12-09 · 基线：`main@a3360bd`（v1.4.1）
> 目标：验证「Bun 编译成单个 exe」能否在保留运行时动态插件的前提下替代 Node 后端
> 结论：**Bun 作为运行时可用；`bun build --compile` 单文件与现有动态插件标准不兼容**

---

## 0. 结论摘要

| 问题 | 结果 |
|---|---|
| Bun 能否直接跑现有 server（源码模式）？ | ✅ **可以**。30/30 插件挂载成功，CRUD、KV、动态 TS 插件全部通过 |
| `bun build --compile` 单文件能否启动？ | ✅ **可以**。114 MB exe，冷启动约 0.39–0.44 s，核心 API 与 DB 正常 |
| 单文件能否加载**现有动态插件**？ | ❌ **不能**。插件里的 bare specifier（`hono`、`@novel/core`）在编译态下无法解析 |
| 单文件能否加载**预打包插件**？ | ✅ **可以**。插件先 `bun build` 成单 JS（46 KB），编译态可正常加载 |
| better-sqlite3 能否在 Bun 下运行？ | ❌ **不能**。Bun 明确报 `ERR_DLOPEN_FAILED: 'better-sqlite3' is not yet supported in Bun` |
| 自动回退 sql.js 是否生效？ | ✅ **已修复**。init 失败现在会回退 sql.js；Bun 下另已新增 `bun:sqlite` 适配器（见 `bun-runtime.md`） |
| 单文件是否更省内存？ | ❌ **没有**。RSS 约 130–150 MB，与 Bun 源码模式（约 136 MB）相当 |

**一句话：Bun 是很称职的 Node 替代运行时，但 `--compile` 单文件会切断动态插件对 npm 包的 import；而「动态插件」正是本次要求保留的能力。**

---

## 1. 环境与方法

| 项 | 值 |
|---|---|
| OS | Windows 11 Pro（win32 x64） |
| Bun | **1.4.5**（便携安装，未写入系统目录） |
| Node | 24.23.0（仅用于 pnpm 安装与对照） |
| pnpm | 11.8.0 |
| DB 引擎 | **sql.js**（`NOVELMUSE_DB_ENGINE=sqljs`） |
| 安装方式 | `pnpm install --filter "@novel/server..." --frozen-lockfile --ignore-scripts` |

> 说明：为缩短 PoC，依赖安装使用了 `--ignore-scripts`（跳过原生构建）。`better-sqlite3` 随后用 `npm rebuild` 单独构建，用于验证 Bun 兼容性；Web 依赖未完整安装，**静态页面托管未测试**。

PoC 产物（均在仓库外，可删除）：

- 工具：`C:\Users\1\.poc-tools\{node,bun,npm-global}`
- 编译产物：`C:\Users\1\.poc-tools\yanzhou-dist\yanzhou-server.exe`
- 临时插件：`C:\Users\1\.poc-tools\poc-plugins`
- 日志/DB：`C:\Users\1\.poc-tools\yanzhou-data`
- 复现脚本：`C:\Users\1\.poc-tools\run-poc*.sh`

仓库内未修改源码，只新增本报告（与之前的 Rust 评估报告）。

---

## 2. 测试结果

### 2.1 Bun 源码模式（`bun apps/server/src/index.ts`）

- 启动到 `/api/health` 200：**527 ms**
- 插件：**30 / 30 全部 ok**（26 个原有 + 4 个 PoC）
- 常驻内存：约 **136 MB**（tasklist）
- 验证通过：
  - `GET /api/health` → 200
  - `GET/POST /api/projects` → CRUD 正常，SQLite 落盘
  - 运行时扫描 `apps/plugins/local/poc.testplugin/server/index.ts` 并挂载
  - 插件路由 `GET /api/plugins/poc-testplugin/ping` → 200，KV 计数 1 → 2
  - 插件内 `ctx.db.kv`、`ctx.ai.tools.register`、`ctx.events.on`、`ctx.logger` 均可用
  - 系统插件（autowrite、typography、publish、bookscan）全部 `ok`

### 2.2 单文件模式（`bun build --compile`）

```bash
bun build apps/server/src/index.ts --compile \
  --outfile C:/Users/1/.poc-tools/yanzhou-dist/yanzhou-server.exe
# [142ms] bundle 1074 modules
# [741ms] compile
```

| 指标 | 结果 |
|---|---|
| 产物体积 | **114 MB**（zip 压缩后 **52 MB**） |
| 冷启动到 health 200 | **387–437 ms** |
| 常驻内存 | **130–151 MB** |
| 核心 API / DB | ✅ 正常 |
| 插件总数 | 32（26 原有 + 6 PoC） |
| 插件成功 | 26 / 32 |
| 插件失败 | **6 个**（见下） |

失败插件与原因：

| 插件 | 原因 |
|---|---|
| `novel.bookscan` | `Cannot find package 'hono'` |
| `novel.publish` | `Cannot find package 'hono'` |
| `novel.autowrite` | `Cannot find package 'hono'` |
| `novel.typography` | `Cannot find package 'hono'` |
| `poc.testplugin`（模拟 AI 生成） | `Cannot find package 'hono'` |
| `poc.coreimport`（模拟 workspace 导入） | `Cannot find package '@novel/core'` |

其余 2 个目录插件（两个 workbench）server 入口为空，正常加载；18 个核心模块、插件管理器和 worldbuilding 在构建期打包进 exe，不受影响。

### 2.3 动态插件导入能力矩阵

| 插件里的导入方式 | Bun 源码模式 | `--compile` 单文件 |
|---|---|---|
| 相对路径 `./helper.ts` | ✅ | ✅ |
| `node:fs` / `node:path` / `node:crypto` | ✅ | ✅ |
| `file:///.../hono/dist/index.js` | ✅ | ✅ |
| **`import { Hono } from 'hono'`** | ✅ | ❌ |
| **`import { ... } from '@novel/core'`** | ✅ | ❌ |
| 预打包后的单 JS 文件 | ✅ | ✅ |

> 把 `node_modules/hono` 复制到插件目录、exe 目录、仓库根目录，均**不能**解决 bare specifier 解析问题。

### 2.4 预打包插件（可行的绕过方案）

```bash
bun build apps/plugins/local/poc.bundled/src.ts \
  --target=bun --outfile apps/plugins/local/poc.bundled/server/index.js
# 46.77 KB，Hono 已内联
```

把 manifest 的 `serverEntry` 指向该 JS 后：

- 编译态：`{"id":"poc.bundled","status":"ok"}` ✅
- `GET /api/plugins/poc-bundled/ping` → 200，KV 计数连续递增 ✅

### 2.5 单文件自包含性

把 exe 复制到独立目录（无 `node_modules`、无 sql.js 文件），从该目录启动：

- `db=connected`，核心 API 正常，启动 437 ms
- 说明 sql.js 的 WASM 已被嵌入 exe；核心后端确实是一个自包含单文件

---

## 3. 根因

1. **Bun 编译态的外部动态 import 不走 npm 解析**
   `--compile` 把入口依赖图固化为虚拟文件系统。运行时 `import("file:///...plugin.ts")` 可以读取磁盘文件，但该文件内部的 bare specifier（`hono`、`@novel/core`）只会在「已嵌入的模块图」里查找，不会去磁盘 `node_modules` 解析。因此相对导入、`node:` 内置模块、`file://` 绝对路径都能用，唯独包名不行。

2. **现有插件标准正是以 bare specifier 为基础**
   - 6 个目录插件中 4 个 `import { Hono } from 'hono'`；
   - `create_plugin` 生成的 AI 插件模板固定 `import { Hono } from 'hono'` 与 `@novel/core`；
   - 插件还大量 `import { eq } from '@novel/db'`（静态清点：`@novel/core` 31 次、`@novel/db` 15 次、`hono` 4 次）。

3. **Bun 不支持 better-sqlite3**
   better-sqlite3 使用 V8 原生 API（非 N-API），Bun 明确拒绝加载。现有默认引擎不可用，只能：
   - 显式 `NOVELMUSE_DB_ENGINE=sqljs`；或
   - 新增 `bun:sqlite` 适配器（Drizzle 官方有 `drizzle-orm/bun-sqlite`）。

4. **自动回退逻辑（已修复）**
   旧 `ensureEngineSelected()` 只捕获「适配器创建失败」，不捕获 `adapter.init()` 抛错；better-sqlite3 在 Bun 下创建成功、init 失败，导致 `database: unavailable`。现已在 `initDatabase()` 中捕获 init 失败并回退 sql.js；Bun 下同时新增 `bun:sqlite` 适配器，不再依赖 better-sqlite3。详见 `bun-runtime.md`。

---

## 4. 方案与代价

| 方案 | 做法 | 代价/工作量 | 是否满足「单文件 + 动态插件」 |
|---|---|---|---|
| **A. 插件预打包** | 写入/安装插件后，用 `bun build` 打成单 JS；manifest 指向 bundle | 2–3 人周；运行时需要 bundler（esbuild 二进制约 10 MB，或嵌入 esbuild-wasm）；AI 造插件多一步构建 | ✅ 可以，但不是「纯」单文件（除非嵌入 bundler） |
| **B. 改插件标准** | 禁止 bare specifier；改用注入全局 SDK 或 `file://` 导入；迁移 6 个插件与 AI 模板 | 3–6 人周；autowrite 有 31 处 `@novel/core`、15 处 `@novel/db`，迁移风险高 | ✅ 可以，但属于插件平台变更 |
| **C. 按目录分发** | Bun 运行时 + 应用 bundle + `node_modules` + 插件目录 | 约 1 人周 | ❌ 不是单文件；但保留全部能力 |
| **D. 保持 Node + Tauri/Electron** | 不动后端，桌面壳换 Tauri | 1–3 人周 | ❌ 不涉及 Bun；但解决桌面分发 |
| **E. 新增 `bun:sqlite` 适配器** | `packages/db` 增加 Bun 适配器，默认引擎按运行时选择 | ✅ **已实现**（见 `bun-runtime.md`） | 与单文件无关，但 **Bun 路线必做**（否则只能用 sql.js） |

补充：

- Bun 自身 `bun.exe` 为 **111 MB**，Node 24 `node.exe` 为 **87 MB**；编译后 114 MB。**Bun 不省分发体积**，收益在启动、内置 TS、无 Node ABI 绑定。
- sql.js 采用「整库导出落盘」，大项目（百万字级）写入放大会成为性能风险；`bun:sqlite` 适配器可消除该风险。

---

## 5. 建议

1. **如果「保留动态插件」是硬约束**：不要把 `bun --compile` 单文件作为交付形态；现有插件标准与编译态解析模型冲突。
2. **Bun 仍值得采用**（作为 Node 替代）：
   - 源码/目录分发：30/30 插件通过，改造量最小；
   - `bun:sqlite` 适配器与引擎回退逻辑均已实现（见 `bun-runtime.md`），Bun 路线可直接使用。
3. **如果「单文件」是硬约束**：优先 **方案 A（插件预打包）**，并为 AI 造插件增加构建步骤；或 **方案 B** 修订插件标准。两者都需要产品层面确认，不能只靠打包配置解决。
4. **如果只是桌面分发/体积**：Tauri 换壳（1–3 周）比 Bun 单文件更直接，且不影响插件生态。
5. 生产化 Bun 路线的粗略预算：**4–6 人周**（Bun 适配器 + 预打包管线 + 打包测试），残余风险集中在 AI 动态插件与 sql.js 性能。

---

## 6. 复现命令

```bash
# 1) 源码模式（推荐先跑这个）
PLUGINS_ROOT=G:/zhouyan/apps/plugins \
DB_PATH=C:/Users/1/.poc-tools/yanzhou-data/novelmuse.db \
NOVELMUSE_DB_ENGINE=sqljs PORT=3799 HOST=127.0.0.1 \
bun apps/server/src/index.ts

# 2) 编译单文件
bun build apps/server/src/index.ts --compile \
  --outfile C:/Users/1/.poc-tools/yanzhou-dist/yanzhou-server.exe

# 3) 运行单文件
PLUGINS_ROOT=G:/zhouyan/apps/plugins \
DB_PATH=C:/Users/1/.poc-tools/yanzhou-data/compiled/novelmuse.db \
NOVELMUSE_DB_ENGINE=sqljs PORT=3800 HOST=127.0.0.1 \
C:/Users/1/.poc-tools/yanzhou-dist/yanzhou-server.exe

# 4) 预打包一个插件
bun build apps/plugins/local/poc.bundled/src.ts --target=bun \
  --outfile apps/plugins/local/poc.bundled/server/index.js
```

---

## 7. PoC 未覆盖

- Web 生产构建与静态托管（未完整安装 Web 依赖）
- SSE / AI 对话与写作流水线（需要真实 provider 与 API Key）
- 大项目下的 sql.js 写入性能
- ~~Bun 下 `better-sqlite3` 的替代适配器（`bun:sqlite`）尚未实现~~ → 已实现，见 `bun-runtime.md`
- Linux/macOS 打包
- 桌面端（Electron/Tauri）集成

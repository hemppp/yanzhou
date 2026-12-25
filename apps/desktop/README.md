# 砚舟桌面端（Electron）

> **状态：历史/回退实现。** 当前默认桌面发布壳为 **Tauri 2**（见 [`apps/desktop-tauri/README.md`](../desktop-tauri/README.md)）；本目录保留为历史/回退实现，不再作为默认发布壳。

主进程位于 `src/`，内嵌后端子进程。后端默认使用 **TS server**
（`apps/server/src/index.ts`，tsx 加载）；也可通过环境变量切换到 **Rust server**
（`apps/server-rs` 的 `novel-server-rs`）。

## 引擎开关

| 环境变量 | 取值 | 默认 | 说明 |
|---|---|---|---|
| `NOVELMUSE_SERVER_ENGINE` | `ts` / `rust` | `ts` | 选择内嵌后端引擎；其它取值会 WARN 并回退 `ts` |
| `NOVELMUSE_RUST_SERVER_BIN` | 绝对路径 | 未设置 | 显式指定 Rust 二进制；设置后若不存在则**直接报错**（不回退其它路径） |

启动时主进程日志会打印 `后端引擎：<ts|rust>` 与实际二进制来源，便于确认。

## Rust 二进制定位

`src/rust-binary.ts` 按以下顺序解析（命中即返回）：

1. `NOVELMUSE_RUST_SERVER_BIN`（显式覆盖；不存在则失败）
2. 开发态：`apps/server-rs/target/debug/novel-server-rs[.exe]`
3. 开发态：`apps/server-rs/target/release/novel-server-rs[.exe]`
4. 打包态：`<process.resourcesPath>/server-rs/novel-server-rs[.exe]`

开发态若都没有，先构建：

```bash
# 调试构建（最快）
cargo build --manifest-path apps/server-rs/Cargo.toml -p novel-server-rs

# 发布构建（体积/性能更好，打包推荐）
pnpm build:server:rust
```

## 环境变量语义

Rust 与 TS 使用同名变量（`HOST` / `PORT` / `DB_PATH` / `PLUGINS_ROOT` 等），
但桌面端为 Rust 引擎额外做了两件事（见 `src/env.ts`）：

- **`PORT` 由桌面端预先选定**：Rust 现已打印监听器实际端口（`PORT=0` 也可用），
  但 Rust 模式下主进程仍先用 `pickFreePort()` 挑选空闲端口再注入，
  让桌面端提前知道端口并避免绑定竞态（TS 模式仍用 `PORT=0`）。
- **`MIGRATIONS_DIR`**：打包态指向 `<userData>/app-runtime/app-server/packages/db/drizzle`，
  开发态指向 `<repo>/packages/db/drizzle`。
- 开发态额外显式注入 `PLUGINS_ROOT=<repo>/apps/plugins`（与 TS 默认语义一致）。
- Rust 进程不需要 `ELECTRON_RUN_AS_NODE`，该键在 Rust 模式下被移除。

端口握手、健康探针、日志接管、崩溃重启、stdin 优雅关停（`novelmuse:shutdown`）
全部复用 `ServerProcessController`。

## 回退策略

- **TS 引擎**：沿用既有策略 —— 首选 `node --import tsx`，失败且 tsx CLI 存在时回退
  `tsx/dist/cli.mjs`。
- **Rust 引擎**：**不静默回退到 TS**。Rust 启动失败（找不到二进制、握手超时、
  早退等）会直接弹出错误对话框并退出，错误里注明「显式选择，不会回退到 TS」，
  避免误以为在验证 Rust 实际却跑了 TS。

## 打包 Rust 引擎

Rust 二进制是可选项，默认 `build` / `dist` 仍只打 TS 引擎。要随安装包分发 Rust：

```bash
# 1) 先构建 release 二进制
pnpm build:server:rust

# 2) 生成载荷 + 投递二进制 + sidecar（含可选 Bun）到 apps/desktop/payload/server-rs/
pnpm --filter @novel/desktop rust:payload

# 3) 打包（NSIS / 免安装目录）
pnpm --filter @novel/desktop dist:rust
pnpm --filter @novel/desktop dist:rust:dir
```

`electron-builder.yml` 与 `package.json` 的 `build.extraResources` 均包含：

```yaml
- from: payload/server-rs
  to: server-rs
```

即安装包内为 `resources/server-rs/novel-server-rs.exe`，与打包态解析路径一致。
`scripts/build-rust-server.mjs` 在找不到二进制时不会失败，只保留空目录并 WARN，
因此纯 TS 打包链路不受影响。

> 注意：`build-server-payload.mjs` 会清空整个 `payload/`，所以 `build-rust-server.mjs`
> 必须在其**之后**运行（`rust:payload` / `dist:rust*` 脚本已按此顺序编排）。

> 番茄藏书已改为 Rust 内置模块（`/api/fanqie/*`，见
> [`docs/design/fanqie-rust-module.md`](../../docs/design/fanqie-rust-module.md)），原 TS 插件
> `novel.tomatodl` 已从 `scripts/build-server-payload.mjs` 的 seed 清单与 payload 中移除。

### 插件 sidecar 载荷（Bun）

Rust 引擎把 `/api/plugins/*` 反向代理到 Bun 启动的 `plugin-host.ts`。该脚本复用
`apps/server/src/plugin/*`、`packages/db` 等 TypeScript 源码，因此安装包必须自带
这些源码与运行期依赖。`scripts/build-plugin-host-payload.mjs` 生成：

```
payload/server-rs/
  novel-server-rs.exe                 # build-rust-server.mjs 投递
  bun/                                # 可选：随包 Bun
    bun.exe
    bun-version.txt
    BUN-LICENSE.txt
  plugin-host/                        # sidecar 运行时根（保持仓库形状）
    apps/server-rs/sidecar/plugin-host.ts
    apps/server/{src,package.json,tsconfig.json}
    packages/{core,db,shared}/**      # db 含 drizzle/ 迁移
    node_modules/@novel/{core,db,shared}
    node_modules/@novel-plugins/worldbuilding
    node_modules/<第三方闭包>          # hono / @deepseek-ai/* / drizzle-orm / sql.js ...
    pnpm-workspace.yaml               # env.ts / db 用它定位「仓库根」
    package.json / tsconfig.json
```

安装包内对应 `resources/server-rs/plugin-host/`。生成命令：

```bash
# 只生成 sidecar 载荷（Bun 二进制的查找见下）
pnpm --filter @novel/desktop plugin-host:payload

# 验证时输出到临时目录（不会污染 payload/，也不影响已有数据）
node apps/desktop/scripts/build-plugin-host-payload.mjs --out D:/tmp/rust-payload
```

`plugin-host.ts` 里唯一一处相对 db 导入（`../../../packages/db/src/index.ts`）在
载荷中被改写为 `@novel/db`：因为 `packages/db` 与 `node_modules/@novel/db` 是两份
物理副本，若两边都加载会形成两个 `@novel/db` 模块实例（`initDatabase` 在 A 实例、
业务 `getDb()` 查 B 实例），`/api/health` 会报 `database: unavailable`。统一走
`@novel/db` 后是单实例；`apps/server-rs/**` 源文件不改。

**Bun 策略（优先随包投递，缺失时可外部提供）**

`build-plugin-host-payload.mjs` 按以下顺序查找 Bun 并复制到 `payload/server-rs/bun/`：

1. `--bun <path>` / `NOVELMUSE_BUN_BIN` / `BUN_BIN`
2. `node_modules/.bin/bun`
3. `PATH` 中的 `bun`
4. `~/.bun/bin/bun[.exe]`

找不到时**不失败**，只 WARN：Rust 核心业务不受影响，`/api/plugins/*` 降级为 503。
此时运行环境可显式提供 `NOVELMUSE_BUN_BIN` 或 `BUN_BIN`（桌面端会把前者映射为
Rust 读取的 `BUN_BIN`），或把 `bun` 放进 `PATH`。`--no-bun` 可显式跳过复制。

- **许可**：Bun 以 MIT 许可分发（`bun/BUN-LICENSE.txt` 记录版本与许可链接）。
- **体积**：Windows x64 单文件约 110 MiB（1.4.5 实测 115,378,776 B）；sidecar
  本身实测约 56 MiB / 5,689 文件（见下方验证）。
- **平台**：本仓库只产出 Windows x64 安装包（D1）；如在其它平台打包，需要投递
  对应平台的 Bun 可执行文件（脚本按 `process.platform` 选择 `bun[.exe]`）。
- 仓库不提交 Bun 二进制：`apps/desktop/payload/` 已在 `.gitignore` 中。

## Rust 模式的 sidecar 环境注入

`src/env.ts` 只在 `engine === 'rust'` 时补充以下变量（TS 模式完全不变）：

| 变量 | 打包态 | 开发态 |
|---|---|---|
| `PLUGIN_HOST_PORT` | 主进程 `pickFreePort()` 选出（≠ Rust `PORT`） | 同左 |
| `PLUGIN_HOST_URL` | `http://127.0.0.1:<PLUGIN_HOST_PORT>` | 同左 |
| `PLUGIN_HOST_SIDECAR` | `<resources>/server-rs/plugin-host/apps/server-rs/sidecar/plugin-host.ts` | `<repo>/apps/server-rs/sidecar/plugin-host.ts` |
| `BUN_BIN` | `NOVELMUSE_BUN_BIN` > `<resources>/server-rs/bun/bun.exe` > 宿主 `BUN_BIN` > PATH 中的 `bun` | 沿用宿主 `NOVELMUSE_BUN_BIN`/`BUN_BIN`（或 PATH） |
| `PLUGINS_ROOT` | `<userData>/plugins`（沿用既有注入） | `<repo>/apps/plugins` |
| `DB_PATH` | `<userData>/data/novelmuse.db`（沿用既有注入） | `<repo>/data/novelmuse.db` |

`PLUGIN_HOST_PORT` / `PLUGIN_HOST_URL` 必须是具体端口：Rust 的 `SidecarConfig`
把端口原样传给 Bun 并据此做 `/api/health` 探针，`0` 不可用。磁盘插件的
`hono` 等依赖仍通过 `resources/app-server/node_modules` 的
`<userData>/plugins/node_modules` junction（D7.4）解析，与引擎选择无关。

## 已知限制

- **前端静态资源**：Rust server 已支持 `WEB_DIST_PATH`（`ServeDir` + SPA 回退
  `index.html`，未匹配路径返回 200）。打包态沿用 TS 的 `WEB_DIST_PATH` 注入逻辑；
  开发态仍可用 `NOVELMUSE_DEV_SERVER_URL` 指向 vite dev server。
- **插件 sidecar 依赖 Bun**：未随包投递 Bun 且目标机没有 `bun` / `BUN_BIN` 时，
  Rust 的 sidecar 启动失败，`/api/plugins/*` 按设计降级为 503（核心写作业务不受影响）。
  可设置 `PLUGIN_HOST_DISABLE=1` 明确跳过 sidecar 启动。
- 开发态 Rust 引擎的 sidecar 使用仓库内路径（`PLUGIN_HOST_SIDECAR` 已显式注入），
  但仍需本机安装 Bun 或设置 `BUN_BIN` / `NOVELMUSE_BUN_BIN`。

## 验证

```bash
pnpm --filter @novel/desktop type-check              # tsc --noEmit
pnpm --filter @novel/desktop test                    # rust-binary 路径解析单测（node --test）

# sidecar 载荷生成（输出到临时目录，便于检查产物树与体积）
node apps/desktop/scripts/build-plugin-host-payload.mjs --out D:/tmp/rust-payload
```

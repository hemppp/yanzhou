# novel-plugin-host —— 动态插件兼容层

现有插件是 **TypeScript + Cordis + Hono**，运行时从磁盘动态 import。在插件 ABI
（WASM/WASI 或子进程协议）落地前，Rust server 不直接执行插件，而是：

```text
浏览器 / 桌面端
      │  /api/plugins/*
      ▼
Rust server (novel-server-rs)
      │  反向代理（本 crate 的 router）
      ▼
Bun sidecar (apps/server-rs/sidecar/plugin-host.ts)
      │  复用 apps/server/src/plugin/*
      ▼
内置 + 本地 TS 插件（Cordis fiber）
```

Rust 只代理 `/api/plugins/*`；sidecar 自己提供 `/api/health`（插件 id/status 列表，
供 supervisor 做就绪探测，也是现有 TS 后端的同一健康接口）。

## 1. 启动 sidecar

Bun 不在 PATH 时先指定绝对路径：

```bash
C:/Users/1/.poc-tools/bun/bun.exe apps/server-rs/sidecar/plugin-host.ts
```

或由 Rust 侧托管（推荐，见 §3）：设置 `BUN_BIN` 后调用 `Supervisor::start()`。

sidecar 启动完成后打印：

```text
[plugin-host] ready → http://127.0.0.1:3780（HOST_MODE=all，本地插件 5 个，拒绝 0 个）
```

验证：

```bash
curl http://127.0.0.1:3780/api/health
# {"status":"ok","database":"connected","pluginStandard":"1.0.0","hostMode":"all",
#  "plugins":[{"id":"novel.projects","status":"ok",...}, ...],"timestamp":...}
```

## 2. 环境变量

| 变量 | 作用域 | 默认值 | 说明 |
|---|---|---|---|
| `PLUGIN_HOST_PORT` | sidecar / supervisor | `3780` | sidecar 监听端口；由 supervisor 注入子进程 |
| `PLUGIN_HOST_BIND` | sidecar | `127.0.0.1` | 设为 `0.0.0.0` 才对外监听 |
| `PLUGINS_ROOT` | sidecar | `<repo>/apps/plugins` | 插件根（含 `manual/auto/shared/local`）；兼容旧名 `PLUGINS_DIR` |
| `DB_PATH` | sidecar | `<repo>/data/novelmuse.db` | 与 Rust server 共用；插件 KV / 项目库 / 鉴权需要 |
| `HOST_MODE` | sidecar | `all` | `all` / `manual` / `auto`，沿用现有插件宿主过滤语义 |
| `PLUGIN_HOST_URL` | Rust proxy | `http://127.0.0.1:<port>` | 反向代理目标；设置后不再自动推导 |
| `PLUGIN_HOST_CMD` | supervisor | 见下 | 完整启动命令；**含空格的路径请用引号** |
| `BUN_BIN` | supervisor | `bun` | Bun 可执行文件绝对路径 |
| `PLUGIN_HOST_SIDECAR` | supervisor | `<repo>/apps/server-rs/sidecar/plugin-host.ts` | 入口脚本覆盖 |
| `PLUGIN_HOST_READY_TIMEOUT_SECS` | supervisor | `15` | 等待 `/api/health` 的超时 |
| `PLUGIN_HOST_SHUTDOWN_TIMEOUT_SECS` | supervisor | `5` | stdin 关闭协议后的等待超时 |

默认启动命令等价于：

```text
${BUN_BIN:-bun} ${PLUGIN_HOST_SIDECAR:-<repo>/apps/server-rs/sidecar/plugin-host.ts}
```

## 3. Rust 侧 API

```rust
let mut supervisor = novel_plugin_host::Supervisor::from_env();
let base_url = match supervisor.start().await {
    Ok(url) => Some(url),
    Err(err) => {
        // 不 panic：代理层会返回 SERVICE_UNAVAILABLE
        tracing::error!("插件 sidecar 启动失败: {err}");
        None
    }
};
let app = axum::Router::new()
    // ... 其它路由
    .merge(novel_plugin_host::router(base_url));

// axum::serve(...).with_graceful_shutdown(...).await?;
supervisor.shutdown().await;
```

- `Sidecar::spawn`：启动、接管 stdout/stderr（逐行写入 tracing target `plugin_sidecar`）、
  轮询 `/api/health`（默认 15s），失败时回收子进程并返回 `AppError::Unavailable`。
- `Supervisor`：`start` / `ensure_started` / `shutdown`，`Drop` 时兜底 kill。
- `router(Option<String>)`：保留原签名；`None` 时所有 `/api/plugins/*`
  （含 `/api/plugins`）返回 **503 `SERVICE_UNAVAILABLE`**，不会静默 404。

> 本批次按文件所有权约定**未修改** `crates/server/src/main.rs`。接线只需把上面的
> `Supervisor` 片段加进启动流程，并在 `serve` 返回后调用 `shutdown().await`
> （现有 `crates/server` 已依赖本 crate）。

手动验证 supervisor（会真正拉起 Bun 并请求 health）：

```bash
BUN_BIN=C:/Users/1/.poc-tools/bun/bun.exe \
    cargo run -p novel-plugin-host --example sidecar_probe
```

## 4. 关闭协议

与桌面端 `apps/server/src/index.ts` 完全一致：父进程向子进程 stdin 写入一行

```text
novelmuse:shutdown
```

sidecar 收到后 `dispose()` Cordis 宿主、关闭项目库/主库（sql.js 回退引擎下必须落盘）
再退出。`Supervisor::shutdown` 先写该 token，超时（默认 5s）后 `kill`。
`SIGINT` / `SIGTERM` 也走同一关闭路径。

## 5. 与 TS 后端的边界

- sidecar **不**复制插件代码：直接 `import` `apps/server/src/plugin/host.ts`、
  `builtin.ts`、`local-scanner.ts`、`kv-service.ts`，插件标准与安装门完全复用。
- `apps/server/src/index.ts` 耦合了完整后端（静态资源、章节回收站定时器、全部业务入口、
  固定 `PORT`），sidecar 没有 import 它，而是在自己的文件里实现了最小启动逻辑；
  行为差异仅为「不启动前端静态服务、不注册回收站定时器」。
- 不修改现有 TS 插件与 `docs/architecture/plugin-standard.md`；不涉及 Rust/WASM 插件 ABI。
- sidecar 与 Rust server 共用同一个 SQLite 文件。Bun 下 `@novel/db` 使用
  `bun:sqlite`（WAL），并发读写由 SQLite 自身加锁；若强制 `NOVELMUSE_DB_ENGINE=sqljs`
  （整库内存快照），不建议两个进程同时写同一库。

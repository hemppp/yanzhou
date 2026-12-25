# novel-server-rs

砚舟后端的 Rust 重写工作区。

## 当前状态

- ✅ axum 入口、健康检查、优雅退出
- ✅ SQLite 主库 + 每项目独立库（LRU 5）
- ✅ Drizzle SQL 迁移复用 + 旧库补列
- ✅ 主库→项目库拆分迁移（启动时自动执行，失败降级）
- ✅ 17 个业务模块（projects / chapters / characters / items / locations / events / foreshadows / earmarks / annotations / outline / timeline / notes / references / snapshots / stats / search / credits）
- ✅ 插件 sidecar：启动时自动拉起 Bun 宿主，`/api/plugins/*`、`/api/plugin-manager/*` 反代 + 技能桥接
- ✅ 番茄藏书内置模块 `novel-fanqie`：`/api/fanqie/*` 8 条路由（`novel-fanqie-protocol` 协议层），不依赖 sidecar
- ✅ AI 层：配置 / 对话 / SSE / 工具模式 / Agent 模式 / 扫描 / 分析 / 生成 / gateway
- ✅ 前端构建产物托管与 SPA 回退（`WEB_DIST_PATH`）
- ✅ SQLite 数据互通：库内时间戳存 Unix 秒、API 返回毫秒（与 TS/Drizzle 完全一致）

完整批次与已知差异见 [`docs/architecture/rust-rewrite-batches.md`](../../docs/architecture/rust-rewrite-batches.md)。

## 构建与运行

```bash
cd apps/server-rs
cargo run -p novel-server-rs
```

环境变量与 TS 后端一致：

| 变量 | 说明 |
|---|---|
| `DB_PATH` | 主库路径；项目库默认在同级 `projects/` |
| `MIGRATIONS_DIR` | Drizzle SQL 目录，默认 `packages/db/drizzle` |
| `PLUGINS_ROOT` | 插件目录（sidecar 使用） |
| `PLUGIN_HOST_URL` | 外部 Node/Bun 插件宿主地址；设置后不再自动拉起 sidecar |
| `PLUGIN_HOST_DISABLE` | 设为 `1/true` 跳过 sidecar（`/api/plugins/*` 返回 503） |
| `BUN_BIN` | Bun 可执行文件；sidecar 默认用 PATH 中的 `bun` |
| `WEB_DIST_PATH` | 前端构建产物目录；设置后由 Rust 直接托管并做 SPA 回退 |
| `PLUGIN_HOST_PORT` | sidecar 监听端口，默认 `3780` |
| `HOST` / `PORT` | 监听地址，默认 `127.0.0.1:3774` |
| `CORS_EXTRA_ORIGINS` | 追加允许的跨源 Origin（逗号分隔、完整 Origin 精确匹配）；默认只放行回环、私有局域网与 Tauri 来源 |
| `FANQIE_DISABLE` | 设为 `1/true/yes` 时不挂载 `/api/fanqie/*`（落入 404 JSON，作为回滚开关） |
| `FANQIE_DEVICE_CACHE` | 番茄匿名设备 / 密钥缓存文件路径；默认 `DB_PATH` 同目录 `fanqie-device.json` |
| `FANQIE_APP_INTERVAL` | 番茄 APP 接口批量请求间隔（秒，默认 `6`，下限 `0.5`） |
| `FANQIE_TIMEOUT` | 下载任务单请求超时（秒，默认 `30`，下限 `10`） |
| `FANQIE_JOB_TIMEOUT_SEC` | 下载任务总超时（秒，默认 `3600`，下限 `60`） |

启动后打印与桌面端兼容的握手行：

```
[Server] Cordis 基座已就绪 → http://localhost:3774
```

## 番茄藏书内置模块（`/api/fanqie/*`）

`novel-fanqie`（业务 / 路由 / 队列 / 缓存）与 `novel-fanqie-protocol`（签名 / APP API / 字体映射 / 解析 / 安全 HTTP）作为 Rust crate 内置在 server-rs 中，**不依赖 Bun sidecar**，不访问数据库、不落盘正文（下载结果在内存保留 30 分钟，由前端写入参考书）。设计见 [`docs/design/fanqie-rust-module.md`](../../docs/design/fanqie-rust-module.md)。

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/fanqie/health` | 模块健康检查（不访问上游） |
| POST | `/api/fanqie/parse` | 分享文案 / 链接 / 书号 → 书籍元数据 |
| GET | `/api/fanqie/chapters` | 章节目录预览（不占下载队列） |
| GET | `/api/fanqie/chapter` | 单章正文预览 |
| POST | `/api/fanqie/download` | 提交下载任务（1 运行 + 2 等待） |
| GET | `/api/fanqie/progress/{jobId}` | 任务进度 |
| GET | `/api/fanqie/result/{jobId}` | 下载结果（仅 `done` 时返回） |
| POST | `/api/fanqie/cancel/{jobId}` | 取消任务 |

所有端点成功返回 `{ "data": ... }`、失败返回 `{ "error": { "code", "message" } }`；不要求 `X-Project-Id`。`FANQIE_DISABLE=1` 时整组路由不挂载（404）。

## 验证

```bash
cargo test --workspace
pnpm verify:rust            # health → 项目 → 章节闭环
pnpm verify:rust:plugins    # 自动拉起 sidecar、插件管理器反代与优雅关闭（需要 bun）
pnpm verify:rust:db-compat  # TS 写入的库由 Rust 读取，校验库内秒 / API 毫秒
pnpm verify:ui:e2e          # 前端 @novel-plugins/data-core 服务层 → Rust 后端
```

`verify:ui:e2e` 会启动 Rust server 并托管 `apps/web/dist`，再运行
`apps/web/src/test/rustBackend.e2e.test.ts`（项目/章节/角色 CRUD、回收站还原）。
运行前需先 `pnpm --filter @novel/web build`。

## 约定

- JSON 成功包装 `{ "data": ... }`，错误 `{ "error": { "code", "message" } }`
- 字段 camelCase，数据库列 snake_case
- 时间戳：**SQLite 存 Unix 秒**（与 TS 的 Drizzle `timestamp` 模式一致），**API 返回毫秒整数**
- 项目级请求通过 `X-Project-Id` 头部或 URL 参数传 projectId

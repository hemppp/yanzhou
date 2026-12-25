# 番茄藏书 Rust 内置模块（`novel-fanqie`）架构设计

> 版本：v1.0（2026-12-24）
> 状态：已实施并通过 QA（2026-12-24；Rust 内置模块替代 TS 插件 `novel.tomatodl`，原插件目录已移出仓库；当前阶段先不打包）
> 取代：[fanqie-downloader-plugin.md](fanqie-downloader-plugin.md)（v1.4，TS 插件，保留为历史行为规范与复核记录）
> 范围：`apps/server-rs/crates/fanqie`（`novel-fanqie`）、`apps/server-rs/crates/fanqie-protocol`（`novel-fanqie-protocol`）、`apps/server-rs/crates/server/src/main.rs`、`apps/server-rs/crates/ai-api/src/bookscan.rs`、`apps/web-rs/src/features/tomatodl/`、`apps/web-rs/src/features/bookscan/`、打包 seed 清单
> License：仓库根 `LICENSE` 为 Apache-2.0；协议层签名算法来源 `ohbit/fanqie-dl`（Apache-2.0，含 `Daniel4871695/-` NOTICE）；**不得复制或翻译 MITNC-1.0 派生代码/数据**（见 §11）

---

## 0. 结论摘要（决策与硬边界）

1. **用户决策（2026-12-24）**：`novel.tomatodl` 的 MITNC-1.0 许可问题用 **Rust 重写、彻底并入 server-rs 成为内置模块** 解决；TS 插件在对拍通过后删除，不随公开发布物分发；**当前阶段先不打包**（不改打包产物、不跑 installer 构建）。
2. **两个 crate**：`novel-fanqie`（`apps/server-rs/crates/fanqie`，业务/HTTP/队列/缓存）与 `novel-fanqie-protocol`（`apps/server-rs/crates/fanqie-protocol`，签名/APP API/字体解密/HTML 解析/安全 HTTP 等纯协议层，由 Codex 负责）。
3. **路由**：前缀 `/api/fanqie/*`，8 个端点：`GET /health`、`POST /parse`、`GET /chapters`、`GET /chapter`、`POST /download`、`GET /progress/:jobId`、`GET /result/:jobId`、`POST /cancel/:jobId`。成功 `{ "data": ... }`，失败 `{ "error": { "code", "message" } }`；**不要求 `X-Project-Id`**，不依赖 Bun sidecar。
4. **前端**：番茄藏书面板保留（`features/tomatodl`），请求前缀切到 `/api/fanqie`；`nm:tomatodl-open` 事件、扫榜章节预览/收藏行为、拆书入口、我的藏书（`localStorage`）交互不变；删除 `novel.tomatodl` 插件描述/插件目录/打包 seed 条目，插件清单 **27 → 26**（模式插件 **7 → 6**，manual 目录移除 `novel.tomatodl`）。
5. **行为对齐**：字段名、错误码、队列/TTL/缓存/超时/正文上限与 TS v1.4 保持一致（§5–§6）；`locked` 仅为上游标记，仍尝试取正文（§5.5）。
6. **License 硬要求**：新 Rust 代码为净室实现，不复制/翻译 MITNC 派生代码或数据；字体映射必须从官方 WOFF2 重新生成并记录 URL/SHA256（§11）；Apache-2.0 签名如移植必须保留 NOTICE/LICENSE；`ai-api/src/fanqie_font.rs` 与 TS 插件目录一并清除。
7. **不打包**：本轮只落代码与文档；seed 清单的删除与 Rust 对拍、QA 通过后同批进行；在删除前若执行打包，TS 插件仍会被带入（见 §9、§12 注意项）。

---

## 1. 背景、目标与非目标

### 1.1 背景

- 迁移前实现是 Bun sidecar 磁盘插件 `apps/plugins/manual/novel.tomatodl/`（未跟踪，TS 约 4.9k 行 + 69 测试），路由 `/api/plugins/tomatodl/*`，前端面板 `features/tomatodl` 通过 `plugin_request` 调用；该目录已于 2026-12-24 移出仓库，不再分发。
- 上游 `Jees996/fanqie-novel-downloader` 许可为 **MIT + NO CLAUDE（MITNC-1.0）**，排除 Anthropic/Claude 的使用、修改、派生与分发；迁移前的 TS 插件与 `ai-api/src/fanqie_font.rs`（362 条 PUA 映射，来源是 TS `font-map.ts`）均带 MITNC 派生链，不适合随公开版本分发，现已全部替换。
- 扫榜（`ai-api/src/bookscan.rs`）已经是 Rust 实现；字体解密现由 `novel-fanqie-protocol` 的官方 WOFF2 生成映射提供，`fanqie_font.rs` 已删除。

### 1.2 目标

- 用 Rust 内置模块完整替代 TS 插件：同字段、同错误码、同限流/队列/缓存/超时语义，且不依赖 sidecar 存活。
- 彻底移除 MITNC 派生代码与数据：TS 插件删除、`fanqie_font.rs` 删除并由重新生成的字体映射替代。
- 为后端 / 前端 / Codex 提供可直接实现的契约与边界。

### 1.3 非目标

- 不改参考书数据模型与 `POST /api/references`（仍 64 MiB 上限，前端负责把 `/result` 存入参考书）。
- 不做批量/并发下载、不做离线包、不做登录态/会员绕过；`locked` 章节只标记、不绕过。
- 不内置账号、Cookie、设备凭据（仅匿名设备，本地缓存）。
- 本轮不打包、不改 `release/`、不运行 installer 构建。

---

## 2. 现状与约束（已核实，2026-12-24）

| 事实 | 依据 |
|---|---|
| TS 插件目录 `apps/plugins/manual/novel.tomatodl/`（未跟踪）：`server/`（index、crawler、app-api、parser、security、job-manager、chapter-preview、font-map、decryptor、signer、errors、algorithms）+ `web/index.tsx` + `plugin.json` + `THIRD_PARTY_NOTICES.md` + `server/__tests__/` | 目录实查；`bun test` 69 pass |
| TS 路由前缀 `/api/plugins/tomatodl`，8 个端点；错误映射见 `server/errors.ts` `PUBLIC_CODE_MAP` / `httpStatusFor` | `server/index.ts` `createRouter` / `apply` |
| TS 插件依赖 sidecar；Rust `/api/plugins/*` 反向代理 16 MiB 请求上限；sidecar 不可用时 503 | `plugin-host/src/lib.rs` |
| 扫榜已是 Rust：`ai-api/src/bookscan.rs`（`/api/ai/bookscan/sources|rankings`，30 分钟缓存，`assert_public_url` 白名单）；番茄榜单解析调用 `fanqie_font::decrypt_fanqie_text`（未命中 PUA 直接丢弃） | `bookscan.rs:30,33-37,619-674`、`fanqie_font.rs:381-397` |
| `fanqie_font.rs` 注释明示来源为 TS `font-map.ts`（MITNC 派生链），362 项 | `fanqie_font.rs:1-8`、`server/font-map.ts:1-8` |
| Rust server 路由合并点：`main.rs` 的 `health_router.merge(api_router(state)).merge(novel_ai_api::router(ai_api_state)).merge(novel_plugin_host::router(plugin_host_url)).route("/api/{*path}", any(unknown_api))` | `crates/server/src/main.rs:138-150` |
| Rust 侧无统一鉴权中间件（本地单用户；`/api/ai/*` 只调 `local_user_id`），插件路由的 `requireAuth` 只在 sidecar | `ai-api/src/lib.rs:68-75`、`server/src/main.rs` |
| 前端 `features/tomatodl/mod.rs` 已把请求前缀改为 `FANQIE_API = "/api/fanqie"`；`features/bookscan/mod.rs` 预览/正文也走 `/api/fanqie/chapters|chapter`；`builtin.rs` 的 `novel.tomatodl` 插件描述已移除、命令 `novel.tomatodl.open` 保留 | `features/tomatodl/mod.rs:1-37`、`features/bookscan/mod.rs:11-12,440,480`、`features/plugins/builtin.rs:321-331` |
| `features/tomatodl/mod.rs` 仍通过 `plugin_request("GET"/"POST", "/api/fanqie/...", "", ...)` 调用（无 `X-Project-Id`、解包 `data`、无 30s GET 缓存） | `features/tomatodl/mod.rs:654,774,820,912,942` |
| `novel-fanqie` / `novel-fanqie-protocol` 两个 crate 已落地并通过 QA；TS 插件目录已移出仓库、seed 清单已清理；`fanqie_font.rs` 已删除 | `ls apps/server-rs/crates`、`apps/desktop/scripts/build-server-payload.mjs` |
| 参考书写入上限：`references.rs` 路由层 `DefaultBodyLimit::max(64 MiB)`；整本结果 JSON 约 2.98 MB（235 章 / 141 万字） | `domain/src/references.rs:23-34`、2026-12-24 实测 |
| 插件清单口径：迁移后 26 个运行时插件（模式插件 6 个；`apps/plugins/manual/` 目录 4 个，另含示例插件 `worldbuilding`） | `docs/architecture/plugins-inventory.md` |

---

## 3. 总体架构

```
web-rs 前端（features/tomatodl、features/bookscan）
  │  POST /api/fanqie/parse | /download | /cancel/:jobId
  │  GET  /api/fanqie/chapters | /chapter | /progress/:jobId | /result/:jobId
  │  （同源 /api；不带 X-Project-Id；{data} / {error:{code,message}}）
  ▼
Rust server（novel-server-rs）  ← 无 sidecar 依赖，全局 CORS / Trace 层
  │  merge(novel_fanqie::router(FanqieState))
  ▼
novel-fanqie（业务层）
  │  routes（axum 8 端点） · parser（输入→bookId） · crawler（元数据/目录/正文/整本）
  │  jobs（1 运行 + 2 等待、30min TTL、60min 超时） · cache（有界 TTL）
  │  state：FanqieState（config、共享 reqwest client、APP 限流器、设备缓存路径）
  ▼
novel-fanqie-protocol（纯协议层，Codex）
  │  signer（6.1.7 五头，Apache-2.0 来源） · app_api（匿名设备/密钥/批量正文/AES）
  │  font（WOFF2 重新生成的 PUA 映射 + 解密） · http（白名单 + 逐跳 + 超时 + 体积上限）
  │  landing / directory / reader 解析 · 类型
  ▼
番茄上游（白名单 8 域名，HTTPS，6s/批，≤30 章/批）
```

- **数据所有权**：模块**不访问数据库、不新增 schema、不落盘正文**；下载结果只在内存保留（30 分钟 / 最多 3 个），由前端读 `/result` 后调用既有 `POST /api/references` 入库。
- **依赖方向**（单向，无环）：`server` → `fanqie` → `fanqie-protocol`；`ai-api` → `fanqie-protocol`（仅字体解密）；`fanqie-protocol` 不依赖 `axum` / `novel-db` / `AppState`；`fanqie` 不依赖 `plugin-host` / `novel-db`。
- **失败降级**：`FANQIE_DISABLE=1` 时不挂载路由（`/api/fanqie/*` 落入 `unknown_api` 返回 404 JSON），前端显示模块不可用，不影响其他功能（建议作为回滚开关，见 §9.3）。

---

## 4. 模块与文件边界

### 4.1 Workspace 布局

```
apps/server-rs/crates/
├── fanqie-protocol/                 # package: novel-fanqie-protocol（Codex）
│   ├── Cargo.toml
│   ├── src/
│   │   ├── lib.rs                   # 导出模块；不含 axum/DB/业务状态
│   │   ├── types.rs                 # 协议层类型（BookData、ChapterRef、AppChapter 等）
│   │   ├── http.rs                  # 白名单校验 + 手动重定向(≤5) + 超时 + 响应体上限
│   │   ├── signer.rs                # 6.1.7 五头签名（Apache-2.0 来源，保留 NOTICE）
│   │   ├── crypto.rs                # SM3 / AES-CBC / MD5 等纯算法封装
│   │   ├── app_api.rs               # 匿名设备注册、正文密钥、batch_full/v、节流、设备缓存
│   │   ├── landing.rs               # landing_page JSON 解析 + first_chapters_content
│   │   ├── directory.rs             # 目录 API 解析（chapterListWithVolume / allItemIds）
│   │   ├── reader.rs                # PC reader HTML 解析 + 实体解码 + 字体解密调用
│   │   ├── font.rs                  # decrypt_text(keep/drop unmapped) + remaining_pua
│   │   └── font_map.rs              # GENERATED：由官方 WOFF2 重新生成，禁止手改
│   ├── fonts/README.md              # WOFF2 URL / 抓取日期 / SHA256 / 生成器用法
│   ├── tools/gen_font_map.*         # 离线生成器（不入运行时依赖）
│   └── tests/                       # 协议单测（mock 上游、签名向量、字体样本）
└── fanqie/                          # package: novel-fanqie（后端）
    ├── Cargo.toml
    ├── src/
    │   ├── lib.rs                   # pub fn router(FanqieState) -> Router；pub use state/config
    │   ├── config.rs                # FanqieConfig::from_env(&Config)
    │   ├── error.rs                 # FanqieError / PublicErrorCode / IntoResponse
    │   ├── types.rs                 # 对外契约结构（camelCase，见 §5.11）
    │   ├── parser.rs                # 分享文案/链接/纯书号 → bookId
    │   ├── crawler.rs               # fetch_metadata / fetch_chapter_list / fetch_chapter_content / download_book
    │   ├── cache.rs                 # 有界 TTL 缓存（metadata / landing / preview / content）
    │   ├── jobs.rs                  # JobManager（队列、状态机、取消、超时、结果 TTL）
    │   └── routes.rs                # 8 个 axum handler + JSON 信封 + 路由级超时
    └── tests/                       # 路由契约、队列、缓存、对拍 fixture
```

- **所有权**：`fanqie-protocol` 由 Codex 实现与维护；`fanqie` 业务/路由由后端工程师实现；本文件为接口与行为契约（架构师维护）；前端迁移见 §8。
- **边界规则**：
  - `fanqie-protocol` 不得引入 `axum`、`novel-db`、`novel-domain`、`AppState`；不得读写业务配置，路径/超时/上限均由参数传入。
  - `fanqie` 不得直接实现协议细节（签名、AES、字体表、HTML 解析放协议层）；不得直接拼上游 URL。
  - 两个 crate 均不得包含从 TS 插件复制/翻译的代码或数据（§11）。

### 4.2 依赖与 Cargo 变更

| crate | 依赖（新增/既有） | 说明 |
|---|---|---|
| `novel-fanqie-protocol` | `reqwest`（workspace，**关闭自动 gzip 解压**，手动解压以执行 16 MiB 上限）、`tokio`、`serde`、`serde_json`、`thiserror`、`tracing`、`url`（经 reqwest）、`aes` + `cbc`（或 `aes` 手写 CBC）、`sm3`、`md-5`、`flate2`（限长 gunzip）、`sha2`（可选，校验/生成器） | 纯协议层；新增第三方 crate 需在 workspace `Cargo.toml` 统一声明版本 |
| `novel-fanqie` | `axum`、`serde`、`serde_json`、`tokio`、`tracing`、`thiserror`、`uuid`（v4）、`novel-core`（`Config`）、`novel-fanqie-protocol` | 不依赖 `novel-db` / `novel-plugin-host` |
| `novel-ai-api` | 新增 `novel-fanqie-protocol`（仅 `bookscan.rs` 字体解密） | 删除 `mod fanqie_font;` 与 `fanqie_font.rs` |
| `novel-server-rs` | 新增 `novel-fanqie` | `main.rs` 合并路由 |
| workspace `Cargo.toml` | `members = ["crates/*"]` 自动纳入；新增 `novel-fanqie`、`novel-fanqie-protocol` 两项 workspace 依赖 | 版本/edition/license 沿用 workspace |

---

## 5. HTTP 路由与契约

### 5.1 通用约定

- 前缀 `/api/fanqie`；全部 JSON（UTF-8）；成功 `{ "data": <payload> }`，失败 `{ "error": { "code": "<PUBLIC_CODE>", "message": "<中文提示>" } }`。
- **不要求 `X-Project-Id`**：请求带该头也忽略（不校验项目归属、不做模式门禁）；无鉴权头要求（与 `/api/ai/*` 一致，单机本地用户；`401 UNAUTHORIZED` 仅作预留）。
- 路由级 `DefaultBodyLimit::max(64 * 1024)`（`/parse`、`/download` 请求体很小；不要沿用 references 的 64 MiB）。
- 所有响应加 `Cache-Control: no-store`（尤其 `/progress`、`/result`，避免浏览器/中间层缓存）。
- 所有响应头由全局 CORS / Trace 层统一处理，模块不单独配置。
- 输入规整：
  - `bookId`：trim 后必须匹配 `/^\d{10,25}$/`；JSON 数字也接受（转十进制字符串，不接受科学计数法/小数）。
  - `index`：query 字符串必须为纯数字且 ≥ 1；否则 400 `INVALID_INPUT`。
  - `startChapter` / `endChapter`：JSON 整数或十进制数字字符串，≥ 1；否则 400 `INVALID_RANGE`。
- 错误映射：内部错误统一映射到对外错误码（§5.10），**`message` 文案保持与 TS 一致**（前端 toast 直接展示，见 §5.11.7）。

### 5.2 `GET /api/fanqie/health`

- 响应：`{ "data": { "ok": true } }`；不访问上游；200。

### 5.3 `POST /api/fanqie/parse`

- 请求：`{ "input": "<分享文案 | 短链 | PC 链接 | 纯 bookId>" }`；`input` trim 后 1–2048 字符。
- 响应：`{ "data": BookMetadata }`（字段见 §5.11.1）。
- 解析流程（`parser.rs`，纯逻辑 + 白名单出站）：
  1. trim；空 → 400 `INVALID_INPUT`「请输入番茄小说链接、分享文案或书号」；> 2048 → 400 `INVALID_INPUT`「分享文案过长（最多 2048 字符）」。
  2. 纯数字 10–25 位 → 直接返回 bookId（零网络）。
  3. 提取首个 `http(s)` URL；若存在先过白名单（非白名单立即 400 `INVALID_INPUT`，不发起请求）。
  4. 从文本字面量提取（`fanqienovel.com/page/{id}`、`book_id|bookId|bookid|series_id={id}`）→ 命中即返回。
  5. 无 URL → 400 `INVALID_INPUT`「没有找到有效链接，请粘贴包含 http(s) 链接的分享文案」。
  6. 手动跟随重定向（≤5 跳、15s、移动 UA、Referer `https://changdunovel.com/`），从最终 URL 与跳转链提取；再查 HTML（`"book_id"`、`"bookId"`、`book_id=`、`/page/{id}`）。
  7. 若最终 URL 为 `/reader/`：用桌面 UA 再抓一次页面提取 bookId；**不把 reader 路径的 itemId 直接当 bookId**。
  8. 仍失败 → 400 `INVALID_INPUT`「未能从链接中提取 book_id，请换一条链接或直接粘贴 PC 端网页地址」。
- 元数据：landing 接口 `https://api.fqnovel.com/novel_ug/share/landing_page`（参数 `aid=1967&series_id=0&performance_optimization=1&share_type=11&book_id={bookId}`，移动 UA）；`err_no != 0` 或 `book_data` 为空 → 404 `BOOK_NOT_FOUND`；验证码页/文案 → 502 `CAPTCHA_REQUIRED`。
- 缓存：元数据 10 分钟（按 bookId，§6.2）。
- 超时：路由外层 40s；上游单请求 20s（可被 `FANQIE_TIMEOUT` 覆盖，§6.1）；超时 → 504 `UPSTREAM_TIMEOUT`「解析超时，请稍后重试」。
- 错误：400 `INVALID_INPUT`、404 `BOOK_NOT_FOUND`、429 `RATE_LIMITED`、502 `CAPTCHA_REQUIRED`、502 `UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`。

### 5.4 `GET /api/fanqie/chapters`

- 用途：扫榜条目的章节预览（只读目录，不创建下载任务，不占下载队列）。
- 入参：query `bookId`（10–25 位数字）；缺失/非法 → 400 `INVALID_INPUT`。
- 响应：`{ "data": ChapterPreview }`（§5.11.2）。
- 规则：
  - `chapters` 为**完整目录**（不截断；前端默认展示前 50 章 + 「展开全部」）。
  - `index` 为 1-based 连续序号；`title` 为目录标题 trim，空则回退 `第{index}章`；`locked` 为上游标记（`isChapterLock` / `needPay` / `isPaidPublication` 任一为真）。
  - 对外只暴露 `index/title/locked`，**不暴露 `itemId`**。
  - 目录来源回退链：目录 API（`https://fanqienovel.com/api/reader/directory/detail?bookId={bookId}`，桌面 UA）→ `allItemIds` + landing `item_names` 拼标题（`locked=false`）→ 仅 landing `item_names`（`itemId` 为空、`locked=false`）；全部为空 → 502 `UPSTREAM_ERROR`「没有拿到这本书的章节目录，请稍后重试」。
  - 先取元数据再取目录（与 TS `ChapterPreviewLoader` 一致），用于 `title` 与 `chapterCount`（`metadata.chapterCount > 0 ? metadata.chapterCount : chapters.len()`）。
- 缓存：按 `bookId` 有界 TTL 缓存 5 分钟 / 100 条（§6.2）；命中不发上游。
- 超时：路由外层 40s（与 `/parse` 同量级）；超时 → 504 `UPSTREAM_TIMEOUT`「获取章节目录超时，请稍后重试」。
- 错误：400 `INVALID_INPUT`、404 `BOOK_NOT_FOUND`、429 `RATE_LIMITED`、502 `CAPTCHA_REQUIRED`、502 `UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`（内部 `NO_CHAPTERS` / `NO_CONTENT` 在此路由一律映射 502 `UPSTREAM_ERROR`）。

### 5.5 `GET /api/fanqie/chapter`

- 用途：扫榜章节预览的正文阅读（只读，不创建下载任务，不占下载队列）。
- 入参：query `bookId`（10–25 位数字）与 `index`（1-based 正整数）。`bookId`/`index` 缺失或格式非法 → 400 `INVALID_INPUT`；`index` 超出目录范围 → 400 `INVALID_RANGE`（`message` 含总章数：`章节序号超出范围（共 {N} 章）`）。
- 响应：`{ "data": ChapterContent }`（§5.11.3）。
- 流程：
  1. 缓存命中 `(bookId, index)` 直接返回。
  2. `fetchMetadata(bookId)`：书不存在稳定返回 404 `BOOK_NOT_FOUND`，并复用 landing 缓存。
  3. `fetchChapterList(bookId)`：校验 `index ≤ chapters.len()`；取 `chapter = chapters[index-1]`、`title`（空回退 `第{index}章`）。
  4. 正文来源优先级：**landing `first_chapters_content` 前 10 章 → APP 接口（单章，`maxRounds=1`）→ PC 章节页**（`https://fanqienovel.com/reader/{itemId}`）。
  5. APP 单章失败：`CAPTCHA_REQUIRED` 立即上抛（不回落 PC）；其他错误吞掉并回落 PC。
  6. PC 页：404 / 命中 `muye-to-vip`、`扫码下载APP免费读`、`会员登录后` / 无正文 → 视为无正文；PUA 解密后仍有未覆盖字符 → 502 `UPSTREAM_ERROR`「字体映射未覆盖部分字符，可能是字体已更新」。
  7. 各来源均无正文（或最终 `content.trim()` 为空）→ 502 `UPSTREAM_ERROR`，文案按 `locked` 区分：
     - `locked == true`：`付费/会员章节正文为空，可能为 App 独占`
     - `locked == false`：`章节正文为空，可能为 App 独占或付费章节`
  8. 段落以 `\n\n` 连接为 `content`；`locked` 为目录标记，原样透传（**不代表正文不可取**，无论 `locked` 与否都尝试取正文）。
- 缓存：按 `(bookId, index)` 有界 TTL 缓存 5 分钟 / 100 条（§6.2）。
- 超时：路由外层 25s；超时 → 504 `UPSTREAM_TIMEOUT`「获取章节正文超时，请稍后重试」。
- 错误：400 `INVALID_INPUT`、400 `INVALID_RANGE`、404 `BOOK_NOT_FOUND`、502 `CAPTCHA_REQUIRED`、502 `UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`。

### 5.6 `POST /api/fanqie/download`

- 请求：`{ "bookId": "…", "startChapter": 1, "endChapter": 30 }`（`startChapter`/`endChapter` 可省，缺省为整本；1-based 闭区间）。
- 校验顺序（与 TS 一致）：
  1. `bookId` 合法（否则 400 `INVALID_INPUT`）。
  2. `startChapter`/`endChapter` 若提供必须为正整数（否则 400 `INVALID_RANGE`「startChapter 必须是正整数」/「endChapter 必须是正整数」）；都提供且 `start > end` → 400 `INVALID_RANGE`「起始章节不能大于结束章节」。
  3. 元数据预检（外层 40s，失败不创建任务；超时 → 504 `UPSTREAM_TIMEOUT`「解析书籍信息超时，请稍后重试」）；已知 `chapterCount > 0` 时：`start > chapterCount` → 400 `INVALID_RANGE`「起始章节超出范围（共 N 章）」；`end > chapterCount` → 400 `INVALID_RANGE`「结束章节超出范围（共 N 章）」；`end` 缺省取 `chapterCount`。
  4. 入队：同一时刻仅 1 个运行任务，最多 2 个等待；队列满 → **429 `BUSY`**，`message` 为 `下载队列已满，请稍后再试`（不返回运行中任务 id，避免越权读取/取消）。
- 响应：`{ "data": { "jobId": "<uuid v4>" } }`（running / queued 均返回 200；状态由 `/progress` 给出）。
- 任务执行（`jobs.rs` + `crawler.rs`，详见 §6.3、§6.5）：
  - 运行中任务进度初始 `chapterTitle = "正在解析书籍…"`；开始下载时上报 `{ title, current: 0, total, chapterTitle: "正在准备下载…" }`。
  - 逐章上报（按章节序号去重）：`{ title: metadata.title, current: 已完成数, total: 选中章数, chapterTitle: 章节标题 }`。
  - 取消：queued 直接移除并置 `error{CANCELED,"已取消"}`；running 在下一批/下一章前停止；超时（60 分钟）→ `error{JOB_TIMEOUT,"任务运行超过 {N} 分钟，已自动停止"}`。
  - 下载失败但至少有一章成功：任务仍 `done`，`result.failed > 0`，`message` 提示未获取章数（§5.11.5）；全部失败 → 任务 `error`，`code=UPSTREAM_ERROR`（内部 `NO_CONTENT`，消息「没有抓到任何章节正文，请稍后重试」+ 可选 `（APP 接口：…）`）。

### 5.7 `GET /api/fanqie/progress/:jobId`

- 响应：`{ "data": JobProgress }`（§5.11.4）。
- `status`：`queued | running | done | error`；`error` 为 `{ code, message }` 对象，仅在 `error` 状态出现（其他状态省略字段）。
- 取消后的任务：`status = "error"`，`error.code = "CANCELED"`（不扩展状态枚举）。
- 过期 / 不存在：404 `JOB_NOT_FOUND`「下载任务不存在或已过期」。
- 无缓存；轮询间隔由前端控制（当前 1s 左右）。

### 5.8 `GET /api/fanqie/result/:jobId`

- 仅 `status == done` 时返回 200；否则 **409 `JOB_NOT_DONE`**：
  - 非 done：`下载尚未完成（{error.message 或 "当前状态：{status}"}）`；
  - done 但结果已被淘汰（超出「最多 3 个已完成结果」）：`下载结果已过期，请重新下载`。
- 响应：`{ "data": DownloadResult }`，**含 `jobId` 字段**（§5.11.5）。
- 过期：任务结束超过 30 分钟后，`/progress` 与 `/result` 均 404 `JOB_NOT_FOUND`。

### 5.9 `POST /api/fanqie/cancel/:jobId`

- queued：从等待队列移除并置 `error{CANCELED,"已取消"}`；running：触发取消信号，在下一批请求/下一章前停止（随后状态变为 `error{CANCELED,"已取消"}`）；done/error：幂等返回成功。
- 响应：`{ "data": { "ok": true } }`；不存在/过期：404 `JOB_NOT_FOUND`。

### 5.10 错误码总表与映射

对外错误码与 HTTP 状态：

| HTTP | code | 场景 |
|---|---|---|
| 400 | `INVALID_INPUT` | 输入/`bookId`/`index` 格式非法、输入超长、无法解析 bookId、URL 不在白名单 |
| 400 | `INVALID_RANGE` | 章节范围/序号非法或越界（`message` 含总章数） |
| 401 | `UNAUTHORIZED` | 预留（当前 Rust 内置路由不鉴权，不返回） |
| 404 | `BOOK_NOT_FOUND` | 书籍不存在/已下架（landing `err_no != 0` 或 `book_data` 为空） |
| 404 | `JOB_NOT_FOUND` | 任务不存在/过期（> 30 分钟） |
| 409 | `JOB_NOT_DONE` | `/result` 时任务非 done，或结果已被淘汰 |
| 429 | `BUSY` | 下载队列满（1 运行 + 2 等待，第 4 个提交） |
| 429 | `RATE_LIMITED` | 上游限流 / 设备注册次数达上限 / 章节接口持续空响应 |
| 502 | `CAPTCHA_REQUIRED` | 触发平台风控验证码；立即停止，不重试、不换设备 |
| 502 | `UPSTREAM_ERROR` | 上游异常、非 JSON、无目录/无正文、字体未覆盖等 |
| 504 | `UPSTREAM_TIMEOUT` | 路由级或上游请求超时 |
| 500 | `INTERNAL_ERROR` | 兜底（panic 兜底/序列化失败等） |
| —（409） | `CANCELED` / `JOB_TIMEOUT` | 仅出现在 `/progress`、`/result` 的 `error.code`（HTTP 语义为 `status:"error"`） |

内部错误码 → 对外错误码（`error.rs`）：

| 内部 | 对外 | 备注 |
|---|---|---|
| `INPUT_REQUIRED` / `URL_INVALID` / `URL_BLOCKED` | `INVALID_INPUT` | 解析/入参 |
| `NO_CHAPTERS` | `/chapters`、`/chapter` 路由内特判 502 `UPSTREAM_ERROR`；其他场景 `INVALID_INPUT` | 与 TS 路由一致 |
| `NO_CONTENT` | `UPSTREAM_ERROR` | 空正文/无正文 |
| `NETWORK` / `UPSTREAM` / `DEVICE_REGISTER_FAILED` / `KEY_INVALID` | `UPSTREAM_ERROR` | |
| `TIMEOUT` | `UPSTREAM_TIMEOUT` | |
| `ABORTED` | `CANCELED` | 任务内为 `error{CANCELED}` |
| `DEVICE_LIMIT` / `EMPTY_RESPONSE` | `RATE_LIMITED` | 设备注册上限 / 章节接口空响应 |
| `TOO_MANY_JOBS` | `BUSY` | 队列满 |
| `CAPTCHA_REQUIRED` | `CAPTCHA_REQUIRED` | 任何路径立即终止 |

- 前端对 `CAPTCHA_REQUIRED` 单独提示「触发平台风控验证，请稍后重试」；`BUSY` 提示队列已满；`JOB_NOT_FOUND` 提示任务过期需重新下载。
- 错误响应结构固定 `{ "error": { "code": "...", "message": "..." } }`（`IntoResponse` 实现，不依赖 `AppError`，避免 `BAD_REQUEST` 等码混入）。

### 5.11 数据结构（与 TS 字段逐项一致，camelCase）

#### 5.11.1 `BookMetadata`（`/parse`）

| 字段 | 类型 | 说明 |
|---|---|---|
| `bookId` | string | 10–25 位数字 |
| `title` | string | 缺省 `未知书名` |
| `author` | string | `book.author.name`，缺省 `未知作者` |
| `intro` | string | trim |
| `coverUrl` | string | `book.cover_url`，缺省 `""` |
| `wordCount` | number(i64) | `word_count`，缺省 0 |
| `chapterCount` | number(i64) | `serial_count`，缺省 0 |
| `serialStatus` | string | `creation_status == 0` → `已完结`；`== 1` → `连载中`；否则 `未知状态` |
| `score` | string | `book.score`，缺省 `暂无` |
| `categoryTags` | string[] | `category_tags`，缺省 `[]` |
| `readingCountText` | string | `reading_count_text`，缺省 `""` |
| `chapterTitles` | string[]? | **仅当** `chapterCount > 0 && chapterCount ≤ 200` 且 `item_names` 非空时出现；否则省略字段 |
| `sourceUrl` | string | `https://fanqienovel.com/page/{bookId}` |

```json
{ "data": {
  "bookId": "7682836637625093182",
  "title": "她以文章见山河", "author": "…", "intro": "…",
  "coverUrl": "https://…", "wordCount": 1410000, "chapterCount": 235,
  "serialStatus": "已完结", "score": "9.2",
  "categoryTags": ["…"], "readingCountText": "…",
  "chapterTitles": ["第1章 …"],
  "sourceUrl": "https://fanqienovel.com/page/7682836637625093182"
} }
```

#### 5.11.2 `ChapterPreview`（`/chapters`）

```json
{ "data": {
  "bookId": "7682836637625093182",
  "title": "她以文章见山河",
  "chapterCount": 235,
  "chapters": [ { "index": 1, "title": "第1章 胎穿了", "locked": false } ]
} }
```

- `chapters[].index`：1-based 连续序号；`title` 空回退 `第{index}章`；`locked` 上游标记。

#### 5.11.3 `ChapterContent`（`/chapter`）

```json
{ "data": {
  "bookId": "7682836637625093182", "index": 1,
  "title": "第1章 胎穿了", "content": "……", "locked": false
} }
```

- `content`：段落以 `\n\n` 连接；`locked` 仅透传上游标记。

#### 5.11.4 `JobProgress`（`/progress/:jobId`）

```json
{ "data": {
  "jobId": "…", "bookId": "…", "title": "…",
  "status": "queued|running|done|error",
  "current": 3, "total": 30, "chapterTitle": "第3章 …",
  "error": { "code": "CAPTCHA_REQUIRED", "message": "…" }
} }
```

- `error` 仅在 `status == "error"` 时出现；`chapterTitle` 终态为 `""`（error 时清空）。

#### 5.11.5 `DownloadResult`（`/result/:jobId`）

| 字段 | 类型 | 说明 |
|---|---|---|
| `jobId` | string | 路由层附加（任务 id） |
| `bookId` | string | |
| `title` / `author` / `intro` / `coverUrl` / `sourceUrl` | string | 来自元数据 |
| `content` | string | 全书拼接文本（见下方格式） |
| `chapters` | `[{ title, content }]` | 本次成功章节；`content` 段落以 `　　` 开头、`\n\n` 连接；失败章节不出现 |
| `total` | number | 选中章节数 |
| `downloaded` | number | 成功章节数（= `chapters.len()`） |
| `failed` | number | 失败章节数 |
| `message` | string | 全部成功：`下载完成，共 {downloaded} 章`；部分失败：`已导出 {downloaded}/{total} 章，{failed} 章未获取` + 可选 `（APP 接口：{appError}）` |

`content` 拼接格式（与 TS `downloadBook` 逐字一致）：

```
==============================================        （46 个 '='）
书名：{title}
作者：{author}
评分：{score}
字数：{wordText}                                      （≥1e8 → "{x} 亿字"；≥1e4 → "{x} 万字" 保留 1 位小数；否则 "{n} 字"）
状态：{serialStatus}
章节：共 {allChapters.len()} 章，本次导出 {downloaded}/{total} 章
==============================================
                                                      （空行）
【内容简介】                                          （仅 intro 非空时）
{intro}
                                                      （空行）
----------------------------------------------        （46 个 '-'，仅 intro 非空时）
                                                      （空行）
【{chapter.title}】

{chapter.content}
                                                      （每章以 \n 结尾）
==============================================
由砚舟 · 番茄藏书导入
==============================================
```

#### 5.11.6 任务执行细节（`crawler.rs`，用于行为对齐）

1. `fetchMetadata`（10 分钟缓存）→ `fetchChapterList`（目录回退链同 §5.4）。
2. 范围校验（以目录长度为准）：`start = max(1, startChapter ?? 1)`、`end = endChapter ?? list.len()`；越界/`start > end` → `INVALID_RANGE`（消息含总章数）。
3. 预取 landing `first_chapters_content`（最多前 10 章，按绝对 `index-1` 对应）。
4. APP 批量取正文：`batchSize ≤ 30`、批间隔 ≥ `FANQIE_APP_INTERVAL`（默认 6s）、最多 3 轮（轮间等待 `max(interval, 8s)`）；`onBatch` 逐批回调，返回后再补齐未消费章节；`CAPTCHA_REQUIRED` / 取消立即终止；其他 APP 错误记入 `appError` 并继续回落。
5. 逐章取正文：APP 结果 → landing 前 10 章 → PC 章节页（若 `itemId` 存在且 PC 未熔断；每章间隔 300ms；连续 3 次 PC 失败后熔断，不再走 PC）；仍为空计 `failed += 1`。
6. 取消检查：每章开始前、每次 sleep 等待时；取消/超时优先于完成（同 tick 完成也按取消/超时处理）。
7. 全部失败（`out.is_empty()`）→ 内部 `NO_CONTENT` → 任务 `error{UPSTREAM_ERROR}`。

#### 5.11.7 常用错误/提示文案（对齐 TS，供前端与测试断言）

| 场景 | 文案 |
|---|---|
| 缺少 bookId | `请提供番茄小说 bookId` |
| bookId 非法 | `bookId 必须是 10-25 位数字` |
| 空输入 | `请输入番茄小说链接、分享文案或书号` |
| 输入超长 | `分享文案过长（最多 2048 字符）` |
| index 非法 | `章节序号必须是正整数` |
| index 越界 | `章节序号超出范围（共 {N} 章）` |
| start > end | `起始章节不能大于结束章节` |
| 范围越界 | `起始章节超出范围（共 {N} 章）` / `结束章节超出范围（共 {N} 章）` |
| 任务不存在/过期 | `下载任务不存在或已过期` |
| 结果未就绪 | `下载尚未完成（{reason}）` |
| 结果被淘汰 | `下载结果已过期，请重新下载` |
| 队列满 | `下载队列已满，请稍后再试` |
| 任务超时 | `任务运行超过 {N 分钟或 秒}，已自动停止` |
| 取消 | `已取消` |
| 验证码 | `触发番茄风控验证码，请稍后重试（不会自动更换设备硬闯）` |
| 书不存在 | `没有找到这本书，可能已下架或 bookId 不正确` |
| 路由超时 | `解析超时，请稍后重试` / `解析书籍信息超时，请稍后重试` / `获取章节目录超时，请稍后重试` / `获取章节正文超时，请稍后重试` |
| 空正文（locked） | `付费/会员章节正文为空，可能为 App 独占` |
| 空正文（非 locked） | `章节正文为空，可能为 App 独占或付费章节` |
| 无目录 | `没有拿到这本书的章节目录，请稍后重试` |
| 字体未覆盖 | `字体映射未覆盖部分字符，可能是字体已更新` |

---

## 6. 行为与资源限制

### 6.1 超时、重试与环境变量

| 项 | 默认值 | 说明 |
|---|---|---|
| 路由外层 `/parse` | 40s | 含 bookId 解析 + 元数据抓取 |
| 路由外层 `/download` 预检 | 40s | 元数据预检失败不创建任务 |
| 路由外层 `/chapters` | 40s | 与 `/parse` 同量级 |
| 路由外层 `/chapter` | 25s | 单章正文预览 |
| 抓取器单请求（crawler） | 20s（下限 5s） | 页面/目录/元数据请求；由 `FANQIE_TIMEOUT`（秒，默认 30，下限 10）在下载任务中覆盖 |
| bookId 解析页请求 | 15s | 短链/分享页；`maxRedirects = 5` |
| APP 接口请求 | max(20s, 抓取器超时) | 默认 30s |
| 任务总超时 | 60 分钟 | `FANQIE_JOB_TIMEOUT_SEC`（默认 3600，下限 60） |
| 重试 | 3 次 | 抓取器普通请求；HTTP 429/5xx 退避 `600ms × attempt`，其他失败 `500ms × attempt`；`CAPTCHA_REQUIRED`/URL 拦截/取消不重试 |
| 批间隔 | 6s | `FANQIE_APP_INTERVAL`（默认 6，下限 0.5）；轮间重试 ≥ 8s；PC 回落章间 300ms |
| 批量上限 | 30 章/批 | 固定上限（不可超过 30） |
| 设备上限 | 3 台 | 每次进程最多注册 3 次设备；超出 → `RATE_LIMITED` |

环境变量（`FanqieConfig::from_env(&Config)`）：

| 变量 | 默认 | 说明 |
|---|---|---|
| `FANQIE_APP_INTERVAL` | `6`（秒，下限 0.5） | 上游批间隔 |
| `FANQIE_TIMEOUT` | `30`（秒，下限 10） | 下载任务抓取器单请求超时 |
| `FANQIE_JOB_TIMEOUT_SEC` | `3600`（秒，下限 60） | 运行任务总超时 |
| `FANQIE_DEVICE_CACHE` | 空 | 显式设备缓存路径（相对路径按进程 cwd 解析） |
| `FANQIE_DISABLE` | 空 | `1`/`true` 时不挂载路由（回滚开关，见 §9.3） |

### 6.2 缓存（进程内，有界 TTL）

| 缓存 | Key | TTL | 容量 | 说明 |
|---|---|---|---|---|
| 元数据 `metadata` | `bookId` | 10 分钟 | 20 | `/parse` 返回与内部复用；超出淘汰最旧插入项 |
| landing 原始数据 `landing` | `bookId` | 无独立 TTL（随 metadata 过期重建） | 20 | 供目录/正文复用（`first_chapters_content`、`item_names`） |
| 章节预览 `preview` | `bookId` | 5 分钟 | 100 | `/chapters` 结果（含 `title/chapterCount`） |
| 章节正文 `content` | `(bookId, index)` | 5 分钟 | 100 | `/chapter` 结果 |
| 任务结果 `job result` | `jobId` | 30 分钟（任务结束起） | 最多 3 个已完成 | 超出淘汰最旧（`/result` → 409 `JOB_NOT_DONE`） |

- 实现：`Mutex<HashMap<K, Entry>>` + 插入序淘汰（或带访问序的 LRU）；读时 clone 值，**持锁期间不做 `.await`**；过期项在读写时顺带清理；进程重启全部丢失（前端提示重新下载/重新预览）。
- 缓存命中不得触发任何上游请求（测试断言）。

### 6.3 队列与任务状态机

- 全局唯一 `JobManager`（`Arc`），状态：
  - `queued` → `running` → `done` | `error`；`cancel`：`queued` 直接 `error{CANCELED}`，`running` 触发取消信号后由任务循环在安全点转 `error{CANCELED}`。
  - 运行超时由独立计时器触发：`error{JOB_TIMEOUT, "任务运行超过 N 分钟，已自动停止"}`；超时优先于取消/完成。
- 并发上限：**1 个 running + 2 个 waiting**；第 4 个 `enqueue` 返回 429 `BUSY`。无运行任务时新任务立即运行（不占等待位）。
- `cleanup()`：移除 `finishedAt` 早于 `now - 30min` 的任务（后台每 60s 执行一次，并在 `get/enqueue/cancel` 时惰性清理）。
- 进度更新：仅 `running` 状态接受 patch；`current` 不超过 `total`；`total` 只增不减（取 `max` 或直接覆盖为 `>=0`）；终态后忽略迟到更新。
- 结果淘汰：仅统计 `done && result.is_some()` 的任务，按 `finishedAt` 淘汰最旧至 ≤ 3 个；被淘汰任务保留进度记录（`/progress` 仍可查，`/result` 409）。
- 任务 id：UUID v4（`uuid` crate）。
- 日志：只记录 `jobId` / `bookId` / 进度 / 错误码，不记录正文、设备密钥、完整 URL query。

### 6.4 请求体与上游响应上限

| 位置 | 上限 | 说明 |
|---|---|---|
| `/parse`、`/download` JSON 请求体 | 64 KiB | `DefaultBodyLimit::max(64 * 1024)`；`input` 另限 2048 字符 |
| 上游页面 / 元数据 / 目录 / 解析页 | 1 MiB | 响应头 `Content-Length` 预检 + 流式累计超限即中止（`UPSTREAM` → `UPSTREAM_ERROR`） |
| 上游 APP 正文批次 | 8 MiB | 同上 |
| APP gunzip 解压输出 | 16 MiB | 手动解压并限长；`reqwest` 对 APP client 关闭自动解压（避免绕过上限）；压缩但实际未压时保留原文 |
| `/result` 响应 | 无硬上限 | 整本约 3 MB；前端再 `POST /api/references`（64 MiB 上限） |

### 6.5 设备缓存（匿名设备 + 正文密钥）

- 路径优先级：
  1. `FANQIE_DEVICE_CACHE`（非空；相对路径按进程 cwd 解析）；
  2. `Config.db_path` 所在目录下的 `fanqie-device.json`（`dirname(db_path)/fanqie-device.json`）。
- JSON（`version = 2`，与 TS 缓存兼容/可互换）：

```json
{
  "version": 2,
  "device": { "device_id": "…", "install_id": "…", "identity": { … } },
  "key": "<hex>",
  "key_version": 0,
  "updated_at": 1766500000
}
```

- 写入：目录不存在则创建；写 `fanqie-device.json.tmp`（权限 0600）→ 原子 `rename`；Unix `chmod 0600`，Windows 尽力而为（不阻断）；写失败不阻断下载（下次重新注册）。
- 读取：版本不符 / 字段缺失 / key 非合法 hex → 视为未缓存并重新注册；`maxDevices = 3`（超限 `RATE_LIMITED`）；删除该文件即可重置。
- 不写日志、不进入导出包、不随仓库分发；`data/` 已在 `.gitignore`。

### 6.6 并发模型（Tokio）

- `FanqieState`：`Clone`（内部 `Arc`）：`config`、共享 `reqwest::Client`、`Arc<AppRateLimiter>`、`Arc<Crawler>`（含缓存）、`Arc<JobManager>`、`device_cache_path`。
- **任务执行**：`tokio::spawn` 运行 `download_book`；取消/超时用 `tokio::sync::watch`/`Notify` 或 `CancellationToken`（若引入 `tokio-util` 需在 workspace 声明）；HTTP 请求在 abort 时随 future drop 取消。
- **共享限流**：APP 接口的 `last_request_at` 用 `Mutex<Instant>` 全局共享（比 TS 每 crawler 一份更严格），保证下载与预览共用 6s 节奏；普通页面请求不共享节流，仅受单请求超时与重试约束。
- **锁规则**：JobManager、缓存、限流器都用 `std::sync::Mutex` 且**不在持锁时 `.await`**；不要在异步任务中跨 `.await` 持锁。
- **预览并发**：`/chapters`、`/chapter` 各自在请求 future 内执行，不占下载队列；并发预览共享上游节流与缓存；失败互不影响。
- **关闭**：进程退出时内存任务/缓存自然失效；无持久化状态（设备缓存除外）。

### 6.7 安全 / SSRF 白名单

- 白名单（8 项，显式，与 TS `FANQIE_ALLOWED_HOSTS` 一致）：
  `api.fqnovel.com`、`api5-normal-sinfonlinea.fqnovel.com`、`api5-normal-sinfonlineb.fqnovel.com`、`log5-applog-lq.fqnovel.com`、`fanqienovel.com`、`reading.snssdk.com`、`i.snssdk.com`、`changdunovel.com`。
- 规则：`host == item || host.ends_with(".{item}")`（精确或子域）；**不放开任意 `*.fqnovel.com`**；仅 `http`/`https`；拒绝 IPv4/IPv6 字面量、`localhost`/`*.localhost`/`*.local`/`*.internal`、`127.*`/`10.*`/`192.168.*`/`169.254.*`/`172.16-31.*`。
- 重定向：全部请求 `redirect: manual`（或等价禁用自动重定向），每跳重新校验白名单与协议，最多 5 跳；超时/取消与响应体读取共用同一生命周期。
- 所有出站请求必须经 `novel-fanqie-protocol::http`（禁止业务层直接用 `reqwest` 拼 URL）；`bookId` 拼 query 前 URL 编码。
- 残留风险（登记）：仅按 hostname 校验，未做 DNS 解析后的 IP 私网校验（白名单域名的 minor 风险，可接受）。
- 输出安全：标题/正文按纯文本返回，前端按纯文本渲染，不注入 HTML。

---

## 7. Server 接线

### 7.1 `crates/server/src/main.rs`

在构造 `app` 之前创建状态，并**在 `/api/{*path}` 兜底路由之前**合并：

```rust
let fanqie_state = novel_fanqie::FanqieState::from_env(&effective_config);
let mut app = health_router
    .merge(api_router(state))
    .merge(novel_ai_api::router(ai_api_state))
    .merge(novel_fanqie::router(fanqie_state)) // FANQIE_DISABLE=1 时返回空 Router
    .merge(novel_plugin_host::router(plugin_host_url))
    .route("/api/{*path}", any(unknown_api))
    .layer(cors)
    .layer(TraceLayer::new_for_http());
```

- 顺序要求：`/api/fanqie/*` 必须在 `unknown_api` 之前；CORS/Trace 为全局层，自动覆盖。
- `FANQIE_DISABLE=1`：`novel_fanqie::router` 返回空 `Router`（或 `main` 跳过 merge），`/api/fanqie/*` 落入 `unknown_api` → 404 JSON（回滚开关，见 §9.3）。
- `AppState` / `AiApiState` / `Config` 结构不变；`FanqieConfig` 由 `effective_config`（含 `db_path`）与环境变量派生。
- 不新增启动副作用：无后台任务（除任务清理定时器在首次使用时启动或 `from_env` 内 `tokio::spawn`，需可取消）。

### 7.2 `ai-api` 字体解密迁移

- `apps/server-rs/crates/ai-api/src/bookscan.rs`：`use crate::fanqie_font::decrypt_fanqie_text;` → 改为 `use novel_fanqie_protocol::font::decrypt_text_drop_unmapped;`（行为：命中的 PUA 还原，未命中的丢弃，避免前端豆腐块；与现 `fanqie_font.rs` 一致）。
- `apps/server-rs/crates/ai-api/src/lib.rs`：删除 `mod fanqie_font;`；`Cargo.toml` 增加 `novel-fanqie-protocol.workspace = true`。
- 删除 `apps/server-rs/crates/ai-api/src/fanqie_font.rs`（其 362 项源自 TS `font-map.ts`，MITNC 派生链，**必须清除**）。
- `bookscan.rs` 其余逻辑（书源、榜单 URL、30 分钟缓存、`assert_public_url`）不变。

### 7.3 与插件宿主的关系

- 不修改 `plugin-host`；不修改 `sidecar/plugin-host.ts`。
- 插件目录删除后，`/api/plugins/tomatodl/*` 由 sidecar 返回 404（路由前缀不存在），前端已不再调用。
- 桌面打包 seed 清单在删除阶段同步移除（§9.2）；本轮不动打包脚本。

---

## 8. 前端迁移

### 8.1 请求层

- 统一前缀常量 `FANQIE_API = "/api/fanqie"`（`features/tomatodl/mod.rs` 已定义；`features/bookscan/mod.rs` 复用）。
- 端点映射（旧 → 新）：

| 旧 | 新 |
|---|---|
| `POST /api/plugins/tomatodl/parse` | `POST /api/fanqie/parse` |
| `GET /api/plugins/tomatodl/chapters` | `GET /api/fanqie/chapters` |
| `GET /api/plugins/tomatodl/chapter` | `GET /api/fanqie/chapter` |
| `POST /api/plugins/tomatodl/download` | `POST /api/fanqie/download` |
| `GET /api/plugins/tomatodl/progress/:jobId` | `GET /api/fanqie/progress/:jobId` |
| `GET /api/plugins/tomatodl/result/:jobId` | `GET /api/fanqie/result/:jobId` |
| `POST /api/plugins/tomatodl/cancel/:jobId` | `POST /api/fanqie/cancel/:jobId` |

- 请求方式：**不要用 `services::api::api_get` 调 `/progress`、`/result`**（`api_get` 有 30 秒 GET 缓存与在途合并，会返回过期进度/结果）；统一沿用现有 `plugin_request`（无缓存、解包 `data`、解析 `{error:{code,message}}`、`project_id` 传空不带 `X-Project-Id`），或把其重命名/迁移为通用 `fanqie_request`（后续可选，不影响行为）。
- 响应结构：成功 `{data}`、失败 `{error:{code,message}}` 与旧插件一致，前端错误处理（`CAPTCHA_REQUIRED` 单独提示、`BUSY`、`JOB_NOT_DONE`、`JOB_NOT_FOUND`）无需改动。
- 现状（2026-12-24）：`features/tomatodl/mod.rs`、`features/bookscan/mod.rs` 已切到 `/api/fanqie`；`builtin.rs` 的 `novel.tomatodl` 插件描述已移除，命令 `novel.tomatodl.open` 保留；剩余清理见 §9。

### 8.2 保留的交互（不变）

- 面板 `tomatodl`（`pages/project.rs` `PanelSpec::new("tomatodl", "番茄藏书")` 与 `features::tomatodl::TomatoDlPanel`）。
- 「我的藏书」本地书架：按项目 `localStorage`（键 `nm:tomatodl:shelf:{projectId}`），最多 50 本，字段 `bookId/title/author/chapterCount/updatedAt`，行操作「打开」/「移除」。
- 扫榜联动：番茄条目标题点击 → `open_panel("tomatodl")` + `window` CustomEvent `nm:tomatodl-open`（`detail: { bookId, title }`）；内联章节预览（`/chapters` + `/chapter`，前 50 章 + 展开全部 + 可读正文翻页 + 「放入番茄藏书下载」）；番茄条目「收藏」= 加入书架 + 打开面板自动解析（不自动整本下载），非番茄条目收藏仍写参考书元数据。
- 拆书入口（`features/ai/chat.rs` 的选择器底部「番茄藏书」按钮）与命令面板命令 `novel.tomatodl.open`。
- 下载完成 → `POST /api/references`（64 MiB 上限）→ 拆书可选。

### 8.3 降级

- `/api/fanqie/*` 返回 404（`FANQIE_DISABLE=1`）或 5xx：面板显示不可用提示；扫榜其他功能不受影响；非番茄条目不受影响。
- 请求失败不改变已有书架/参考书数据。

---

## 9. TS 插件删除与回滚

### 9.1 删除前置条件（全部满足才删）

1. `novel-fanqie-protocol` 与 `novel-fanqie` 实现完成，单测与对拍（§10.3）通过。
2. 前端无任何 `/api/plugins/tomatodl` 引用（当前已切 `/api/fanqie`，需 `grep` 复核）。
3. QA 端到端验收通过（§10.4）。
4. License 净室审计通过（§11）：无 MITNC 派生代码/数据进入 Rust；字体表由 WOFF2 重新生成且记录 URL/SHA256；Apache-2.0 NOTICE 已落地。
5. 已归档 TS 插件目录（仓库外或私有分支，不随公开发布物分发）。

### 9.2 删除清单

| 位置 | 动作 |
|---|---|
| `apps/plugins/manual/novel.tomatodl/` | 整目录删除（含 `plugin.json`、`server/`、`web/`、`THIRD_PARTY_NOTICES.md`、`server/__tests__/`） |
| `apps/desktop/scripts/build-server-payload.mjs` | 删除三处 `['manual', 'novel.tomatodl']`（依赖收集、seed 复制、自检项） |
| `apps/server-rs/crates/ai-api/src/fanqie_font.rs` | 删除（§7.2 迁移后）；`ai-api/src/lib.rs` 移除 `mod fanqie_font;` |
| `docs/architecture/plugins-inventory.md` | 运行时插件 **27 → 26**；模式插件 **7 → 6**（manual 目录 4 → 3：移除 `novel.tomatodl`，保留 `novel.bookscan`、`novel.manual.workbench`、`novel.publish`；auto 2 个、shared 1 个不变）；移除 §4.7 条目 |
| `docs/architecture/plugins.md`（若引用） | 移除/标注 tomatodl |
| `scripts/verify/verify-plugin-mode-separation.mjs` | 移除关于 `novel.tomatodl` 的注释（如无断言） |
| `docs/design/README.md` | 更新索引（本任务已完成，见文档头） |
| 全仓 `grep -rn "novel.tomatodl\|/api/plugins/tomatodl"` | 仅允许出现在设计文档历史记录中；代码/脚本/打包清单必须清零 |
| 插件清单计数校验 | 删除后重新核对 `docs/architecture/plugins-inventory.md` 的 26/6 口径与 `apps/plugins/manual/` 目录数一致 |

> 删除 TS 插件会同时移除其 `THIRD_PARTY_NOTICES.md`（MITNC 全文）；Apache-2.0 归属需在仓库根/协议 crate 另行保留（§11）。

### 9.3 回滚

- **运行时开关**：设置 `FANQIE_DISABLE=1` 重启 Rust server → `/api/fanqie/*` 返回 404（`unknown_api`），前端显示不可用；取消该环境变量即可恢复，无需回滚代码。
- **删除前回滚**：Rust 模块未对拍通过前保留 TS 插件目录与 seed 清单；若 Rust 方案受阻，前端切回 `/api/plugins/tomatodl` 即可恢复旧实现（`git revert` 前端路径改动 + 恢复插件目录）。
- **删除后回滚**：从归档恢复 `apps/plugins/manual/novel.tomatodl/` 与 seed 三处；恢复 `ai-api/src/fanqie_font.rs` 仅作为临时应急（但会重新引入 MITNC 链，不建议公开分发）；`git revert` 对应迁移提交。已导入的参考书不受影响（无 schema 变更）。

---

## 10. 测试与验收

### 10.1 协议层单测（`novel-fanqie-protocol`，Codex）

- 签名：固定熵/固定时间戳向量（自行生成，不复制 MITNC 测试数据）；5 头存在性、稳定性、与独立参考实现（Apache-2.0 来源）逐字节对拍。
- 字体：生成器可复现（同一 WOFF2 → 同一 `font_map.rs`，SHA256 记录）；映射条数与 PUA 范围校验；行为样本（若干 PUA 串 → 期望中文/字母）；`decrypt_text_drop_unmapped` 与 `decrypt_text_keep_unmapped` 差异。
- 安全 HTTP：白名单命中/拒绝、子域匹配、IP 字面量/私网/环回拒绝、重定向 ≤5 跳逐跳校验、响应体 1 MiB/8 MiB 上限、超时与取消。
- APP API（mock 上游）：设备注册、密钥注册、批量取正文、`EMPTY_RESPONSE` 恢复（15s + 换设备）、`KEY_INVALID` 重注册、设备上限 3、gunzip 16 MiB 上限、验证码识别即停、节流间隔（可注入时钟/缩短间隔）。
- 解析：landing JSON、目录 `chapterListWithVolume`/`allItemIds`、PC reader HTML、HTML 实体单遍解码、`first_chapters_content`。
- 设备缓存：v2 读写、原子写、权限、版本不符忽略、非法 key 忽略。

### 10.2 模块单测与路由契约（`novel-fanqie`）

- 路由（`tower::ServiceExt::oneshot`，mock 上游或注入假 crawler）：
  - 8 个端点的成功响应与 `{data}` 信封；
  - 错误码/状态/文案：400 `INVALID_INPUT`/`INVALID_RANGE`（含总章数）、404 `BOOK_NOT_FOUND`/`JOB_NOT_FOUND`、409 `JOB_NOT_DONE`、429 `BUSY`/`RATE_LIMITED`、502 `CAPTCHA_REQUIRED`/`UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`；
  - `/chapters` 不暴露 `itemId`；`chapterTitles` 仅在 ≤200 章出现；
  - `/chapter`：`locked` 且有正文 → 200 + `locked:true`；正文为空（locked/非 locked）→ 502 且文案区分；
  - 请求体 >64 KiB → 413（axum 默认 body limit 行为）。
- 队列（注入时钟）：1 运行 + 2 等待、第 4 个 `BUSY`；取消 queued/running；60 分钟 `JOB_TIMEOUT`；30 分钟 TTL 清理；最多 3 个结果淘汰 → 409；取消/超时与完成竞态时以取消/超时为准；终态后进度 patch 被忽略。
- 缓存：TTL 命中不发上游、容量淘汰、不同 key 隔离、过期重建。
- 解析：裸 ID/PC 链接/分享文案/短链（mock 重定向）/reader 页桌面 UA 补抓/非白名单 URL 拦截/输入长度边界。
- 下载编排：范围校验、landing 前 10 章、APP 批量、PC 回落与连续 3 次熔断、部分失败 `failed`/`message`、全部失败 `NO_CONTENT`、APP 错误非致命。
- 环境变量：默认值、下限钳制、`FANQIE_DISABLE`。

### 10.3 对拍（TS vs Rust）

- 用**同一组 mock 上游响应 fixture**（landing/目录/APP 批量/PC reader/验证码/错误 JSON）分别驱动 TS 插件（`bun test`/脚本）与 Rust 模块，比较：
  - `parse`：`BookMetadata` 全字段（JSON 逐字段相等）；
  - `chapters`：`ChapterPreview` 全字段；
  - `chapter`：`ChapterContent` 全字段（含 locked 语义与空正文错误）；
  - `download`：`DownloadResult` 的 `content`、`chapters`、`total/downloaded/failed/message` 逐字一致（`jobId` 归一化）；进度序列的 `status/current/total/chapterTitle` 一致；
  - 错误：`error.code` 与 HTTP 状态一致；`message` 逐字一致（前端直接展示）。
- 对拍通过后把 fixture + 期望输出固化为 Rust 测试（TS 删除后仍可回归）。
- 真实上游冒烟（可选，联网）：解析《她以文章见山河》、下载 1–3 章、整本 235 章（约 49–65s）、`/chapters`、`/chapter`（含 locked 章节）。

### 10.4 端到端 QA（沿用 v1.4 验收 + 新增）

1. 解析 → 书籍卡片（封面/书名/作者/字数/章节/状态/评分/简介/标签）→ 选范围 → 进度/取消 → 完成后自动存入参考书 → 刷新保留 → 拆书选择器可选。
2. 扫榜：默认番茄榜；标题点击打开面板并自动解析；内联目录（前 50 章 + 展开全部）；点击章节阅读正文（上一章/下一章/返回目录）；locked 且取到正文标「付费章节」，空正文提示不可预览；「放入番茄藏书下载」；非番茄条目无预览；收藏行为（番茄 = 加入书架 + 打开面板；非番茄 = 参考书元数据）。
3. 我的藏书：加入/去重置顶/最多 50 本/打开/移除/按项目隔离。
4. 拆书选择器底部「番茄藏书」按钮；命令面板 `novel.tomatodl.open`。
5. `FANQIE_DISABLE=1` 时面板显示不可用，其他功能正常。
6. 无 WASM panic / 控制台异常。

### 10.5 命令

```bash
source ~/.poc-tools/rust-env.sh   # GNU toolchain
cargo test -p novel-fanqie-protocol -p novel-fanqie
cargo test --workspace
cargo check -p novel-web-rs --target wasm32-unknown-unknown   # 前端若仅改常量，可跳过全量构建
node apps/web-rs/build.mjs        # 如需重建 dist（由前端负责）
```

### 10.6 验收标准

| 项 | 通过标准 |
|---|---|
| 契约 | 8 端点路径/方法/信封/字段/错误码与本文档一致；字段名与 TS 一致 |
| 行为 | 对拍通过；队列/缓存/TTL/超时/上限/`locked` 语义一致 |
| 安全 | 白名单/逐跳/体积上限/超时/取消测试通过；日志无正文/密钥 |
| License | §11 清单全部打勾；TS 派生代码/数据零残留 |
| 前端 | 无 `/api/plugins/tomatodl` 引用；面板/扫榜/书架/拆书入口正常 |
| 清理 | 删除清单完成；插件计数 26/6；打包 seed 无 tomatodl |
| 打包 | 本轮不打包；删除完成后再纳入下一次发布构建 |

---

## 11. License provenance（合规硬要求）

### 11.1 原则

- 仓库根 `LICENSE` 为 Apache-2.0。新 Rust 代码必须为**净室实现**：**不得复制、翻译、逐行改写 MITNC-1.0 派生代码或数据**（包括 TS 插件 `server/` 下文件、`font-map.ts`、`fanqie_font.rs`、测试 fixture 中的 MITNC 数据）。
- 允许的信息来源：公开可观察的协议行为（请求/响应格式、端点、字段、常量）、本设计文档与 v1.4 文档描述的行为规范、Apache-2.0 的 `ohbit/fanqie-dl` 签名实现、官方公开字体文件（重新生成映射）。
- 实施者：`novel-fanqie-protocol` 由 Codex（OpenAI）负责；无论实施者是谁，均按本原则执行。

### 11.2 来源矩阵

| 组件 | 来源 | 许可 | 义务 / 落点 |
|---|---|---|---|
| 6.1.7 五头签名（`signer.rs`） | `ohbit/fanqie-dl`（Apache-2.0；NOTICE 归属 `Daniel4871695/-`） | Apache-2.0 | 保留 LICENSE + NOTICE + 修改说明；建议仓库根新增 `THIRD_PARTY_NOTICES.md`，并在 `fanqie-protocol` 内附 `NOTICE`/来源注释 |
| APP API 协议（设备注册/密钥/批量正文/AES 解密/节流/设备缓存格式） | 公开协议行为观察 + 本设计文档 | 项目自有（Apache-2.0） | 协议常量（host、path、app id、版本号、静态注册密钥等）作为观察事实记录在 `fanqie-protocol` 注释/README，注明“protocol fact, observed”；不引用 MITNC 代码 |
| 字体 PUA 映射（`font_map.rs`） | **官方 WOFF2 重新生成**：`awesome-font/c/dc027189e0ba4cd.woff2`（番茄 PC 站公开字体） | 生成数据（项目自有，注明来源） | 必须由生成器从 WOFF2 解析 cmap 产出；`fonts/README.md` 记录：下载 URL、抓取日期、**SHA256**、生成器命令/提交、条数校验；`font_map.rs` 文件头写 `GENERATED — do not edit`；**不得从 `font-map.ts`/`fanqie_font.rs` 复制 362 项** |
| bookId 解析 / HTML 实体解码 / landing / 目录 / reader 解析 | 本设计文档 + 公开行为观察 | 项目自有（Apache-2.0） | 净室实现；测试用自行构造的样本或公开页面响应 |
| 错误码/提示文案/字段名 | 本文档（行为契约） | 项目自有 | 文案属于接口行为，按契约实现即可 |
| TS 插件 `novel.tomatodl/`（含 `THIRD_PARTY_NOTICES.md`） | Jees996 MITNC-1.0 派生 | MITNC-1.0 | 对拍通过后**整目录删除**，不随公开版本分发；删除前归档到仓库外/私有分支 |
| `ai-api/src/fanqie_font.rs` | 源自 TS `font-map.ts`（MITNC 链） | MITNC-1.0 派生 | 由 `fanqie-protocol::font` 替换后**删除** |

### 11.3 字体映射重新生成流程（必须在协议层实现时完成）

1. 下载官方字体 `https://fanqienovel.com/awesome-font/c/dc027189e0ba4cd.woff2`（或页面实际引用地址），记录 URL、抓取时间、SHA256。
2. 用离线生成器（WOFF2 解包 → 读取 `cmap` 表 → 提取 PUA 区 `U+E000..U+F8FF` 映射）生成 `font_map.rs`；生成器放在 `crates/fanqie-protocol/tools/`，不进入运行时依赖。
3. 校验：映射条数与预期一致（当前字体 362 项）；对公开页面抽样 PUA 文本解码结果与页面显示一致（行为验证，不复制 TS 表）。
4. 提交生成物与 `fonts/README.md`（含 SHA256）；字体版本变化时整体重新生成，不局部猜测。

### 11.4 发布前合规检查清单

- [x] `grep` 确认 Rust 代码中无来自 TS 插件的逐行翻译/常量表（尤其是 362 项字体表、MITNC 测试向量）。
- [x] `fanqie_font.rs` 与 `apps/plugins/manual/novel.tomatodl/` 已删除，且不在打包 seed/发布产物中。
- [x] 根 `THIRD_PARTY_NOTICES.md` 提供 `ohbit/fanqie-dl` 与 `Daniel4871695/-` 归属与修改说明，并指向根 `LICENSE`（Apache-2.0）及 crate 内 `NOTICE`/`LICENSE-APACHE-2.0`。
- [x] 字体映射来源 URL/SHA256/生成器可复现。
- [x] 不内置账号/凭据；面板常驻版权提示「仅供个人学习研究使用，请勿传播或用于商业用途，请支持正版」。
- [x] 旧设计文档保留为历史，不包含可分发代码/数据。

---

## 12. 风险、注意项与重审条件

| 风险 / 注意项 | 影响 | 应对 |
|---|---|---|
| 上游协议/签名/加密变更 | 模块不可用 | 错误归 `UPSTREAM_ERROR`；协议层独立，升级只改 `fanqie-protocol` |
| 字体版本变化 | 正文/榜单 PUA 解码错字 | 生成器重新生成并更新 SHA256；`/chapter` 检测剩余 PUA → 502 提示字体已更新 |
| 许可证残留（误复制 TS 数据/翻译） | 公开分发合规风险 | 代码评审 + §11.4 清单；字体表必须生成器产出 |
| 预览/下载共享限流导致延迟 | 扫榜预览慢 | 共享节流是刻意保守设计；预览不占队列，超时 25s/40s 可预期 |
| 内存占用（整本结果 ~3MB × 3 + 缓存） | 内存上涨 | 队列 1+2、结果最多 3 个、30 分钟 TTL、缓存容量上限 |
| `api_get` 误用于 `/progress` | 进度 30s 不更新 | 文档与代码评审明确：`/api/fanqie` 使用无缓存请求 helper（§8.1） |
| 删除 TS 插件后无回滚副本 | 回滚困难 | 删除前归档 + `FANQIE_DISABLE` 开关 + 保留 v1.4 文档 |
| 提前打包带入 TS 插件 | MITNC 随发布物分发 | 本轮不打包；删除与 seed 清理完成后再构建 |
| 路由被 `unknown_api` 吞掉 | `/api/fanqie/*` 404 | `main.rs` 合并顺序必须在兜底路由之前；加冒烟测试 |
| 无 `X-Project-Id` 被中间件拦截 | 请求 404/403 | Rust 侧无项目模式门禁；`plugin_request` 传空 project_id；测试覆盖带/不带该头均可 |

**重审条件**：上游协议/字体版本变化、新增外部域名、引入新的第三方 crate 或许可、打包/发布前、`/api/fanqie` 契约字段变化、或需要把结果直接入库（改为 Rust 写 references）时，重审本文档。

---

## 13. 工作项与分工

| 工作项 | 负责 | 交付 / 验证 |
|---|---|---|
| `novel-fanqie-protocol`：signer、crypto、app_api、http、landing/directory/reader、font 生成器与映射 | Codex | 协议单测（§10.1）；`fonts/README.md` + SHA256；NOTICE 归属 |
| `novel-fanqie`：config/error/types/parser/crawler/cache/jobs/routes | 后端工程师 | 路由与队列/缓存单测（§10.2）；`cargo test -p novel-fanqie` |
| `main.rs` 接线、`bookscan.rs` 字体迁移、删除 `fanqie_font.rs` | 后端工程师 | `/api/fanqie/health` 200；扫榜 PUA 标题正常；`cargo test --workspace` |
| 前端迁移收尾：前缀/错误处理复核、builtin/入口清理、构建 | 前端设计师 | 无 `/api/plugins/tomatodl` 引用；wasm check + 手工链路 |
| 对拍（TS vs Rust）与端到端 QA | 测试工程师 / 调试工程师 | §10.3/§10.4 通过；对拍 fixture 固化 |
| 删除 TS 插件目录、seed 清单、插件清单 27→26（模式插件 7→6）、全仓引用清理 | 总控 / 后端 | §9.2 清单完成；`grep` 清零 |
| License 净室审计 | 代码审查员 / 安全工程师 | §11.4 清单打勾 |
| 文档维护 | 架构师 | 本文档 + `fanqie-downloader-plugin.md` v1.5 标注 + `docs/design/README.md` |

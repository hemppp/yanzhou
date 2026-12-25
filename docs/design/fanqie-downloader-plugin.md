# 番茄藏书插件（`novel.tomatodl`）设计 · 边界 / 安全 / 限流 / 版权

> **v1.5（2026-12-24）· 已被 Rust 内置模块取代**：用户已决定将番茄藏书用 Rust 重写并并入 `apps/server-rs` 作为内置模块（`novel-fanqie` / `novel-fanqie-protocol`），路由改为 `/api/fanqie/*`；TS 插件 `apps/plugins/manual/novel.tomatodl/`（含其 `THIRD_PARTY_NOTICES.md`）已移出仓库（归档于 `.tmp/archive/`，不随项目分发），MITNC-1.0 派生内容不再随项目分发，字体映射由官方 WOFF2 重新生成，6.1.7 签名保留 Apache-2.0 NOTICE。现行设计见 [`fanqie-rust-module.md`](fanqie-rust-module.md)；**本文档自 v1.4 起冻结为历史设计记录，不再作为现行实现或依赖口径**（文中 `novel.tomatodl`、`/api/plugins/tomatodl/*`、MITNC 许可等均指已被取代的 TS 插件形态）。
>
> 版本：v1.4（2026-12-24，历史记录）
> 状态：v1.1 已实现并通过 QA / 代码审查（2026-12-23）；v1.2 新增 `/chapters` 路由与扫榜联动（2026-12-24，已实现并通过 QA：`bun test` 58 pass、UI 验收 11/11 PASS）；v1.3 新增 `/chapter` 路由、可读正文预览、我的藏书与收藏行为变更（2026-12-24，已实现并通过 QA：`bun test` 69 pass、UI 验收 14/14 PASS）；v1.4 同步文档与实现（references 64 MiB 已落地、字体解密范围、空正文 502 口径、测试与行号引用）；本文档记录契约、复核发现与遗留项
> 范围：`apps/plugins/manual/novel.tomatodl/`、`apps/server/src/plugin/*`（宿主既有能力）、`apps/web-rs/src/features/tomatodl/`、`apps/server-rs/crates/domain/src/references.rs`、`apps/server-rs/crates/ai-api/src/bookscan.rs` 与 `fanqie_font.rs`（番茄榜单字体混淆解密还原：PUA 私用区字符按 362 条映射还原）、打包脚本
> 参考实现：`Jees996/fanqie-novel-downloader`（实际许可 **MIT + NO CLAUDE / MITNC-1.0**，非纯 MIT；只读参考，不直接运行；参考实现源码为外部仓库，不随本仓库分发）；6.1.7 签名参考 `ohbit/fanqie-dl`（Apache-2.0）

---

## 0. 结论摘要

1. **形态**：做成内置磁盘插件 `novel.tomatodl`（manual 模式），与 `novel.bookscan` 同形态；Server 面挂 `/api/plugins/tomatodl`（宿主强制鉴权 + 前缀边界），Web UI 由 `web-rs` 原生面板实现（同 bookscan 先例），插件 `web/index.tsx` 只注册命令。
2. **边界**：插件只申请 `routes` 权限（不碰 DB、不申请 `fs`），**不新增数据库 schema、不落盘书籍正文**；下载结果在内存保留 30 分钟，由前端读 `/result` 后调用现有 `POST /api/references` 存入参考书。
3. **宿主限制已修（2026-12-23）**：Rust `POST/PUT /api/references` 原受 axum 默认 **2 MiB** JSON body 限制；整本导入的请求体约是全书文本的 2 倍（`content` + `chapters[].content` 重复），会被 413 拦截。现已在 references 路由层 `DefaultBodyLimit::max(64 * 1024 * 1024)` 放宽到 64 MiB 并补测试（见 §6.1）。
4. **限流**：单任务执行 + 队列上限 2（超出 429 `BUSY`）；上游按参考实现节奏 **每批 ≤30 章、批间隔 ≥6s**（`appapi.py` `interval=6.0`），失败指数退避，遇验证码停止并报 `CAPTCHA_REQUIRED`。
5. **安全**：输入只接受分享文案/链接/纯数字 ID；链接解析逐跳校验**显式域名白名单**（8 个：`api.fqnovel.com`、`api5-normal-sinfonlinea.fqnovel.com`、`api5-normal-sinfonlineb.fqnovel.com`、`log5-applog-lq.fqnovel.com`、`fanqienovel.com`、`reading.snssdk.com`、`i.snssdk.com`、`changdunovel.com`，见 `server/security.ts` 的 `FANQIE_ALLOWED_HOSTS`；不放开任意 `*.fqnovel.com`），拒绝环回/私有/IP 字面量；设备与正文密钥缓存写到 `DB_PATH` 同级的 `fanqie-device.json`（无 `DB_PATH` 时回退 `data/`，已 gitignore），不写日志。
6. **版权**：面板常驻版权提示「仅供个人学习研究，请勿传播或用于商业用途，请支持正版」；不内置任何账号/设备凭据。**许可证注意**：上游 `Jees996/fanqie-novel-downloader` 实际许可证为 **MIT + NO CLAUDE（MITNC-1.0，非纯 MIT）**，且 6.1.7 签名的 5 头实现移植自 `ohbit/fanqie-dl`（Apache-2.0，含 `Daniel4871695/-` 上游 NOTICE）；`THIRD_PARTY_NOTICES.md` 需同时覆盖两者，详见 §5.4 与 §10 复核发现。

---

## 1. 现状与约束（已核实）

| 事实 | 依据 |
|---|---|
| 本地插件扫描 `apps/plugins/{manual,auto,shared,local}/{dir}/plugin.json`，父目录决定 mode | `apps/server/src/plugin/local-scanner.ts:1-24` |
| 安装门：G0 manifest（zod）→ G1 入口路径/存在 → G2 目录名匹配 id → G2.5 目录 mode 与 `manifest.modes` 一致 → G3 版本 → G4 依赖 | `local-scanner.ts:176-240`、`packages/core/src/manifest.ts:156-181` |
| 插件路由只能注册 `/api/plugins/{id}`（小写/连字符），宿主自动加 `requireAuth`；带 `X-Project-Id` 时校验归属并做模式门禁 | `apps/server/src/plugin/host.ts:296-350` |
| sidecar 启动时扫描并挂载磁盘插件；禁用/熔断后路由前缀被 mute 返回 404，卸载需重启 | `apps/server-rs/sidecar/plugin-host.ts:424-439`、`host.ts:368-374` |
| Rust `/api/plugins/*` 反向代理到 sidecar，**请求体上限 16 MiB**；`/api/references` 不经代理，直连 Rust domain（64 MiB 上限） | `apps/server-rs/crates/plugin-host/src/lib.rs:95`、`domain/src/references.rs` `router`（`DefaultBodyLimit`） |
| 桌面打包按 **显式清单** 复制 seed 插件到 `<userData>/plugins`（不覆盖已有文件）；升级时新目录会被补齐 | `apps/desktop/scripts/build-server-payload.mjs:223-230,389-401`、`apps/desktop-tauri/src/server.rs:527-584` |
| 参考实现上游：`reading.snssdk.com` APP 网关（匿名设备 + 签名 + AES 解密），`i.snssdk.com` 设备注册；默认每批 30 章、间隔 6s、最多 3 台设备 | 外部参考实现 `Jees996/fanqie-novel-downloader`（`core/appapi.py`，不随本仓库分发） |
| 参考书输入结构：`content` 与 `chapters:[{title,content}]` 同时保存，正文重复约 2× | `apps/server-rs/crates/domain/src/references.rs:269-292` |

---

## 2. 方案对比

| 方案 | 说明 | 优点 | 代价/风险 | 结论 |
|---|---|---|---|---|
| **A. Bun 插件 `novel.tomatodl`（推荐）** | 逻辑从参考实现移植为 TS（签名/加密/解析），运行在既有插件 sidecar；前端原生面板调插件路由，再用现有 references 接口入库 | 与 bookscan 同构；无新进程/新依赖；无 schema 变更；可禁用/删除回滚；算法封装在插件内不污染核心 | 需移植加密算法到 TS；依赖 sidecar（未启动时 503，同既有插件）；需改打包 seed 清单；references body 限制需调整 | **采用** |
| B. 写进 Rust domain | 在 Rust 后端实现抓取与解密，直接写 reference_books | 无 sidecar 依赖、性能好 | 需在核心引入 SM3/AES/自定义混淆解密与大量抓取代码；把高版权/ToS 风险逻辑编进核心；与「动态插件」架构相悖 | 放弃 |
| C. 内嵌 Python 参考实现 | 打包 Python 运行时起子进程 | 复用现成代码 | 体积与依赖暴增（数百 MB），跨平台打包复杂，桌面端已去除 Python 依赖 | 放弃 |

---

## 3. 模块边界与数据流

```
web-rs 前端面板 (features/tomatodl)
   │  1) POST /api/plugins/tomatodl/parse      { input }
   │  2) POST /api/plugins/tomatodl/download   { bookId, startChapter?, endChapter? }
   │  3) 轮询 GET  /api/plugins/tomatodl/progress/:jobId
   │  4) GET  /api/plugins/tomatodl/result/:jobId    （仅 done）
   │  ※ 扫榜条目：GET /chapters、/chapter（目录/正文预览）或 nm:tomatodl-open 事件带入 bookId/title
   ▼
Rust server /api/plugins/* 代理（16 MiB 请求上限）
   ▼
Bun sidecar → 插件路由 /api/plugins/tomatodl（requireAuth）
   │  上游：白名单域名 HTTPS（6s/批限流、超时、重试）
   │  状态：内存 Job Map（30 分钟 TTL）
   │  缓存：data/fanqie-device.json（匿名设备 + 正文密钥）
   ▼
web-rs 面板拿到 result → POST /api/references（Rust domain，直连，64 MiB 上限）
   ▼
参考书列表 / 拆书选择器可用
```

- 插件**不申请** `db:*` 权限；不直接写项目库；参考书写入复用既有 `POST /api/references`，数据所有权和校验仍归 Rust domain。
- 插件目录：`apps/plugins/manual/novel.tomatodl/{plugin.json,server/index.ts,web/index.tsx,THIRD_PARTY_NOTICES.md}`。
- 扫榜联动（2026-12-24）：扫榜番茄条目通过 `GET /chapters` + `GET /chapter` 做内联目录与正文预览，或经 `nm:tomatodl-open` 事件打开本面板并自动解析（见 §4.10）；「我的藏书」为按项目 `localStorage` 的本地书架。

---

## 4. 接口契约（评审版）

路由前缀 `/api/plugins/tomatodl`（由插件 `ctx.routes.register` 注册；宿主强制鉴权）。成功 `{ "data": ... }`，失败 `{ "error": { "code", "message" } }`。

### 4.1 `GET /health` → `{ data: { ok: true } }`

### 4.2 `POST /parse`

请求：`{ "input": "<分享文案 | 短链 | PC 链接 | 纯 bookId>" }`，`input` trim 后 1–2048 字符。

响应：

```json
{ "data": {
  "bookId": "7682836637625093182",
  "title": "…", "author": "…", "intro": "…", "coverUrl": "https://…",
  "wordCount": 0, "chapterCount": 123, "serialStatus": "完结|连载",
  "categoryTags": ["…"], "readingCountText": "…",
  "chapterTitles": ["第一章 …"]   // 可选；仅当章节数 ≤ 200 时返回，便于前端选择范围
} }
```

- 元数据缓存 10 分钟（按 bookId）。
- 错误：400 `INVALID_INPUT`（无法解析出 bookId / 输入超长 / bookId 非纯数字）、404 `BOOK_NOT_FOUND`、502 `UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`、429 `RATE_LIMITED`。

### 4.3 `POST /download`

请求：`{ "bookId": "…", "startChapter": 1, "endChapter": 30 }`（`startChapter`/`endChapter` 可省，缺省为整本；1-based 闭区间）。

- 校验：`bookId` 纯数字；`startChapter ≥ 1`；`endChapter ≥ startChapter`；若已知 `chapterCount`，`endChapter ≤ chapterCount`；否则 400 `INVALID_RANGE`。
- 并发：同一时间仅运行 1 个任务；队列最多等待 2 个；再提交返回 **429 `BUSY`**（`message` 含当前任务 id）。
- 响应 `{ "data": { "jobId": "<uuid>" } }`（无论实际 running 或 queued，进度接口给出状态）。

### 4.4 `GET /progress/:jobId`

```json
{ "data": {
  "jobId": "…", "bookId": "…", "title": "…",
  "status": "queued|running|done|error",
  "current": 3, "total": 30, "chapterTitle": "第三章 …",
  "error": { "code": "CAPTCHA_REQUIRED", "message": "…" }   // 仅 error
} }
```

- 取消后的任务：`status: "error"`，`error.code = "CANCELED"`（不扩展状态枚举，保持前端判断简单）。
- 过期 / 不存在：404 `JOB_NOT_FOUND`。

### 4.5 `GET /result/:jobId`

- 仅 `status == done` 时返回；否则 **409 `JOB_NOT_DONE`**（error/canceled 时也返回 409，`message` 提示原因）。
- 响应：`{ "data": { jobId, bookId, title, author, intro, coverUrl, sourceUrl, content, chapters: [{ title, content }] } }`；`content` 为全书拼接文本（与 chapters 一致，另含书名/简介/章节头尾排版），`sourceUrl` 为番茄书籍页 URL。任务过期 30 分钟后 `GET` 返回 404 `JOB_NOT_FOUND`；若任务记录仍在但结果已因「最多保留 3 个已完成结果」被淘汰，返回 409 `JOB_NOT_DONE`（提示重新下载）。

### 4.6 `POST /cancel/:jobId`

- queued：立即移除并标记 canceled；running：在下一批请求前停止；幂等返回 `{ "data": { "ok": true } }`；不存在 404。

### 4.7 `GET /chapters`

用途：扫榜条目的章节预览（只读目录，不创建下载任务）。

- 入参：query `bookId`，必须匹配 `/^\d{10,25}$/`（纯数字，10–25 位）；缺失或非法 → 400 `INVALID_INPUT`。
- 响应：

```json
{ "data": {
  "bookId": "7682836637625093182",
  "title": "…",
  "chapterCount": 123,
  "chapters": [ { "index": 1, "title": "第一章 …", "locked": false } ]
} }
```

- `chapters` 为完整目录（不截断，前端默认展示前 50 章并提供「展开全部」）；`index` 为 1-based 章节序号；`locked` 为上游付费/锁定标记（仅随目录返回，正文是否可取见 §4.8）。
- 复用抓取器 `fetchChapterList`（`crawler.ts`）：优先番茄目录 API，失败回落 landing 页；对外只暴露 `index/title/locked`，不暴露内部 `itemId`。
- 缓存：按 `bookId` 使用**有界 TTL 缓存**，命中不发上游请求，避免扫榜连续预览反复打上游。
- 限制：不占用下载任务队列（1 运行 + 2 等待）；超时与 `/parse` 同量级（外层约 40s，受 `FANQIE_TIMEOUT` 约束）。
- 错误（统一 `{ error: { code, message } }`）：400 `INVALID_INPUT`、404 `BOOK_NOT_FOUND`、429 `RATE_LIMITED`、502 `CAPTCHA_REQUIRED`、502 `UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`。

### 4.8 `GET /chapter`

用途：扫榜章节预览的正文阅读（只读，不创建下载任务，不复用下载队列）。

- 入参：query `bookId`（匹配 `/^\d{10,25}$/`）与 `index`（1-based 章节序号，正整数）；`bookId` 或 `index` 缺失/格式非法 → 400 `INVALID_INPUT`；`index` 超出目录范围 → 400 `INVALID_RANGE`（`message` 含总章数）。
- 响应：

```json
{ "data": {
  "bookId": "7682836637625093182", "index": 1,
  "title": "第一章 …", "content": "…", "locked": false
} }
```

- `locked` 仅为上游标记（付费/会员等），**不代表正文不可取**：无论 `locked` 与否都尝试取正文，`locked` 仅随结果透传；**任何来源正文为空即返回 502 `UPSTREAM_ERROR`**，`locked` 只决定提示文案（`locked: true` 提示「付费/会员章节正文为空，可能为 App 独占」，否则「章节正文为空，可能为 App 独占或付费章节」）。
- 正文来源优先级：landing 页前 10 章 → App 接口 → PC 章节页；复用既有抓取与解密链路。
- 缓存：按 `(bookId, index)` 可选**有界 TTL 缓存**。
- 限制：不占用下载任务队列；超时与 `/parse` 同量级。
- 错误（统一 `{ error: { code, message } }`）：400 `INVALID_INPUT`、400 `INVALID_RANGE`、404 `BOOK_NOT_FOUND`、502 `CAPTCHA_REQUIRED`、502 `UPSTREAM_ERROR`、504 `UPSTREAM_TIMEOUT`。

### 4.9 错误码总表

| HTTP | code | 场景 |
|---|---|---|
| 400 | `INVALID_INPUT` / `INVALID_RANGE` | 输入/范围非法 |
| 401 | `UNAUTHORIZED` | 宿主 `requireAuth` |
| 404 | `BOOK_NOT_FOUND` / `JOB_NOT_FOUND` | 书籍或任务不存在/过期 |
| 409 | `JOB_NOT_DONE` | 结果未就绪（error/canceled 同样返回 409） |
| 429 | `BUSY` / `RATE_LIMITED` | 任务队列满 / 上游限流 |
| 502 | `CAPTCHA_REQUIRED`（进度 `error.code` 亦可出现） | 触发平台风控验证，任务立即停止且不重试 |
| — | `CANCELED` / `JOB_TIMEOUT` | 仅在进度/结果 `error.code` 中出现（canceled 任务 HTTP 语义为 `status:"error"`） |
| 502 | `UPSTREAM_ERROR` | 上游异常（含取消设备后仍失败） |
| 504 | `UPSTREAM_TIMEOUT` | 上游超时 |
| 500 | `INTERNAL_ERROR` | 兜底 |

前端对 `CAPTCHA_REQUIRED` 单独提示「触发平台风控验证，请稍后重试」。`TOO_MANY_JOBS` 为内部旧码，对外统一映射为 429 `BUSY`。

### 4.10 扫榜 ↔ 番茄藏书联动（前端事件与交互约定）

- **入口**：扫榜（bookscan）结果中的番茄来源条目，标题可点击；条目内另有「章节预览」内联展开。
- **标题点击 → 打开面板并自动解析**：调用 `open_panel("tomatodl")` 打开番茄藏书面板，同时派发 `window` CustomEvent **`nm:tomatodl-open`**，`detail` 为 `{ bookId, title }`（不含正文/凭据；`bookId` 校验同 §4.7）。面板监听该事件后自动执行 `/parse`（与手动粘贴同一条链路），用户直接进入范围选择与下载，无需再次粘贴链接。
- **章节预览（可读正文）**：目录调用 `GET /chapters?bookId=…`（§4.7），默认展示前 50 章并提供「展开全部」；点击章节行调用 `GET /chapter?bookId=…&index=…`（§4.8），在预览区内阅读正文，支持「上一章 / 下一章 / 返回目录」；`locked` 章节只要取到正文即正常显示并标「付费章节」徽标，正文为空（任何来源均返回 502 `UPSTREAM_ERROR`，`locked` 仅影响提示文案）时提示不可预览（可能为会员/App 独占）。预览区提供「放入番茄藏书下载」按钮，等价于上述打开面板并带入 `bookId/title`。
- **我的藏书（本地书架）**：番茄藏书面板内按项目以 `localStorage` 保存书架，最多 50 本；每本记录 `bookId/title/author/chapterCount/updatedAt`；书架行可「打开」（自动解析该书）或「移除」。不写数据库、不跨项目共享。
- **收藏行为变更（2026-12-24）**：扫榜番茄条目的「收藏」**不再自动整本下载**，改为「加入书架 + 打开番茄藏书并自动解析」，由用户在番茄藏书面板选择范围后点击「开始下载」；非番茄条目收藏逻辑不变（仍写入参考书元数据）。
- **降级**：非番茄条目（无番茄书号，如起点/七猫）不显示「章节预览」，标题也不触发番茄藏书联动；`/chapters`、`/chapter` 失败（404/429/502/504）时内联显示错误并可重试，不影响标题点击；插件被禁用或 sidecar 不可用时，面板与预览显示不可用提示（回滚路径见 §7.2），扫榜其他功能不受影响。

---

## 5. 安全与合规复核

### 5.1 输入边界与 SSRF（已按实现校对）

- `input` 路由层上限 2048 字符（`server/index.ts` `MAX_INPUT_LENGTH`）；只作为「提取 bookId 的线索」，不把用户给的 URL 原样请求。
- **域名白名单（显式 8 项，`server/security.ts` `FANQIE_ALLOWED_HOSTS`）**：
  - `api.fqnovel.com`
  - `api5-normal-sinfonlinea.fqnovel.com` / `api5-normal-sinfonlineb.fqnovel.com`（APP 正文网关，6.1.7 签名版）
  - `log5-applog-lq.fqnovel.com`（匿名设备注册）
  - `fanqienovel.com`（PC 页面 / 目录 / 阅读页）
  - `reading.snssdk.com`（APP 网关基址）
  - `i.snssdk.com`（设备注册旧域，保留白名单）
  - `changdunovel.com`（短链 / Referer）
  - 匹配规则：`host === 白名单项 || host.endsWith('.' + 白名单项)`，即**精确匹配或该项的子域**；不存在通配 `*.fqnovel.com` 条目，未列出的子域（如其他 `*.fqnovel.com`）一律拒绝。
  - 实际出站地址（代码常量，均落在白名单内）：`api.fqnovel.com/novel_ug/share/landing_page`、`fanqienovel.com/api/reader/directory/detail`、`fanqienovel.com/reader/{itemId}`、`api5-normal-sinfonlinea.fqnovel.com/reading/reader/batch_full/v`、`log5-applog-lq.fqnovel.com/service/2/device_register/`、`reading.snssdk.com/reading/crypt/registerkey`。
- 链接解析（短链/分享文案）手动跟随重定向：**每一跳**都校验协议（`http`/`https` 均允许，仅白名单域名）、非 IP 字面量、非环回/私网/保留地址（`assertAllowedUrl`）；最多跟随 **5 跳**（`maxRedirects ?? 5`），超时 15s；页面与 APP 网关等非解析出站请求同样统一 `redirect: 'manual'` 逐跳白名单校验。
- 签名升级（2026-12）：正文/注册接口从 `x-argus/x-ladon` 长签改为 **5 个签名头**（`x-gorgon`、`x-helios`、`x-medusa`、`f13` 等），旧签会被上游返回 `code=110`；实现位于 `server/signer.ts`，单测覆盖（`signer.test.ts`）。
- 单请求超时：抓取器默认 20s、解析页 15s、APP 约定 30s（可由 `FANQIE_TIMEOUT` 覆盖）、`/parse` 与 `/download` 元数据预检外层 40s；`bookId` 必须匹配 `/^\d{10,25}$/` 并在拼接 query 时 URL 编码。
- **残留风险 / 建议（未实现项）**：
  1. ~~上游响应体大小未设硬上限~~ **已实现**：所有出站请求统一走 `fetchTextWithTimeout`，响应头与正文共用同一超时/取消控制；页面/元数据/解析 1 MiB、APP 正文批次 8 MiB、gunzip 输出 ≤16 MiB。
  2. ~~页面与 APP 网关请求默认跟随重定向~~ **已实现**：统一 `redirect: 'manual'` + 逐跳 `assertAllowedUrl`（≤5 跳）。
  3. 仅按 hostname 校验，未做 DNS 解析后的 IP 私网校验（白名单域名的 minor 风险，可接受）。
- 任何上游返回不得直接当作 HTML 注入前端（标题/正文按纯文本渲染）。

### 5.2 凭据与隐私

- 设备注册为匿名设备；设备与正文密钥写入 `fanqie-device.json`：路径优先 `FANQIE_DEVICE_CACHE` 显式指定，否则取 `DB_PATH` 所在目录，再回退 `repo/data`；目录不存在则创建；临时文件 + rename 原子写入，`chmod 0600`；缓存带 `version=2`，旧版自动忽略；不写日志、不进入导出包、`.gitignore` 已忽略 `/data/`。
- 插件不读取用户其他文件；不把书籍内容上传到任何第三方（除番茄上游请求外无外发）。
- 设备缓存越界/失效自动重新注册（`maxDevices=3`）；删除该文件即可重置。

### 5.3 限流与资源

- 上游节奏：批大小 ≤ 30 章、相邻批最小间隔 **6s**（默认 `FANQIE_APP_INTERVAL=6`，下限 0.5s；轮次重试间隔 ≥ 8s）；抓取器普通请求失败重试 3 次、线性退避；遇到验证码立即停止任务并报 `CAPTCHA_REQUIRED`，不自动换设备对抗风控。
- 本机防护：单执行任务 + 队列 ≤ 2（第 4 个提交 `429 BUSY`）；`parse` 元数据缓存 10 分钟（`metadataCache` 全局 Map，10 分钟 TTL + 20 条容量上限）；任务结果内存保留 30 分钟、最多保留 3 个已完成结果（超出淘汰最旧，此时 `/result` 返回 409 `JOB_NOT_DONE`）；运行中任务最长 60 分钟（`FANQIE_JOB_TIMEOUT_SEC=3600`，超时以 `error.code = "JOB_TIMEOUT"` 结束）；sidecar 退出/重启时内存任务自然失效（前端提示重新下载）。
- 日志只记录 jobId/bookId/进度/错误码，不记录正文与设备密钥。

### 5.4 版权与平台条款（含许可证复核发现）

- **许可证事实（已核对上游 LICENSE 原文，2026-12-23）**：
  - `Jees996/fanqie-novel-downloader` 的许可证是 **MIT + NO CLAUDE License (MITNC-1.0)**，不是纯 MIT。其中 Section 2 将 Anthropic PBC 及其关联方、以及在 Anthropic 控制/运营下的自动化系统（明确点名 Claude、Claude Code 等）列为 Excluded Party，并保留对复制、修改、分发、数据挖掘等全部权利；Section 1 要求再分发/派生作品保留该条款。
  - `server/signer.ts` 的 5 头签名实现移植自 **`ohbit/fanqie-dl`（Apache-2.0）**，其 NOTICE 声明核心来自 **`Daniel4871695/-`（Apache-2.0）**。Apache-2.0 要求保留 LICENSE/NOTICE 与变更说明，不能只保留 MITNC 一段。
  - `apps/plugins/manual/novel.tomatodl/THIRD_PARTY_NOTICES.md` 已同时包含 Jees996 的 MITNC-1.0 全文，以及 `ohbit/fanqie-dl` / `Daniel4871695/-` 的 Apache-2.0 全文、NOTICE 归属与修改说明（2026-12-23 补全）。
  - **合规风险（需用户/项目负责人决策，非技术问题）**：本插件由 Claude（Anthropic 的自动化系统）参与移植，而 MITNC 明确排除 Anthropic/Claude 对 Work 的使用与派生；若公开分发或随安装包发布，存在上游许可争议。可选处置：(a) 个人自用并自行评估风险；(b) 换用纯 MIT/Apache 许可的来源或基于协议公开描述做净室实现并移除来源移植代码（需独立作者/流程）；(c) 不随公开发布物分发该插件。技术侧已做的：完整保留上游许可原文与来源声明。
- 该能力用于把网络小说导入**本地参考书**做阅读与拆书学习；web 面板当前为**常驻版权提示条**（`features/tomatodl/mod.rs`「版权提示：仅供个人学习研究使用，请勿传播或用于商业用途，请支持正版」，`role="note"`），**未做**首次使用弹窗确认/勾选；如需更强确认可后续补（P3 建议）。
- 不内置账号、Cookie、设备凭据；不提供批量/并发抓取或转售相关功能；下载结果仅存本机参考书。
- 若平台条款/接口变化导致不可用：停用插件即可（回滚见 §7.2）。

---

## 6. 宿主改动（必须项）

### 6.1 提高 `/api/references` body 上限（已落地并验证）

- 现状（改前）：axum 0.8 默认 JSON body 上限 2 MiB；全仓无 `DefaultBodyLimit`；整本导入（`content` + `chapters[].content` 重复）对 100 万字中文约 6 MiB → **413**。
- 改动（已完成）：`apps/server-rs/crates/domain/src/references.rs:33` 路由层 `DefaultBodyLimit::max(64 * 1024 * 1024)`（覆盖该 router 的写路由）。
- 验证：3.6 MB 创建参考书返回 201（已由实现方验证）；回归测试已补于 `apps/server-rs/crates/domain/tests/structure.rs`：`references_accept_body_over_default_limit`（>2 MiB 返回 201）、`references_reject_body_over_64_mib`（>64 MiB 返回 413）。
- 说明：插件代理的 16 MiB 请求上限（`plugin-host/src/lib.rs:95`）不影响本路径——`/api/references` 不经 `/api/plugins/*` 代理；前端上传的是整本书（最大几十 MiB），64 MiB 足够。

### 6.2 参考书列表体积（P1 风险登记）

`GET /api/references/projects/{project_id}` 目前返回每本参考书的完整 `content` 与 `chapters`（`references.rs:100-110`）。整本导入后，参考书列表与拆书选择器一次拉取可能达数十 MiB。P0 不改契约；P1 建议增加轻量模式（列表不返回正文或只返回摘要，详情再取）。触发条件：单项目参考书总正文 > 5 MiB 或列表接口 P95 明显变慢。

---

## 7. 安装门、加载与打包

### 7.1 `plugin.json`（必须满足 G0–G4）

```json
{
  "id": "novel.tomatodl",
  "name": "番茄藏书",
  "description": "解析番茄小说分享链接/书号，下载章节并一键存入参考书（仅供个人学习研究）",
  "version": "0.1.0",
  "modes": ["manual"],
  "permissions": ["routes"],
  "dependsOn": [],
  "server": { "inject": ["routes"] },
  "web": { "inject": ["commands"] },
  "serverEntry": "./server/index.ts",
  "webEntry": "./web/index.tsx"
}
```

- 目录名 `novel.tomatodl` 与 id 一致（G2 通过）；位于 `manual/` 下，`modes` 必须恰为 `["manual"]`（G2.5 否则 `MODE_MISMATCH`）；权限只用白名单内的 `routes`；入口为目录内相对路径且文件存在（G0/G1）。
- 插件路由前缀必须为 `/api/plugins/tomatodl`（宿主正则仅允许小写字母/数字/连字符）；**不要**在请求里带 `X-Project-Id`（否则 manual 模式门禁对 auto 项目返回 404，且本插件不需要项目归属校验）。

### 7.2 加载与重启

- 开发态：`apps/plugins/manual/novel.tomatodl/` 新建后需**重启 Rust server**（`pnpm dev:server:rust` 或桌面端），sidecar 启动时扫描挂载；Rust `create_plugin` 的即时挂载路径不适用于手写插件。
- 桌面打包：`apps/desktop/scripts/build-server-payload.mjs` 的 seed 清单是显式的（`:223-230` 依赖收集与 `:389-401` 复制），**必须把 `['manual','novel.tomatodl']` 加入两处**，并在自检列表（`:411-417`）加 plugin.json 检查；否则安装包里没有该插件。
- 升级播种：`copy_dir_no_clobber` 会把新目录复制到 `<userData>/plugins/manual/`（已存在文件不覆盖），老用户升级后重启即可出现。
- 若插件依赖新增 npm 包：须写在插件自己的 `package.json` 中（`addFrom` 会收集），否则桌面端缺少依赖。
- 回滚：插件管理器禁用 → 路由前缀立即 404；删除插件目录 + 重启 → 完全移除；`web-rs` 的 builtin 面板与命令在 `builtin.rs` 移除。无数据库 schema 变更、无迁移，已导入的参考书仍作为普通参考书存在。

---

## 8. 工作项与验证

| 项 | 负责人 | 验证 |
|---|---|---|
| 插件 server（TS 移植：parser/appapi/decryptor/crawler + 路由 + 任务队列 + 设备缓存） | 后端工程师 | 单测（parser/解密/超时/错误分支 mock）；契约 8 个端点可用（含 `/chapters`、`/chapter`） |
| `references.rs` 提高 body 上限 + 测试 | 后端工程师 | >2 MiB 创建成功、>64 MiB 413 |
| `plugin.json`、`web/index.tsx`、`THIRD_PARTY_NOTICES.md`、seed 清单 | 前端设计师 / 后端工程师 | 插件启动日志 `插件已挂载: novel.tomatodl`；桌面打包后 resources 含该目录 |
| web-rs 面板（解析→卡片→范围→进度→存参考书→拆书入口）与 builtin 注册 | 前端设计师 | wasm check + 手工链路 |
| 验收脚本（解析《探郎，！》、1–3 章下载、进度、结果、入库、刷新保留、拆书可选） | 测试工程师 | 6s/批限流下小范围通过 |
| 安全复核（白名单、超时、密钥不落日志、无未授权外发） | 安全工程师 / 代码审查员 | 静态检查 + 针对非法输入用例 |

---

## 9. 风险与重审条件

| 风险 | 影响 | 缓解 |
|---|---|---|
| 上游接口/签名/加密变更 | 插件不可用 | 错误归为 `UPSTREAM_ERROR` 并提示；可禁用插件；升级仅改插件内模块 |
| 平台风控/验证码 | 下载中断 | 停止任务并提示 `CAPTCHA_REQUIRED`，不自动对抗；用户稍后重试 |
| 整本导入导致列表接口过大 | 参考书面板/拆书变慢 | §6.2 P1 轻量列表；单次导入前显示预计大小 |
| body 上限遗漏 | 整本导入 413 | §6.1 列为 P0 必改，附测试 |
| 设备缓存泄露 | 匿名设备标识/正文密钥泄露 | `data/` 已忽略；文件权限 0600；不写日志；可删除重置 |
| 版权/ToS 争议 | 合规风险 | 首次确认提示、仅本地参考书用途、保留 MIT 声明、不内置凭据；若作者要求可整体下线插件（回滚成本极低） |
| 任务结果内存占用 | 长书 + 多结果内存上涨 | 单执行 + 队列 ≤2、结果最多 3 个、30 分钟 TTL、60 分钟任务上限 |

**重审条件**：上游协议改动、参考书列表改为轻量接口、插件需要离线/批量能力、或引入新的外部服务域名时，重审本文档与白名单。

---

## 10. 复核记录（2026-12-23，实测）

复核方式：逐文件静态核对 + 运行插件单测（`bun test server/__tests__`：**45 pass / 0 fail，9 个文件**（审查修复后复跑））+ 宿主脚本/路由核对。未改实现文件。

### 10.1 契约对齐（已核实通过）

| 项 | 结果 | 依据（符号 / 函数引用；行号可能漂移） |
|---|---|---|
| 路由前缀 `/api/plugins/tomatodl`、manifest（G0–G4 字段） | 通过 | `plugin.json`、`server/index.ts` `createRouter` / `apply`（`ctx.routes.register(PREFIX, router)`） |
| 错误码映射 `PUBLIC_CODE_MAP` + `httpStatusFor` | 通过 | `server/errors.ts` `PUBLIC_CODE_MAP` / `httpStatusFor`（400/401/404/409/429/502/504/500 与 §4.9 一致；内部码 `ABORTED→CANCELED`、`NETWORK→UPSTREAM_ERROR`、`TIMEOUT→UPSTREAM_TIMEOUT`、`TOO_MANY_JOBS→BUSY` 等收敛正确） |
| 队列 1 运行 + 2 等待，超出 429 `BUSY` | 通过 | `job-manager.ts` `createJobManager` / `enqueue`（`maxWaiting` 默认 2）、`index.ts` `POST /download` |
| 取消 → `status=error` + `error{code:"CANCELED"}` | 通过 | `job-manager.ts` `cancel` / `JOB_TIMEOUT` 处理 |
| progress 返回 `jobId`，`error` 为对象 / 缺省不出现 | 通过 | `job-manager.ts` 任务视图（`get` 返回值） |
| result 含 `jobId/content/chapters/sourceUrl`，未完成 409 | 通过 | `index.ts` `GET /result/:jobId`、`crawler.ts` 结果组装 |
| `JOB_TIMEOUT` 60 分钟 | 通过 | `index.ts` `createDefaultManager`（`FANQIE_JOB_TIMEOUT_SEC` 默认 3600s）、`job-manager.ts` 超时处理 |
| range 校验 `INVALID_RANGE`（正整数、start≤end、≤ chapterCount） | 通过 | `index.ts` `POST /download` 与 `positiveIndex` / 范围校验 |
| `chapterTitles` 仅 `chapterCount ≤ 200` 返回 | 通过 | `crawler.ts` `fetchMetadata` |
| 设备缓存优先 `DB_PATH` 目录（另支持 `FANQIE_DEVICE_CACHE`），原子写 + 0600 | 通过 | `app-api.ts` 设备缓存路径解析与原子写 |
| 元数据缓存 10 分钟 | 通过 | `crawler.ts` `metadataCache`（TTL + `METADATA_MAX_ENTRIES`） |
| 批 ≤30 章、间隔 6s、验证码停止 | 通过 | `app-api.ts` `gunzipWithLimit` / 批请求逻辑、`signer.ts` 5 头 |
| 8 个白名单域名 + 子域匹配 + 禁 IP/私网/环回 | 通过 | `security.ts` `FANQIE_ALLOWED_HOSTS` / `assertAllowedUrl` |
| Rust `/api/references` 64 MiB 上限 | 通过 | `references.rs` `router`（`DefaultBodyLimit::max`） |
| 桌面打包三处加入 `['manual','novel.tomatodl']` | 通过 | `build-server-payload.mjs` seed 清单与自检项 |
| web-rs 面板注册/分发/命令 | 通过 | `builtin.rs` 登记与命令注册、`pages/project.rs` 面板分发、`features/mod.rs` `pub mod tomatodl` |

### 10.2 复核发现（需处理/登记）

| 级别 | 问题 | 建议 |
|---|---|---|
| **P1（合规）** ✅已处理 | `THIRD_PARTY_NOTICES.md` 曾只覆盖 Jees996（MITNC-1.0），缺少 `ohbit/fanqie-dl`（Apache-2.0）与 `Daniel4871695/-` NOTICE 归属 | 已追加 Apache-2.0 全文、NOTICE 归属、修改说明与 `signer.ts` 派生关系（2026-12-23） |
| **P1（合规决策）** | 上游许可证为 MITNC-1.0（排除 Anthropic/Claude 用于修改、分发、派生）；本次移植由 Claude 参与，公开分发存在许可争议 | 交用户/项目负责人决定处置（个人自用 / 换源+净室 / 不随公开发布物分发）；技术侧保持完整许可声明 |
| P2（安全） ✅已处理 | 非解析类出站请求（crawler/app-api 常量 URL）使用 `fetchWithTimeout` 默认跟随重定向，且调用前未再过 `assertAllowedUrl` | 已统一 `redirect: 'manual'` 并逐跳校验（≤5 跳） |
| P2（资源） ✅已处理 | 上游响应体无大小上限；全局 `metadataCache` 无容量上限 | 已加 `fetchTextWithTimeout`（1 MiB/8 MiB）与 gunzip ≤16 MiB；`metadataCache` 10 分钟 TTL + 20 条上限 |
| P3（交互） | 面板为**常驻版权提示条**，无首次使用确认弹窗；同一本书重复导入会生成多本参考书（未按 `source` 去重） | 与产品确认是否加首次确认；重复导入可在前端按 `source` 检测并提示覆盖/跳过 |
| P3（细节） ✅已处理 | `parser.ts` 输入长度上限 8192 与路由 2048 不一致 | 已统一为 2048；裸 ID 统一 10–25 位 |

### 10.3 2026-12-24 变更记录（第一轮、第二轮均已实现并通过 QA）

| 项 | 状态 | 说明 |
|---|---|---|
| 新增 `GET /api/plugins/tomatodl/chapters` | 已实现并通过 QA | 见 §4.7；复用 `fetchChapterList`（目录 API + landing 回落），有界 TTL 缓存，错误码沿用 §4.9 |
| 扫榜 ↔ 番茄藏书联动 | 已实现并通过 QA | 见 §4.10；标题点击 `open_panel("tomatodl")` + `nm:tomatodl-open`（`{ bookId, title }`），内联章节预览（前 50 章 + 展开全部 + 「放入番茄藏书下载」），非番茄条目降级 |
| 新增 `GET /api/plugins/tomatodl/chapter` | 已实现并通过 QA | 见 §4.8；正文优先级 landing 前 10 章 → App 接口 → PC 章节页，`locked` 仅为上游标记，仍尝试取正文并随结果透传；任何来源正文为空即 502 `UPSTREAM_ERROR`（`locked` 只决定提示文案，可能为会员/App 独占），不占用下载队列，可选有界 TTL 缓存 |
| 扫榜章节预览升级为可读正文 | 已实现并通过 QA | 点章节行拉 `/chapter`，预览区阅读（上一章 / 下一章 / 返回目录）；`locked` 且取到正文正常显示并标「付费章节」徽标，正文为空（502）时提示不可预览（可能为会员/App 独占） |
| 番茄藏书「我的藏书」本地书架 | 已实现并通过 QA | 按项目 `localStorage`，最多 50 本，字段 `bookId/title/author/chapterCount/updatedAt`，书架行「打开」/「移除」 |
| 扫榜番茄条目「收藏」行为变更 | 已实现并通过 QA | 不再自动整本下载，改为「加入书架 + 打开番茄藏书并自动解析」，由用户选范围点「开始下载」；非番茄条目收藏逻辑不变 |
| 验证（已补齐） | 已验证 | 插件单测：`bun test server/__tests__` 69 pass（10 个文件，含 `chapter-preview.test.ts`、`router.test.ts`、`job-manager.test.ts` 等，覆盖 `/chapters`、`/chapter` 与错误分支）；QA：UI 验收 14/14 PASS（扫榜标题点击自动解析、预览展开/放入下载、可读预览翻页、书架 50 本上限与移除、收藏行为；非番茄条目无预览） |

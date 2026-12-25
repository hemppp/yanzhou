# 桌面安装包体积评估（Tauri 2 + Rust 后端 + WASM 前端）

> **状态：测量快照（2026-12-10）。** 当时仅做测量、未产出安装包；后续已实际产出 Tauri NSIS 安装包（见 `apps/desktop-tauri/README.md` 与 `release/release-notes-v1.4.9.md`）。
>
> 测量日期：2026-12-10。**仅做测量，未产出安装包**（用户明确要求先不打包）。
> 全部数字来自本机实际构建产物 + 7-Zip LZMA2 `-mx=9` 压缩，NSIS 的 LZMA 参数与之一致。

## 结论

| 场景 | 安装包大小 | 说明 |
|---|---|---|
| **最小可用包**（无插件宿主、无 Bun） | **约 19 MB** | 壳 + 后端 + 前端产物，插件路由降级 503 |
| **完整包（推荐）** | **约 24 MB** | 加上 5.3 MB 的 Bun 插件宿主载荷 |
| **完整包 + 内置 Bun 运行时** | **约 59 MB** | 再塞 111 MB 的 `bun.exe`（压缩后 36 MB） |

对比参照：现有 Electron 版便携 zip 为 **190 MB**，Electron 安装后约 490 MB；Bun 单文件 PoC 为 **114 MB**。

**所以换成 Tauri + Rust 之后，安装包体积会降到原来的 1/8 左右。**

## 实测明细（压缩前 → LZMA2 压缩后）

| 构件 | 原始 | 压缩后 | 备注 |
|---|---|---|---|
| Tauri 壳 `novel-desktop-tauri.exe` | 28.8 MB | 8.3 MB | release 构建，未 strip 符号 |
| Rust 后端 `novel-server-rs.exe` | 33.4 MB | 11.5 MB | release；`strip` 后 23.3 MB，压缩约 8.5 MB |
| 前端 WASM | 7.4 MB | 1.9 MB | 已去 name/producers 段；**未去时为 24.8 MB / 2.7 MB** |
| 前端 JS 引擎（生产态） | 0.66 MB | 0.18 MB | TipTap + dockview；开发态为 5.0 MB |
| 前端 CSS + HTML + 字体 | 0.85 MB | 0.14 MB | 6 个样式表 + 图标 |
| 数据库迁移 `drizzle` | 0.1 MB | — | 纯 SQL |
| Bun 插件宿主载荷 | 56.0 MB | 5.3 MB | 122 个第三方包 + 5689 文件 |
| `bun.exe`（可选） | 111 MB | 36.4 MB | 111 MB 是未压缩的可执行文件 |

三项核心二进制（壳 + 后端 + WASM）合起来 69.5 MB，压进一个 7z 后是 **10.6 MB**——压缩率约 85%，因为都是代码段。

## 能再省的地方

按收益排序，都还没做：

1. **`strip` 后端二进制**：33.4 MB → 23.3 MB（压缩后省约 3 MB）。MinGW 的 `strip.exe` 直接可用，已实测 strip 后 `/api/health` 正常。
2. **插件宿主载荷裁剪**：56 MB 里有几块可以砍。
   - `sql.js` 19 MB，其中 `dist/` 下的 `sql-asm*.js`（5.4 MB × 2）和 `*-debug.wasm`（0.72 MB）在 Node/Bun 下用不到，只需 `sql-wasm.wasm`（0.65 MB）。
   - `@openai/agents-realtime` 11 MB —— 全仓 `grep` 无任何引用，是 `@openai/agents` 的 peer 依赖被整包带进来的。
   - `@openai/agents-core` 9.2 MB、`openai` 8.8 MB、`drizzle-orm` 6.8 MB —— 这些是真正用到的，别动。
   - 只砍前两项：56 MB → 约 26 MB，压缩后从 5.3 MB 降到约 2.5 MB。
3. **Tauri 壳 strip**：未 strip 28.8 MB，strip 后通常降到 20 MB 上下。
4. **去掉重复 CSS**：`apps/web/dist` 里的 `app.css`（225 KB）与 `project.css`（166 KB）是 React 版的样式，web-rs 实际只用到其中少量变量。彻底核对后可以只留 `web-rs-tailwind.css` + `web-rs.css` + `nm-engine.css`，省约 0.3 MB（压缩后忽略不计）。

## 已落地的一处优化

`apps/web-rs/build.mjs` 的 `wasm-bindgen` 调用加了 `--remove-name-section --remove-producers-section`：

```
24.8 MB → 7.4 MB（未压缩）
 2.7 MB → 1.9 MB（gzip）
```

`name` 段存的是符号名，只服务调试堆栈；`producers` 段是构建工具遥测。两者都不参与运行。构建后实测编辑器、页面视图页码条、AI 对话面板均正常，控制台无报错。

## 安装包构成的注意点

- **`bun.exe` 是可选依赖**：不随包投递时，插件路由（`/api/plugins/*`）降级为 503，核心写作、AI 对话、导出等功能全部正常。`resolve_bun()` 支持 `BUN_BIN` / `NOVELMUSE_BUN_BIN` 环境变量兜底。
- **WebView2 不计入安装包**：Windows 10/11 自带；Win10 早期版本由 NSIS 引导器按需下载（约 1.5 MB 的引导器，运行时联网装）。
- **`tauri.package.conf.json` 是打包专用 overlay**：基础 `tauri.conf.json` 故意不含 `resources`，否则 `cargo check` 在 payload 尚未生成时会报「resource path doesn't exist」。打包顺序必须是 `build-server-payload` → `build-plugin-host-payload` → `build-rust-server` → `cargo tauri build --config tauri.package.conf.json`。

## 本地存储占用（安装后 / 运行时）

### 安装后磁盘（解压态）

| 部分 | 大小 |
|---|---|
| 壳 + 后端 + 前端 + 迁移 | 约 74 MB |
| `plugin-host` 载荷（若随包） | 56 MB |
| `bun.exe`（若随包） | 111 MB |
| **合计** | **约 74 / 130 / 241 MB** |

### 用户数据目录 `<userData>`（打包态 `%APPDATA%\NovelMuse`）

```
<userData>/data/                    主库 + 项目库
<userData>/data/novelmuse.db        主库（28 表 / 74 索引）
<userData>/data/projects/<id>.db    每本书一个库（21 表 / 60 索引）
<userData>/plugins/                 插件根（auto/manual/shared/local）
<userData>/app-runtime/             更新器替换目标（web-dist 生效于此）
<userData>/logs/main.log            主进程日志
```

实测（3 个项目、每本只有一章）：

| 项 | 大小 |
|---|---|
| 主库 `novelmuse.db` | 432 KB |
| 空项目库（只有 schema） | **344 KB** |
| 一本有内容的书（1 章 / 4 角色 / 3 地点） | 344 KB |
| 全部数据目录 | 2.1 MB |

**空项目库就要 344 KB**，因为项目库建了 21 张表 + 60 个索引（含全部实体、快照、审计表），schema 本身占满了 86 个 4 KB 页。这与 Electron 版口径一致（同一套 drizzle 迁移），不是 Tauri 版引入的。

### 增长主要来自快照

`snapshots` 表按章节存整篇正文副本，自动快照按章保留最近 20 个（`MAX_AUTO_SNAPSHOTS_PER_CHAPTER = 20`）。按一章 3 万字估算：

- 单章：88 KB × 20 ≈ **1.7 MB**
- 100 章：**约 172 MB**

这是数据目录里唯一会持续膨胀的部分。目前没有全局配额或跨章节清理，只有「每章 20 个」这一条上限。

### 浏览器侧（localStorage + IndexedDB）

WASM 前端把「本机偏好」放在 WebView 的 localStorage 里，不进数据库：

| 键 | 内容 |
|---|---|
| `nm:web-rs:dock:<key>` | dockview 布局（每项目一份，约 0.5–0.9 KB） |
| `nm:web-rs:current-chapter` / `project-id` / `project-mode` | 当前上下文 |
| `nm:web-rs:page-view` / `quick-phrases` / `typography` | 界面偏好 |
| `nm:bookshelf-library` | 书架选的手写台/AI 库 |
| `novelmuse:theme` / `fonts` / `stats` / `autoSaveInterval` | 主题、字体、统计、自动保存间隔 |
| `novelmuse:wallpaper` / `sound` | 壁纸（data URL，单键上限 4 MB）、音效 |
| `novelmuse:achievements` | 成就解锁记录 |

实测 7 个键合计 **1.9 KB**，其中布局 JSON 占 1.9 KB 里的 1.87 KB。壁纸是唯一可能撑大的项（上限 4 MB，超过时明确报错拒绝）。

IndexedDB 有一个库 `novelmuse_db`（表 `encrypted_data`），只用于「设置 → 安全」的加密自测往返，写入一条 `nm:security:test` 记录。

> 这些数据在 WebView2 的 profile 目录里，即 `%LOCALAPPDATA%\com.novelmuse.desktop\EBWebView\`（Tauri 默认 `app_local_data_dir`），与 `<userData>` 是两个位置。一个同类 WebView2 应用的空 profile 实测约 34 MB（缓存、字体、GPU 缓存等），这部分由 WebView2 自己管理，不随安装包走。

## 复现方法

```powershell
# 1. 构建前端（已在 build.mjs 里去 name 段）
node apps/web-rs/build.mjs

# 2. 构建后端 release
cd apps/server-rs; cargo build --release -p novel-server-rs

# 3. 构建 Tauri 壳 release
cd apps/desktop-tauri; cargo build --release

# 4. 量体积（LZMA2 -mx=9 与 NSIS 的压缩参数等价）
& "C:\Program Files\7-Zip\7z.exe" a -t7z -m0=lzma2 -mx=9 out.7z `
  apps\server-rs\target\release\novel-server-rs.exe `
  apps\desktop-tauri\target\release\novel-desktop-tauri.exe `
  apps\web-rs\dist\pkg\novel_web_rs_bg.wasm
```

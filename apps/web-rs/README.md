# 砚舟前端（Rust/WASM · Leptos）

`apps/web` 的 Rust 重写版本，与 `apps/server-rs` 配套。设计、分批与并行约定见
[`docs/architecture/frontend-rust-rewrite.md`](../../docs/architecture/frontend-rust-rewrite.md)。

## 构建

先确认 Rust 工具链（`cargo` / `wasm-bindgen`）已在当前 shell 的 `PATH` 中；若使用本机工具链初始化脚本，请按你的环境自行 source。

```powershell
# 1) 先构建 apps/web，提供旧构建样式/字体（web-rs 构建会从 apps/web/dist 复制 CSS/字体）
pnpm --filter @novel/web build
# 2) 构建 web-rs
node apps/web-rs/build.mjs
```

首次需要：

```powershell
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

产物在 `apps/web-rs/dist`，用 Rust server 托管（以下为仓库根目录下的相对路径示例）：

```powershell
$env:WEB_DIST_PATH="apps\web-rs\dist"
$env:PORT="3833"
$env:DB_PATH=".tmp\web-rs\novelmuse.db"
$env:MIGRATIONS_DIR="packages\db\drizzle"
apps\server-rs\target\debug\novel-server-rs.exe
```

## 验证

```powershell
node scripts/verify/verify-web-rs.mjs
```

覆盖：`/api/health`、`/` 静态托管、wasm/js 资源 MIME、`/bookshelf` SPA 回退、项目 CRUD。

## 当前进度

- 路由：`/`、`/bookshelf`、`/project/:id`、`/project/:id/:chapterId`、`/settings`。
- 书架：搜索、排序、程序化封面、新建/编辑/删除。顶栏三列网格（书库切换居中），
  窄屏 ≤720px 搜索框折叠成图标、点开展开，≤560px 书库切换独占第二行。
  全库概览条（作品/总字数/章节/连续天数/今日目标环/近 7 天柱状图）、书卡目标进度线。
- 写作体验：专注模式（顶栏「专注」/ Esc，收起活动栏与标签行）、状态栏今日字数与
  本次写作时长/速度、项目总字数实时跟随。
- 创作台壳层与 React 版一致：顶栏（返回 + 面包屑 + 重写/夜间/设置）、左侧活动栏（写作/资料/工具分组、
  悬停飞出标签）、dockview 标签行（堆叠/关闭/拖出分屏/布局持久化）、底部面板细条、状态栏
  （保存态/总字数/模式/时钟）。
- 面板：大纲/时间线/笔记/参考书/快照/角色/地点/物品/事件/伏笔/书角/批注/统计/积分/导出/
  关系图/地图/AI 对话/技能库；Auto 模式另有流水线/讨论回看/本章计划/实体与设定/记忆审计/
  正文阅读/章节体检。
- 大纲编辑器：左右分栏（左栏节点列表 + 搜索，右栏编辑标题/类型/故事时间/内容）。
- 设置：通用/外观/AI 配置/安全（本地加密）/插件管理/更新探测。
- 插件：Rust 注册表驱动页签 + 8 个内置插件描述 + iframe 动态插件兼容层。
- 全局：Ctrl/Cmd+K 命令面板（含全部面板与插件命令）、Toast、CSP；章节提案确认后写回章节。
- 新手引导：聚光灯分步导览。**首次进入创作台自动播一次写作功能引导**（13 步），
  首页 10 步 / 书架 8 步为手动入口（设置 → 通用、命令面板）；
  `nm:web-rs:tour:*` 记录已看过，跨页启动用 `nm:web-rs:tour:pending`。
- 编辑器：查找替换（Ctrl+F）、选区气泡菜单、GhostText 续写。
- 导出：Markdown / HTML / 纯文本 / PDF / DOCX / EPUB + 砚舟整包；另有**整书按章导出**
  （ZIP → `书名/第一章 xxx.md` 每章一个文件，支持 md / txt / html）。
- 插件面板：发布中心、字体排版、势力；实体扫描（`/ai/scan`）。
- 批注：选区菜单 → 弹窗 → `POST /api/annotations`（实测落库）。
- Auto 工作台：流水线启动/运行（SSE）/批准/打回/放弃、记忆冲突裁决。
- 快捷短语：底部面板（角色/地点/物品 + 自定义），点击插入光标处，细条显示条数。
- 批注：正文高亮（Decoration）+ 章节头显示批注数。
- Auto 模式：专用三栏工作台（对话 / 看板 / 正文），与手写台壳互斥。
- Tauri：`cargo build` 已能产出 `novel-desktop-tauri.exe`（安装器打包与签名仍需 Tauri CLI）。
- A4 页面视图（章节头开关，CSS 分栏分页 + 页码 + 翻页）。
- 批注重锚定、跨文本节点查找替换、顶栏「重写」真正发送给 AI。
- 动效：统一缓动层（页面/面板/弹窗/菜单/Toast/卡片/导航，含 stagger 与 reduced-motion 降级）。
- AI 对话：输入区与 React 同构（圆角卡片 / 拆书 chip / 28px 圆形发送键 / 提示条）；面板用
  `position:absolute;inset:0` 贴满内容区，`.dv-content-container` 需 `position:relative`。
- 跳转性能：`services/cache.rs` 缓存 GET 响应（TTL 30s，写操作即失效）；落地页空闲预取书架、
  书卡悬停/按下预取该书（含创作台首屏 8 条面板数据）、设置入口悬停预取设置页三条接口；
  同路径并发请求合并。实测落地页→书架 21ms、进创作台 87ms、打开设置页 48ms，均零请求。
- 未完成：Tauri 安装器打包与代码签名、更新器端到端冒烟。
- 构建：`node apps/web-rs/build.mjs`（同时产出 `dist/assets/nm-engine.js`）。
- 后续批次见架构文档 §5；迁移清单见 `frontend-port-inventory.md`。

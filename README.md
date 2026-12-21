# 砚舟

> 以人为核心的长篇小说创作工具 —— 追踪角色、地点、物品与事件，帮作者保持叙事的一致性与深度。

空山雨后 · 水墨主题 · 本地优先

---

## 功能

- **沉浸式编辑器** — 类 Typora 的写作体验，自动保存、实时字数、专注模式
- **章节与大纲** — 卷 → 章两级章节管理，左右分栏大纲与故事时间线
- **资料库** — 角色 / 物品 / 地点 / 事件 / 时间线 / 参考书 / 笔记 / 快照
- **伏笔与批注** — 伏笔状态跟踪、划词标注实体与伏笔
- **AI 伴写** — 侧栏对话、选中续写、Ghost 预判、实体提取、一致性检查
- **创作工具** — 脑洞 / 简介 / 抽卡 / 风格蒸馏，配合扫榜与联网搜索
- **插件系统** — 手写台 / AI 写作模式，面板自由组合，第三方插件隔离运行
- **发布与导出** — 发布前预检与记录；整本书按「文件夹 + 章节」导出

---

## 设计理念

- **以人为核心**：AI 只做伴写与校验，作者始终保留最终决定权
- **本地优先**：数据全部落在本机 SQLite，无账号、无激活码、不限次数
- **沉浸书写**：绢本设色视觉与克制安静的界面，让工具退到文字之后
- **开放扩展**：插件按创作模式隔离运行，可按自己的习惯自由组合

---

## 快速开始

环境：Node ≥ 24、pnpm 11、Rust stable（含 `wasm32-unknown-unknown` 与 `wasm-bindgen-cli 0.2.130`）。

```bash
pnpm install
node apps/web-rs/build.mjs
export WEB_DIST_PATH=apps/web-rs/dist
pnpm dev:server:rust
# 打开 http://127.0.0.1:3774
```

桌面端可直接下载 GitHub Releases 的安装包（`yanzhou_x.x.x_x64-setup.exe`）。

---

## 技术栈

- **前端**：Leptos 0.8（CSR / WASM）· TipTap · dockview
- **后端**：Rust · axum · sqlx（SQLite）
- **桌面**：Tauri 2 · Bun sidecar（cordis 插件宿主）

旧版 React / Electron 实现与完整架构、打包说明见 [`docs/`](docs/)。

---

## 文档

- [功能详解](docs/features-detailed.md)
- [架构文档](docs/architecture/)
- [视觉身份](docs/design/yanzhou-visual-identity.md)

---

## 许可证

[Apache License 2.0](LICENSE) © 2026 hemppp

# 架构文档索引

> 返回 [文档总索引](../README.md) · 适用版本：1.5.1（2026-12）
>
> 状态说明：**现行规范** 可直接依据；**设计稿** 是否已实施以文中状态与代码为准；
> **历史快照** 为 React / Electron 时代或迁移期记录，仅作参考。

## 现行规范

| 文档 | 说明 | 状态 |
|---|---|---|
| [plugin-standard.md](plugin-standard.md) | 插件安装标准（`novel-plugin-standard/1.0`）：安装门、隔离与标准错误码 | 现行规范 |
| [plugins-inventory.md](plugins-inventory.md) | 插件化清单：模块、路由、模式归属与数量口径 | 现行清单（26 个） |
| [bun-runtime.md](bun-runtime.md) | Bun 运行时支持（目录分发），保留动态插件与 SQLite 数据层 | 现行（已实现） |
| [rust-rewrite-batches.md](rust-rewrite-batches.md) | Rust 后端重写分批执行方案与各批次状态 | 现行（决策与批次记录） |
| [frontend-rust-rewrite.md](frontend-rust-rewrite.md) | 前端 Rust/WASM（Leptos）重写主文档 | 现行（迁移主文档；批次状态以代码为准） |
| [framework-tree.md](framework-tree.md) | 框架展示树（2026-12-24 按现行 Rust 栈重写） | 现行（手工维护） |

## 设计稿

| 文档 | 说明 | 状态 |
|---|---|---|
| [frontend-editor-dock-bridge.md](frontend-editor-dock-bridge.md) | 前端富文本编辑器与停靠布局桥接设计 | 设计稿（已实施） |
| [ai-writing-architecture.md](ai-writing-architecture.md) | AI 写作框架完整架构设计 | 设计稿（实施状态见自动写作插件目录） |
| [ai-writing-multiagent-pipeline.md](ai-writing-multiagent-pipeline.md) | 多智能体协作写作流水线设计 | 设计稿（M1 已完成，2026-09-13） |

## 历史快照（归档）

| 文档 | 说明 | 状态 |
|---|---|---|
| [backend-rust-rewrite-assessment.md](backend-rust-rewrite-assessment.md) | 后端 Rust 重写评估 | 历史评估（2026-12-09，结论已被后续决策推翻） |
| [bun-single-file-poc.md](bun-single-file-poc.md) | Bun 单文件 PoC 报告 | 历史快照（2026-12-09） |
| [desktop-package-size.md](desktop-package-size.md) | 桌面安装包体积评估 | 历史快照（2026-12-10 测量） |
| [desktop-packaging-adr.md](desktop-packaging-adr.md) | ADR-0008 桌面端打包契约 | 历史 ADR（2026-10-02 冻结，Electron 时代） |
| [dock-protocol-adr.md](dock-protocol-adr.md) | ADR-0007 DOCK 协议与 VS Code Dark Modern 主题契约 | 历史 ADR（2026-09-29 冻结；主题口径部分被视觉规范取代） |
| [dock-refactor-final.md](dock-refactor-final.md) | 停靠系统重构最终架构与单一真源结论 | 历史（2026-09；主题部分已被视觉规范取代） |
| [frontend-port-inventory.md](frontend-port-inventory.md) | 前端 Rust/WASM 迁移盘点清单 | 历史快照（2026-12-09） |
| [plugin-architecture.md](plugin-architecture.md) | 插件化改造方案（v1 设计稿 + v2 落地说明） | 历史设计稿（现行见插件标准与清单） |
| [plugins.md](plugins.md) | 插件化开发指南 | 历史（旧版指南） |
| [ai-workbench-graphs.md](ai-workbench-graphs.md) | AI 工作台四看板图谱化 | 历史快照（2026-09-15，React 时代） |
| [multi-agent-memory-architecture.md](multi-agent-memory-architecture.md) | 多智能体分层记忆架构规格 | 历史设计规格（2026-09-13） |
| [skills-library.md](skills-library.md) | 集中式 Skills 库与智能体技能开关 | 历史（2026-09-13；TS 侧实现说明，React 前端为历史） |
| [web-workbench-split.md](web-workbench-split.md) | Web 工作台插件式拆分设计 | 历史设计稿（2026-09-29，已实施） |
| [web-workbench-split-contract.md](web-workbench-split-contract.md) | Web 工作台拆分最小可执行边界契约 | 历史设计稿（已实施，校验脚本仍引用） |
| [monetization-and-creative-tools.md](monetization-and-creative-tools.md) | 会员 / 创作工具落点与会员体系移除记录 | 历史（会员体系已于 2026-12-13 移除） |

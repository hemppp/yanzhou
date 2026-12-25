# 砚舟 · 文档索引

> 适用版本：1.5.0（2026-12）· 维护状态截至 2026-12-25
>
> 本页是 `docs/` 的总入口。状态说明：
>
> - **现行规范**：与当前代码和版本一致，可直接作为依据。
> - **设计稿**：方案或契约；是否已实施以文中状态与代码为准。
> - **历史快照（归档）**：React / Electron 时代或迁移期的记录，仅作参考，不作为现行口径。
>
> 用户向功能说明见 [功能详解](features-detailed.md)；安装与快速开始见 [根 README](../README.md)。

## 现行规范

| 文档 | 说明 | 状态 |
|---|---|---|
| [features-detailed.md](features-detailed.md) | 用户向功能详解：各模块用法、细节与限制 | 现行（适用 1.5.0） |
| [design/yanzhou-visual-identity.md](design/yanzhou-visual-identity.md) | 视觉身份规范：色板、布局与反模式 | 现行（唯一生效的视觉规范） |
| [design/chapter-volume-management-design.md](design/chapter-volume-management-design.md) | 卷 → 章两级章节管理设计 | 现行（已实施，2026-12-21） |
| [design/character-module-p0-contract.md](design/character-module-p0-contract.md) | 角色模块 P0 契约：关系语义、级联与出场章节 | 现行（契约，2026-12-22） |
| [design/character-module-p0-acceptance.md](design/character-module-p0-acceptance.md) | 角色模块 P0 验收标准与交互文案 | 现行（验收，2026-12-22） |
| [architecture/framework-tree.md](architecture/framework-tree.md) | 框架展示树（2026-12-24 按现行 Rust 栈重写） | 现行（手工维护） |
| [architecture/plugin-standard.md](architecture/plugin-standard.md) | 插件安装标准（`novel-plugin-standard/1.0`） | 现行规范 |
| [architecture/plugins-inventory.md](architecture/plugins-inventory.md) | 插件清单与模式归属 | 现行清单（数量口径 26 个） |
| [architecture/bun-runtime.md](architecture/bun-runtime.md) | Bun 运行时支持（目录分发） | 现行（已实现） |
| [architecture/rust-rewrite-batches.md](architecture/rust-rewrite-batches.md) | 后端 Rust 重写分批方案与批次状态 | 现行（决策与批次记录） |
| [architecture/frontend-rust-rewrite.md](architecture/frontend-rust-rewrite.md) | 前端 Rust/WASM（Leptos）重写主文档 | 现行（迁移主文档；批次状态以代码为准） |

## 设计稿

| 文档 | 说明 | 状态 |
|---|---|---|
| [design/fanqie-rust-module.md](design/fanqie-rust-module.md) | 番茄藏书 Rust 内置模块（`novel-fanqie` / `novel-fanqie-protocol`）：架构、路由契约、资源限制、迁移与许可证来源 | 已实施并通过 QA（2026-12-24；取代 TS 插件 `novel.tomatodl`，原插件已移出仓库） |
| [design/fanqie-rust-module-acceptance.md](design/fanqie-rust-module-acceptance.md) | 番茄藏书 Rust 内置模块验收与用户可见文案口径 | 设计稿（验收口径，2026-12-24） |
| [design/ghost-inline-continuation-design.md](design/ghost-inline-continuation-design.md) | Ghost 预判与内联续写设计 | 设计稿（Ghost 预判已实施；内联续写属 P1，当前版本未上线） |
| [architecture/frontend-editor-dock-bridge.md](architecture/frontend-editor-dock-bridge.md) | 前端富文本编辑器与停靠布局桥接设计 | 设计稿（已实施） |
| [architecture/ai-writing-architecture.md](architecture/ai-writing-architecture.md) | AI 写作框架完整架构设计 | 设计稿（实施状态见自动写作插件目录） |
| [architecture/ai-writing-multiagent-pipeline.md](architecture/ai-writing-multiagent-pipeline.md) | 多智能体协作写作流水线设计 | 设计稿（M1 已完成，2026-09-13） |
| [design/ui-tab-workspace-design.md](design/ui-tab-workspace-design.md) | VSCode 式分页工作区 + 气泡看板交互规格 | 设计稿（2026-09-13；React / TS 侧仍引用） |

## 历史快照（归档）

> 以下文档记录的是 React / Electron 时代或迁移期的结论，现行口径请以上面「现行规范」和
> [根 README](../README.md) 为准。

| 文档 | 说明 | 状态 |
|---|---|---|
| [architecture/backend-rust-rewrite-assessment.md](architecture/backend-rust-rewrite-assessment.md) | 后端 Rust 重写评估 | 历史评估（2026-12-09，结论已被后续决策推翻） |
| [architecture/bun-single-file-poc.md](architecture/bun-single-file-poc.md) | Bun 单文件 PoC 报告 | 历史快照（2026-12-09） |
| [architecture/desktop-package-size.md](architecture/desktop-package-size.md) | 桌面安装包体积评估 | 历史快照（2026-12-10 测量） |
| [architecture/desktop-packaging-adr.md](architecture/desktop-packaging-adr.md) | ADR-0008 桌面端打包契约 | 历史 ADR（2026-10-02 冻结，Electron 时代） |
| [architecture/dock-protocol-adr.md](architecture/dock-protocol-adr.md) | ADR-0007 DOCK 协议与 VS Code Dark Modern 主题契约 | 历史 ADR（2026-09-29 冻结；主题口径部分被视觉规范取代） |
| [architecture/dock-refactor-final.md](architecture/dock-refactor-final.md) | 停靠系统重构最终架构与单一真源结论 | 历史（2026-09；主题部分已被视觉规范取代） |
| [architecture/frontend-port-inventory.md](architecture/frontend-port-inventory.md) | 前端 Rust/WASM 迁移盘点清单 | 历史快照（2026-12-09） |
| [architecture/plugin-architecture.md](architecture/plugin-architecture.md) | 插件化改造方案（v1 设计稿 + v2 落地说明） | 历史设计稿（现行见插件标准与清单） |
| [architecture/plugins.md](architecture/plugins.md) | 插件化开发指南 | 历史（旧版指南） |
| [architecture/ai-workbench-graphs.md](architecture/ai-workbench-graphs.md) | AI 工作台四看板图谱化 | 历史快照（2026-09-15，React 时代） |
| [architecture/multi-agent-memory-architecture.md](architecture/multi-agent-memory-architecture.md) | 多智能体分层记忆架构规格 | 历史设计规格（2026-09-13） |
| [architecture/skills-library.md](architecture/skills-library.md) | 集中式 Skills 库与智能体技能开关 | 历史（2026-09-13；TS 侧实现说明，React 前端为历史） |
| [architecture/web-workbench-split.md](architecture/web-workbench-split.md) | Web 工作台插件式拆分设计 | 历史设计稿（2026-09-29，已实施） |
| [architecture/web-workbench-split-contract.md](architecture/web-workbench-split-contract.md) | Web 工作台拆分最小可执行边界契约 | 历史设计稿（已实施，校验脚本仍引用） |
| [architecture/monetization-and-creative-tools.md](architecture/monetization-and-creative-tools.md) | 会员 / 创作工具落点与会员体系移除记录 | 历史（会员体系已于 2026-12-13 移除） |
| [design/fanqie-downloader-plugin.md](design/fanqie-downloader-plugin.md) | 番茄藏书插件（`novel.tomatodl`）设计：边界、安全、限流与版权 | 历史（TS 插件 v1.4，已被 [fanqie-rust-module.md](design/fanqie-rust-module.md) 取代，2026-12-24） |
| [design/ui-remodel-t6-adversarial-review.md](design/ui-remodel-t6-adversarial-review.md) | React 外壳改造对抗式 UI 评审 | 历史评审报告（2026-09） |

## 媒体

| 文档 | 说明 | 状态 |
|---|---|---|
| [media/README.md](media/README.md) | 宣传片版本索引与媒体资料入口 | 现行索引（v4 为最新主推） |
| [media/yanzhou-promo-v4-script.md](media/yanzhou-promo-v4-script.md) | 宣传片 v4 文案（1.4.8 实机 · 系统文台账篇） | 现行（最新主推） |
| [media/yanzhou-promo-v3-script.md](media/yanzhou-promo-v3-script.md) | 宣传片 v3 文案（1.4.6 实机 · 聚光灯） | 历史版本 |
| [media/yanzhou-promo-v2-script.md](media/yanzhou-promo-v2-script.md) | 宣传片 v2 文案（实机界面版） | 历史版本 |
| [media/yanzhou-promo-script.md](media/yanzhou-promo-script.md) | 宣传片 v1 文案（纯 SVG 动画版） | 历史版本 |
| [media/douyin-publish.md](media/douyin-publish.md) | 抖音发布文案 | 历史活动文案（2026-12「VibeCoding大赏」；现行发布口径见文首说明） |

## 技能

| 文档 | 说明 | 状态 |
|---|---|---|
| [skills/README.md](skills/README.md) | 技能资产目录说明与登记 | 现行索引 |
| [skills/de-ai-flavor.md](skills/de-ai-flavor.md) | 「去 AI 味」技能提示词 | 现行资产（技能提示词，非普通文档） |

## 各目录索引

- [架构文档索引](architecture/README.md)
- [设计文档索引](design/README.md)
- [媒体文档索引](media/README.md)
- [技能资产索引](skills/README.md)

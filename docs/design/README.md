# 设计文档索引

> 返回 [文档总索引](../README.md) · 适用版本：1.5.3（2026-12）
>
> 状态说明：**现行** 与当前代码和版本一致；**设计稿** 是否已实施以文中状态与代码为准；
> **历史** 为 React / Electron 时代或早期评审记录，仅作参考。

## 现行

| 文档 | 说明 | 状态 |
|---|---|---|
| [yanzhou-visual-identity.md](yanzhou-visual-identity.md) | 视觉身份规范：色板、布局与反模式 | 现行（唯一生效的视觉规范） |
| [chapter-volume-management-design.md](chapter-volume-management-design.md) | 卷 → 章两级章节管理设计 | 现行（已实施，2026-12-21） |
| [character-module-p0-contract.md](character-module-p0-contract.md) | 角色模块 P0 契约：关系语义、级联与出场章节 | 现行（契约，2026-12-22） |
| [character-module-p0-acceptance.md](character-module-p0-acceptance.md) | 角色模块 P0 验收标准与交互文案 | 现行（验收，2026-12-22） |
| [chapter-deletion-impact-contract.md](chapter-deletion-impact-contract.md) | 章节删除影响契约：全量章节引用清单、Impact 结构、软删/硬删/还原边界、章节引用 ID 化迁移 | 现行（已实施，2026-12-26） |
| [chapter-deletion-acceptance.md](chapter-deletion-acceptance.md) | 章节删除影响与引用改 ID 验收矩阵、文案与测试口径 | 现行（验收，2026-12-26） |

## 设计稿

| 文档 | 说明 | 状态 |
|---|---|---|
| [fanqie-rust-module.md](fanqie-rust-module.md) | 番茄藏书 Rust 内置模块（`novel-fanqie` / `novel-fanqie-protocol`）：架构、路由契约、资源限制、迁移与许可证来源 | 已实施并通过 QA（2026-12-24；取代 TS 插件 `novel.tomatodl`，原插件已移出仓库） |
| [fanqie-rust-module-acceptance.md](fanqie-rust-module-acceptance.md) | 番茄藏书 Rust 内置模块验收与用户可见文案口径 | 设计稿（验收口径，2026-12-24） |
| [relation-graph-optimization-contract.md](relation-graph-optimization-contract.md) | 关系图谱三视图契约（角色关系 / 物品流转 / 地点关联）：数据映射、边与方向口径、确定性布局、视觉与交互、验收矩阵 | 已实施并通过 QA（2026-12-26；A1–A15 15/15、76/76 断言） |
| [ghost-inline-continuation-design.md](ghost-inline-continuation-design.md) | Ghost 预判与内联续写设计 | 设计稿（Ghost 预判已实施；内联续写属 P1，当前版本未上线） |
| [ui-tab-workspace-design.md](ui-tab-workspace-design.md) | VSCode 式分页工作区 + 气泡看板交互规格 | 设计稿（2026-09-13；React / TS 侧仍引用） |

## 历史

| 文档 | 说明 | 状态 |
|---|---|---|
| [fanqie-downloader-plugin.md](fanqie-downloader-plugin.md) | 番茄藏书插件（`novel.tomatodl`）设计：边界、安全、限流与版权 | 历史（TS 插件 v1.4，已被 [fanqie-rust-module.md](fanqie-rust-module.md) 取代，2026-12-24） |
| [ui-remodel-t6-adversarial-review.md](ui-remodel-t6-adversarial-review.md) | React 外壳改造对抗式 UI 评审 | 历史评审报告（2026-09） |

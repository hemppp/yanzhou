# 砚舟前端（旧 React 实现 · 历史/参考）

> **状态：历史/参考实现。** 当前主前端为 `apps/web-rs`（Leptos / WASM），当前桌面发布壳为 `apps/desktop-tauri`（Tauri 2）。本目录不再作为默认前端发布。

- 当前前端：`apps/web-rs`（构建与运行见 [`apps/web-rs/README.md`](../web-rs/README.md)）。
- 保留原因：`apps/web-rs/build.mjs` 仍会从 `apps/web/dist` 复用部分样式与字体；旧端到端脚本（`scripts/verify/verify-ui-e2e.mjs`）也仍针对本目录。
- 新克隆如需构建当前前端，请先按根 [`README.md`](../../README.md) 的快速开始执行 `pnpm --filter @novel/web build`，再构建 `apps/web-rs`。

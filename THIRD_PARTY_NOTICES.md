# Third-Party Notices

本仓库包含以下第三方作品或由其派生的部分。完整许可文本随对应目录分发。

## 番茄请求签名（Apache-2.0 派生的 Rust 移植）

`apps/server-rs/crates/fanqie-protocol/src/signer.rs` 与
`signer_consts.rs` 是 Apache-2.0 项目 `ohbit/fanqie-dl`（其自身注明上游为
`Daniel4871695/-`）的 Rust 移植。移植保持可观察的签名协议不变，改变了实现
语言与 API 形状。

- 上游：<https://github.com/ohbit/fanqie-dl>
- 相关署名：<https://github.com/Daniel4871695/->
- 许可：Apache License 2.0
- 本仓库内的许可与声明：
  `apps/server-rs/crates/fanqie-protocol/LICENSE-APACHE-2.0`、
  `apps/server-rs/crates/fanqie-protocol/NOTICE`、
  `apps/server-rs/crates/fanqie-protocol/THIRD_PARTY_NOTICES.md`

本项目不包含该上游的 Python 源文件；仅保留协议常量、算法形状与署名。

## 番茄字体映射（生成数据）

`apps/server-rs/crates/fanqie-protocol/src/font_map.rs` 由官方番茄
`awesome-font` WOFF2 通过离线字形比对生成，不含任何第三方手工映射表。

- 字体 URL 与 SHA-256、参考字体信息、生成器与复现命令：
  `apps/server-rs/crates/fanqie-protocol/fonts/README.md`
- 生成器：`apps/server-rs/crates/fanqie-protocol/tools/gen_font_map.mjs`（`N=48`）
- 生成物：362 项，`src/font_map.rs` SHA-256
  `a8643faea7e20df832d4922af56a6d0855bede36351beac39a8ac4f375094481`

参考字体（Source Han Sans CN、可选的 Noto Sans SC）不随本仓库分发，分别
受 SIL Open Font License 1.1 约束。

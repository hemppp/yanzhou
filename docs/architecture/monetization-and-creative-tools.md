# 会员 / 创作工具（2026-12-10）

> **状态：功能交付记录（2026-12-10）；§2 为历史记录（2026-12-13 移除）。** 现行用户向功能说明见 [`docs/features-detailed.md`](../features-detailed.md)。
>
> **2026-12-13 更新：会员体系已整体移除。** 不再有离线激活码、`/api/license*`
> 接口与每日免费额度；AI / 联网搜索 / Ghost 预判均不限次，仅保留分钟级限流
> （AI 20 次/分、ghost 40 次/分）。本文档 §2 保留为历史记录，其余创作工具
> 功能不受影响。
>
> 覆盖一次交付的 11 项功能，全部落在 **Rust 栈**（`apps/server-rs` + `apps/web-rs`）。
> React 版（`apps/web` / `apps/plugins`）未改动 —— 它属于历史/回退实现（Electron 打包壳为历史/回退，当前默认发布壳为 Tauri 2）；
> 注意其设置页的会员分区会因接口移除而失效。

## 1. 功能清单与落点

| 功能 | 后端 | 前端 |
|---|---|---|
| 风格蒸馏 | `POST /api/ai/analyze-style`（复用） | 创作助手 →「风格蒸馏」页签 |
| 小说拆解 | `POST /api/ai/chat-stream`（复用） | AI 对话 →「拆书」选择器 |
| 脑洞（书名/爽点/开篇） | `POST /api/ai/inspiration` | 创作助手 →「脑洞」 |
| 简介生成 | `POST /api/ai/synopsis` | 创作助手 →「简介」 |
| 扫榜（晋江/番茄/七猫/起点） | `GET /api/ai/bookscan/{sources,rankings}` | 「扫榜」面板 |
| 抽卡（N 路候选） | `POST /api/ai/draw` | 创作助手 →「抽卡」 |
| 联网搜索 | `POST /api/search`（复用） | 「联网搜索」面板 |
| 自定义提示音 | —（纯前端） | 设置 → 外观 → 完成提示音 |
| 自定义背景 | —（纯前端） | 设置 → 外观 → 背景图 |
| Skill 上传 / 下载 | `POST /api/ai/skill-library/upload`、`GET /api/ai/skill-library/{id}/export` | 技能库 →「↑ 上传」/「↓」 |
| ~~会员不限次~~（2026-12-13 移除） | ~~`/api/license*` + 每日额度~~ | ~~设置 → 会员~~ |

## 2. 会员与每日额度（已移除）

**2026-12-13 按用户要求整体移除**，当前口径：

- 不再有会员 / 激活码 / `/api/license*` / 每日额度；`novel_db::license` 与
  `novel_db::quota` 模块、`scripts/issue-license.mjs`（已删除）一并移除。
- AI（`/api/ai/*` 业务端点）、联网搜索、Ghost 预判全部**不限次**。
- 只保留**分钟级限流**（AI 20 次/分、ghost 40 次/分、搜索 10 次/分），
  用于防误触与滥用，不再有 403 `DAILY_QUOTA_EXCEEDED`。
- 设置页不再有「会员」分区；主库 `plugin_kv` 里旧的 `novel.license` /
  `novel.quota` 行即使残留也不会被读取。

历史实现（离线 HMAC 激活码 `YZ1.*`、每日 50/20/100、会员豁免全部限流）
已不在代码中，如需恢复可参考本次变更前的提交/备份。

## 3. 扫榜

Rust 侧直接实现（不依赖 Bun sidecar），四个书源：

| 书源 | 入口 | 备注 |
|---|---|---|
| 晋江 | `jjwxc.net/topten.php`（GBK） | 全站积分榜 / VIP 强推榜 |
| 番茄 | `fanqienovel.com/rank*` | 防爬字体把常用字映射到私用区，按官方 WOFF2 生成的字体映射解密还原（`apps/server-rs/crates/fanqie-protocol/src/font_map.rs`，362 条映射，扫榜 / 拆书共用） |
| 七猫 | `qimao.com/paihang/*` | ⚠ 其 istio 网关把两个响应头拼在一行，严格 HTTP 客户端（reqwest）会拒绝整条响应；抓取失败给可读提示，不隐藏书源 |
| 起点 | `m.qidian.com/rank/*` | 桌面站对非浏览器 UA 返回 JS 探针页；移动站是 SSR，可直接解析（不含作者） |

- 30 分钟进程内缓存；抓取失败返回过期缓存并标 `stale`。
- SSRF 白名单：只允许 http/https + 代码内声明的 host。
- 收藏 = 建一条参考书（`source` 记详情页 URL），拆书在 AI 对话里发起。

## 4. 创作助手（脑洞 / 简介 / 抽卡 / 风格蒸馏）

- **抽卡**是 N 次**独立**补全（不是一次请求 N 个候选）：温度与随机性叠加，
  才能得到真正不同的写法。单路失败不影响其它路；整体 120 秒超时。
- **脑洞 / 简介**：模型输出不是合法 JSON 时**降级**（`degraded: true` + `raw`），
  前端把原文展示出来，而不是 500。
- **写回**永远是用户点选：候选不会自动落库；抽卡/脑洞写入当前活动编辑器的光标处
  （纯文本按空行切段转 `<p>`），简介写入项目 `description`。
- **风格蒸馏**存 localStorage `novelmuse:styleProfile`；AI 不可用时本地启发式兜底并标注。

## 5. 提示音与背景

- 背景：`novelmuse:wallpaper` = `{image: dataURL, blur, dim, enabled}`，
  渲染为 `#nm-wallpaper` 固定层（`z-index:-1`），html/body 本就透明。
- 提示音：`novelmuse:sound` = `{src: dataURL, enabled}`；空 `src` 用 Web Audio
  合成双音（C5 → E♭5），AI 对话流正常结束时播放（停止 / 失败不响）。

## 6. 验证

- `cargo test --workspace`：全部通过（书源解析等；license / 额度测试已随模块移除）。
- `node scripts/verify/verify-web-rs.mjs`：断言 `/api/license` 已返回 404，书源可用。
- `node scripts/verify/verify-api-parity.mjs`：111 PASS / 0 DIFF（新端点在 Rust 侧独有，不参与对拍）。
- 浏览器实测：创作助手四页签、背景层、提示音试听、扫榜面板均可用；设置页无会员分区。

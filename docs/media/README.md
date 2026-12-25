# 宣传片与媒体资料

> 版本索引：**v4 为当前最新 / 主推**；v1–v3 为历史版本，保留文案与字幕供参考。
> 成片与音频产物位于本机 `release/promo/`（该目录不入库）。

## 版本索引

| 版本 | 状态 | 对应版本 / 风格 | 文案 |
|---|---|---|---|
| v4 | **当前最新 / 主推** | 1.4.8 实机 · 系统文台账篇 · 赛博 HUD | [`yanzhou-promo-v4-script.md`](yanzhou-promo-v4-script.md) |
| v3 | 历史版本 | 1.4.6 实机 · 聚光灯聚焦 · 曼波配音 | [`yanzhou-promo-v3-script.md`](yanzhou-promo-v3-script.md) |
| v2 | 历史版本 | 实机界面版 · Edge TTS 云希 | [`yanzhou-promo-v2-script.md`](yanzhou-promo-v2-script.md) |
| v1 | 历史版本 | 纯 SVG 动画（27 秒预告 + 约 109 秒全功能） | [`yanzhou-promo-script.md`](yanzhou-promo-script.md) |
| 抖音发布文案 | 历史活动文案 | 2026-12「VibeCoding大赏」活动 | [`douyin-publish.md`](douyin-publish.md) |

---

## v4 · 1.4.8 实机 · 系统文台账篇（当前最新 / 主推）

| 项 | 值 |
|---|---|
| 成片 | `release/promo/yanzhou-promo-v4-final.mp4`（1920×1080 / 30fps / 89.2 秒 / H.264 + AAC / 中文软字幕） |
| 旁白 | Edge TTS `zh-CN-YunyangNeural`（云扬）· +16% 语速 · `afftdn` 降噪 |
| 配乐 | 脚本原创合成（96 BPM 电子脉冲 / HUD 风），人声侧链闪避 |
| 字幕 | `release/promo/v4/yanzhou-promo-v4.srt` |
| 文案 | [`yanzhou-promo-v4-script.md`](yanzhou-promo-v4-script.md)（含与 v3 的区别、镜头与数据说明） |

## v3 · 1.4.6 实机 · 聚光灯聚焦（历史版本）

| 项 | 值 |
|---|---|
| 成片 | `release/promo/yanzhou-promo-v3-final.mp4`（1920×1080 / 30fps / 88.6 秒 / H.264 + AAC / 中文软字幕） |
| 旁白 | 本地 MamboTTS（GPT-SoVITS v5 · 曼波音色）· 1.2x 语速 |
| 配乐 | 脚本原创合成（72 BPM，无版权素材） |
| 字幕 | `release/promo/v3/yanzhou-promo-v3.srt` |
| 文案 | [`yanzhou-promo-v3-script.md`](yanzhou-promo-v3-script.md) |

## v2 · 实机界面版（历史版本）

| 文件 | 说明 |
|---|---|
| [`yanzhou-promo-v2-script.md`](yanzhou-promo-v2-script.md) | v2 文案：分镜旁白、发布文案、重新生成步骤 |
| `yanzhou-promo-v2.srt` | 23 条中文字幕，与成片时间轴对齐 |

成片在 `release/promo/yanzhou-promo-v2-final.mp4`（1920×1080 / 30fps / 91.6s /
H.264 + AAC / 中文软字幕）；无声版、合成页 `yanzhou-promo-v2.html`、2x 实机截图、
原创配乐与混音在 `release/promo/v2/`。生成脚本见 `scripts/media/` 下的
`generate-promo-v2.mjs`、`promo-v2-engine.mjs`、`record-promo-v2.mjs`、
`generate-promo-music-v2.mjs`、`build-promo-v2-audio.mjs`、`encode-promo-v2.mjs`。

## v1 · 纯 SVG 动画版（历史版本）

砚舟的 27 秒水墨宣传片，全部由代码生成，纯 SVG + SMIL，无外部图片、字体或脚本依赖。
全功能版约 109 秒，逐个模块介绍到具体功能；功能口径以当时的版本为准，最新功能见
[`../features-detailed.md`](../features-detailed.md)。

| 文件 | 说明 |
|---|---|
| `yanzhou-promo.svg` | 27 秒预告版，独立动画，1920×1080 |
| `yanzhou-promo.html` | 预告版播放器（内联同一份 SVG，可暂停 / 重播） |
| `yanzhou-promo-detailed.svg` | **全功能版（约 109 秒）**：逐个模块介绍到具体功能 |
| `yanzhou-promo-detailed.html` | 全功能版播放器 |
| `yanzhou-promo-record.html` | 录制用全屏页（SVG 铺满视口，无控制条） |
| [`yanzhou-promo-script.md`](yanzhou-promo-script.md) | 视频文案：分镜旁白、30s / 15s 短版、发布文案 |
| `yanzhou-promo.srt` | 26 条逐句字幕，时间轴与视频对齐 |

> 全功能版带持续动效：背景墨点漂浮、功能卡片轻微悬浮、图标呼吸、界面窗口轻浮动、
> 以及底部的播放进度线；场景切换保持淡入淡出。

### v1 导出 MP4

```bash
node scripts/media/make-record-page.mjs      # 生成录制页
node scripts/media/record-promo-cdp.mjs 104  # 无头 Chromium + CDP 逐帧录制
node scripts/media/encode-promo-mp4.mjs      # ffmpeg 编码 → release/promo/*.mp4
```

录制依赖本机 Chromium（默认 CentBrowser，可用 `PROMO_CHROME` 覆盖）与 ffmpeg
（默认 `F:/ruanjian/ffmpeg/*/bin/ffmpeg.exe`，可用 `FFMPEG` 覆盖）。

旁白版：`release/promo/yanzhou-promo-detailed-voice.mp4`
（Edge TTS · `zh-CN-YunxiNeural`，AAC 48 kHz 立体声，含中文软字幕；
文案见 `yanzhou-promo-script.md`，字幕见 `yanzhou-promo.srt`）。

成片（旁白 + 背景音乐）：`release/promo/yanzhou-promo-detailed-final.mp4`。
背景音乐为脚本原创合成（D/A drone + Dm–B♭–F–C 铺底 + 五声音阶拨弦 + 轻混响）：
`node scripts/media/generate-promo-music.mjs` → `release/promo/yanzhou-promo-music.wav`。

### v1 分镜

| 时间 | 场景 |
|---|---|
| 0–4s | 题字「砚舟 / 以笔为舟 · 思绪如雨处」 |
| 4–10s | 编辑器：章节、正文、预判、专注模式 |
| 10–14s | 资料与设定：人物 / 地点 / 伏笔 / 大纲 + 关系图 |
| 14–19s | AI 对话：提问、回复、续写建议 |
| 19–24s | 插件与导出：插件面板、整书按章导出 |
| 24–27s+ | 片尾：印章、品牌、本地优先与 GitHub |

片尾**常驻**（不淡出）；需要重播用播放器里的「重播」，或刷新页面。

### v1 重新生成

```bash
node scripts/media/generate-promo-svg.mjs
```

输出到本目录。生成器在 `scripts/media/generate-promo-svg.mjs`，配色、时间轴与文案都在文件顶部常量里。

---

## 抖音发布文案

[`douyin-publish.md`](douyin-publish.md) 是 2026-12「VibeCoding大赏」活动的历史文案，仅作归档参考。
当前发布口径以用户要求为准：**标题不加活动前缀；简介用单行（换行会变成 `*`）**。

## 预览

任意静态服务器即可，例如：

```bash
# 本仓库：先构建 web-rs，再把两份文件放进 dist，由 Rust server 托管
pnpm --filter @novel/web build   # 新克隆需先构建旧前端样式/字体
node apps/web-rs/build.mjs
cp docs/media/yanzhou-promo.* apps/web-rs/dist/
pnpm dev:server:rust   # 打开 http://127.0.0.1:3774/yanzhou-promo.html
```

需要在社交平台发视频时，可对播放器直接录屏；或后续接 ffmpeg / 浏览器录制脚本导出 MP4。

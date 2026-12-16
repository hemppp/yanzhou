# 宣传片

## v2 · 实机界面版（当前主推）

| 文件 | 说明 |
|---|---|
| `yanzhou-promo-v2-script.md` | v2 文案：分镜旁白、发布文案、重新生成步骤 |
| `yanzhou-promo-v2.srt` | 23 条中文字幕，与成片时间轴对齐 |

成片在 `release/promo/yanzhou-promo-v2-final.mp4`（1920×1080 / 30fps / 91.6s /
H.264 + AAC / 中文软字幕）；无声版、合成页 `yanzhou-promo-v2.html`、2x 实机截图、
原创配乐与混音在 `release/promo/v2/`。生成脚本见 `scripts/media/` 下的
`generate-promo-v2.mjs`、`promo-v2-engine.mjs`、`record-promo-v2.mjs`、
`generate-promo-music-v2.mjs`、`build-promo-v2-audio.mjs`、`encode-promo-v2.mjs`。

---

## v1 · 纯 SVG 动画版

砚舟的 27 秒水墨宣传片，全部由代码生成，纯 SVG + SMIL，无外部图片、字体或脚本依赖。

| 文件 | 说明 |
|---|---|
| `yanzhou-promo.svg` | 27 秒预告版，独立动画，1920×1080 |
| `yanzhou-promo.html` | 预告版播放器（内联同一份 SVG，可暂停 / 重播） |
| `yanzhou-promo-detailed.svg` | **全功能版（约 109 秒）**：逐个模块介绍到具体功能 |
| `yanzhou-promo-detailed.html` | 全功能版播放器 |
| `yanzhou-promo-record.html` | 录制用全屏页（SVG 铺满视口，无控制条） |
| `yanzhou-promo-script.md` | 视频文案：分镜旁白、30s / 15s 短版、发布文案 |
| `yanzhou-promo.srt` | 26 条逐句字幕，时间轴与视频对齐 |

全功能版的文字细则见 [`../features-detailed.md`](../features-detailed.md)（每个功能的用法与细节）。

> 全功能版带持续动效：背景墨点漂浮、功能卡片轻微悬浮、图标呼吸、界面窗口轻浮动、
> 以及底部的播放进度线；场景切换保持淡入淡出。

## 导出 MP4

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

## 分镜

| 时间 | 场景 |
|---|---|
| 0–4s | 题字「砚舟 / 以笔为舟 · 思绪如雨处」 |
| 4–10s | 编辑器：章节、正文、预判、专注模式 |
| 10–14s | 资料与设定：人物 / 地点 / 伏笔 / 大纲 + 关系图 |
| 14–19s | AI 对话：提问、回复、续写建议 |
| 19–24s | 插件与导出：26 个插件、整书按章导出 |
| 24–27s+ | 片尾：印章、品牌、本地优先与 GitHub |

片尾**常驻**（不淡出）；需要重播用播放器里的「重播」，或刷新页面。

## 重新生成

```bash
node scripts/media/generate-promo-svg.mjs
```

输出到本目录。生成器在 `scripts/media/generate-promo-svg.mjs`，配色、时间轴与文案都在文件顶部常量里。

## 预览

任意静态服务器即可，例如：

```bash
# 本仓库：先构建 web-rs，再把两份文件放进 dist，由 Rust server 托管
node apps/web-rs/build.mjs
cp docs/media/yanzhou-promo.* apps/web-rs/dist/
pnpm dev:server:rust   # 打开 http://127.0.0.1:3774/yanzhou-promo.html
```

需要在社交平台发视频时，可对播放器直接录屏；或后续接 ffmpeg / 浏览器录制脚本导出 MP4。

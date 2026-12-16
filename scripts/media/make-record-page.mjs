#!/usr/bin/env node
/**
 * 生成「录制用」全屏页面：SVG 铺满 1920×1080 视口，无控制条、无留白。
 * 供 record-promo-cdp.mjs 在无头浏览器里逐帧录制。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const MEDIA = path.join(ROOT, 'docs', 'media');

const svg = fs
  .readFileSync(path.join(MEDIA, 'yanzhou-promo-detailed.svg'), 'utf8')
  .replace('style="max-width:100vw;height:auto;display:block"', 'style="display:block"');

const html = `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<title>砚舟 · 录制用</title>
<style>
  html, body { margin: 0; padding: 0; width: 100%; height: 100%; background: #F3F1EA; overflow: hidden; }
  svg { display: block; width: 100vw; height: 100vh; }
</style>
</head>
<body>
${svg}
<script>
  const svg = document.querySelector('svg');
  window.__promo = {
    seek(t) { svg.pauseAnimations(); svg.setCurrentTime(t); },
    play() { svg.unpauseAnimations(); },
    pause() { svg.pauseAnimations(); },
    time() { return svg.getCurrentTime(); },
  };
</script>
</body>
</html>`;

const out = path.join(MEDIA, 'yanzhou-promo-record.html');
fs.writeFileSync(out, html, 'utf8');
console.log(`[record-page] ${path.relative(ROOT, out)} (${(Buffer.byteLength(html) / 1024).toFixed(1)} KB)`);

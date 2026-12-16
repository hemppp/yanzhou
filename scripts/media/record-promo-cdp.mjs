#!/usr/bin/env node
/**
 * 用无头 Chromium（CDP Page.startScreencast）录制宣传片帧。
 *
 * 前置：
 *   - 静态服务已托管 docs/media（本仓库用 web-rs server: http://127.0.0.1:3834）
 *   - 已运行 `node scripts/media/make-record-page.mjs`
 *
 * 用法：
 *   node scripts/media/record-promo-cdp.mjs [durationSec]
 *
 * 产物：
 *   .tmp/promo-record/frames/frame_000001.jpg ...
 *   .tmp/promo-record/frames.json   （每帧的时间戳，供 ffmpeg 变帧率编码）
 */

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, '.tmp', 'promo-record');
const FRAME_DIR = path.join(OUT_DIR, 'frames');
const DURATION = Number(process.argv[2] || 104) + 0.6;
const PORT = 9333;
const CHROME = process.env.PROMO_CHROME || 'F:/ruanjian/CentBrowser/Application/chrome.exe';
const PAGE_URL = 'http://127.0.0.1:3834/yanzhou-promo-record.html?rec=1';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForCdp(timeoutMs = 20000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/list`);
      if (res.ok) {
        const list = await res.json();
        const page = list.find((t) => t.type === 'page' && t.url.includes('yanzhou-promo-record'));
        if (page && page.webSocketDebuggerUrl) return page;
      }
    } catch {}
    await sleep(250);
  }
  throw new Error('CDP 未就绪（超时）');
}

class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url);
    this.nextId = 0;
    this.pending = new Map();
    this.handlers = new Map();
  }
  ready() {
    return new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = (e) => reject(new Error(`WebSocket 失败：${e.message || e}`));
      this.ws.onmessage = (ev) => {
        const msg = JSON.parse(ev.data);
        if (msg.id && this.pending.has(msg.id)) {
          const { resolve, reject } = this.pending.get(msg.id);
          this.pending.delete(msg.id);
          if (msg.error) reject(new Error(`${msg.error.message}（${msg.error.code}）`));
          else resolve(msg.result);
          return;
        }
        if (msg.method) {
          const handler = this.handlers.get(msg.method);
          if (handler) handler(msg.params);
        }
      };
    });
  }
  send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = ++this.nextId;
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  on(method, handler) {
    this.handlers.set(method, handler);
  }
  close() {
    try { this.ws.close(); } catch {}
  }
}

async function main() {
  fs.rmSync(OUT_DIR, { recursive: true, force: true });
  fs.mkdirSync(FRAME_DIR, { recursive: true });

  const profile = path.join(os.tmpdir(), `promo-chrome-${Date.now()}`);
  const args = [
    '--headless',
    `--remote-debugging-port=${PORT}`,
    `--user-data-dir=${profile}`,
    '--window-size=1920,1080',
    '--force-device-scale-factor=1',
    '--hide-scrollbars',
    '--mute-audio',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-background-timer-throttling',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows',
    '--no-sandbox',
    PAGE_URL,
  ];
  console.log('[record] 启动无头浏览器…');
  const child = spawn(CHROME, args, { stdio: 'ignore' });
  child.on('exit', (code) => console.log(`[record] 浏览器退出 code=${code}`));

  let cdp;
  try {
    const target = await waitForCdp();
    cdp = new Cdp(target.webSocketDebuggerUrl);
    await cdp.ready();
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: 1920,
      height: 1080,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await cdp.send('Runtime.evaluate', {
      expression: 'window.__promo ? (window.__promo.pause(), window.__promo.seek(0), true) : false',
      returnByValue: true,
    });
    await sleep(500);

    const frames = [];
    let firstTs = null;
    let lastTs = 0;
    let lastFrameAt = Date.now();

    cdp.on('Page.screencastFrame', async (params) => {
      const { data, metadata, sessionId } = params;
      if (!data) return;
      if (firstTs === null) firstTs = metadata.timestamp;
      const rel = Math.max(0, metadata.timestamp - firstTs);
      const index = frames.length + 1;
      const file = `frame_${String(index).padStart(6, '0')}.jpg`;
      fs.writeFileSync(path.join(FRAME_DIR, file), Buffer.from(data, 'base64'));
      frames.push({ file, t: rel });
      lastTs = rel;
      lastFrameAt = Date.now();
      try { await cdp.send('Page.screencastFrameAck', { sessionId }); } catch {}
      if (index % 150 === 0) console.log(`[record] ${index} 帧 · ${rel.toFixed(1)}s`);
    });

    await cdp.send('Page.startScreencast', {
      format: 'jpeg',
      quality: 95,
      maxWidth: 1920,
      maxHeight: 1080,
      everyNthFrame: 1,
    });
    console.log(`[record] 开始录制 ${DURATION.toFixed(1)}s…`);
    await cdp.send('Runtime.evaluate', { expression: 'window.__promo && window.__promo.play()' });

    const start = Date.now();
    while ((Date.now() - start) / 1000 < DURATION) {
      await sleep(250);
    }

    await cdp.send('Page.stopScreencast').catch(() => {});
    const lastGap = (Date.now() - lastFrameAt) / 1000;
    console.log(`[record] 结束：${frames.length} 帧，视频时长约 ${lastTs.toFixed(2)}s，末帧延迟 ${lastGap.toFixed(2)}s`);

    if (frames.length < 30) throw new Error(`帧数过少（${frames.length}），录制失败`);

    // 归一化：时间戳单调递增，最小间隔 1/120s
    let prev = 0;
    for (const f of frames) {
      if (f.t <= prev) f.t = prev + 1 / 120;
      prev = f.t;
    }
    fs.writeFileSync(path.join(OUT_DIR, 'frames.json'), JSON.stringify({ frames }, null, 0));
    console.log(`[record] 帧目录：${path.relative(ROOT, FRAME_DIR)}`);
  } finally {
    try { cdp?.close(); } catch {}
    try { child.kill(); } catch {}
    await sleep(800);
    try {
      fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch {}
  }
}

main().catch((err) => {
  console.error('[record] FAIL:', err.message);
  process.exitCode = 1;
});

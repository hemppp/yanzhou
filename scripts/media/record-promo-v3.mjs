#!/usr/bin/env node
/**
 * 逐帧录制 v3 宣传片：无头 Chromium 加载合成页，按 30fps 精确 seek(t) 并截 JPEG 帧。
 *
 * 用法：
 *   node scripts/media/record-promo-v3.mjs               # 全片（默认 30fps）
 *   node scripts/media/record-promo-v3.mjs --from=0 --to=5   # 只录一段（调试）
 * 产物：
 *   .tmp/promo-v3/frames/f_000000.jpg ...
 */
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const PAGE = 'file:///G:/zhouyan/release/promo/v3/yanzhou-promo-v3.html';
const OUT_DIR = path.join(ROOT, '.tmp', 'promo-v3', 'frames');
const PORT = 9342;
const FPS = 30;
const CHROME = process.env.PROMO_CHROME || 'F:/ruanjian/CentBrowser/Application/chrome.exe';

const args = Object.fromEntries(process.argv.slice(2).map((a) => { const [k, v] = a.replace(/^--/, '').split('='); return [k, v]; }));
const FROM = args.from != null ? Number(args.from) : 0;
const TO = args.to != null ? Number(args.to) : null;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForCdp(timeoutMs = 25000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/list`);
      if (res.ok) {
        const list = await res.json();
        const page = list.find((t) => t.type === 'page' && (t.url.includes('yanzhou-promo-v3') || t.url === 'about:blank'));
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
  close() { try { this.ws.close(); } catch {} }
}

async function main() {
  if (FROM === 0 || args.clean) fs.rmSync(OUT_DIR, { recursive: true, force: true });
  fs.mkdirSync(OUT_DIR, { recursive: true });

  const profile = path.join(os.tmpdir(), `promo-v3-chrome-${Date.now()}`);
  const chromeArgs = [
    '--headless',
    `--remote-debugging-port=${PORT}`,
    `--user-data-dir=${profile}`,
    '--window-size=1920,1080',
    '--force-device-scale-factor=1',
    '--hide-scrollbars',
    '--allow-file-access-from-files',
    '--mute-audio',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-background-timer-throttling',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows',
    '--no-sandbox',
    PAGE,
  ];
  console.log('[record-v3] 启动无头浏览器…');
  const child = spawn(CHROME, chromeArgs, { stdio: 'ignore' });

  let cdp;
  try {
    const target = await waitForCdp();
    cdp = new Cdp(target.webSocketDebuggerUrl);
    await cdp.ready();
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Emulation.setDeviceMetricsOverride', { width: 1920, height: 1080, deviceScaleFactor: 1, mobile: false });
    await cdp.send('Page.navigate', { url: PAGE });
    await sleep(800);

    const ev = async (expression) => (await cdp.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true })).result?.value;
    for (let i = 0; i < 80; i += 1) {
      const ok = await ev('!!window.__promoReady');
      if (ok) break;
      await sleep(200);
    }
    // 等字体与全部截图解码完成
    for (let i = 0; i < 80; i += 1) {
      const ready = await ev(`(async () => {
        await document.fonts.ready;
        const imgs = [...document.images];
        await Promise.all(imgs.map((img) => img.complete ? img.decode().catch(() => {}) : new Promise((res) => { img.onload = () => img.decode().catch(() => {}).then(res); img.onerror = res; })));
        return imgs.every((img) => img.complete && img.naturalWidth > 0);
      })()`);
      if (ready) break;
      await sleep(250);
    }
    const duration = await ev('window.__promo.duration');
    const totalFrames = Math.round(duration * FPS);
    const endFrame = TO != null ? Math.min(totalFrames, Math.round(TO * FPS)) : totalFrames;
    console.log(`[record-v3] duration=${duration}s，帧 ${FROM} → ${endFrame - 1}（共 ${endFrame - FROM} 帧）`);

    const t0 = Date.now();
    for (let f = FROM; f < endFrame; f += 1) {
      const t = f / FPS;
      await ev(`window.__promo.seek(${t.toFixed(5)}); true`);
      const res = await cdp.send('Page.captureScreenshot', { format: 'jpeg', quality: 92, optimizeForSpeed: true });
      const name = `f_${String(f).padStart(6, '0')}.jpg`;
      fs.writeFileSync(path.join(OUT_DIR, name), Buffer.from(res.data, 'base64'));
      if ((f - FROM) % 150 === 0 || f === endFrame - 1) {
        const elapsed = (Date.now() - t0) / 1000;
        const done = f - FROM + 1;
        const rate = done / elapsed;
        const remain = (endFrame - FROM - done) / Math.max(0.01, rate);
        console.log(`[record-v3] ${f} / ${endFrame} · ${t.toFixed(1)}s · ${rate.toFixed(1)} fps · ETA ${remain.toFixed(0)}s`);
      }
    }
    console.log(`[record-v3] 完成：${endFrame - FROM} 帧，用时 ${((Date.now() - t0) / 1000).toFixed(1)}s`);
    fs.writeFileSync(path.join(OUT_DIR, 'meta.json'), JSON.stringify({ fps: FPS, from: FROM, endFrame, duration }));
  } finally {
    try { cdp?.close(); } catch {}
    try { child.kill(); } catch {}
    await sleep(600);
    try { fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch {}
  }
}

main().catch((err) => { console.error('[record-v3] FAIL:', err.message); process.exitCode = 1; });

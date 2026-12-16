/**
 * v2 宣传片页面骨架：CSS + 动画引擎（逐帧 seek）+ HTML 生成。
 * 所有动画由 window.__promo.seek(t) 驱动，便于逐帧无损录制。
 */

export function renderPage({ title, duration, scenesHtml, tracks, scenesMeta, chapters, extraCss = '', extraJs = '' }) {
  const timeline = JSON.stringify({ duration, scenes: scenesMeta, tracks, chapters });
  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<title>${title}</title>
<style>
  @font-face { font-family: 'YZ Brush'; src: url('fonts/yz-brush.woff2') format('woff2'); font-display: block; }
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; width: 100%; height: 100%; background: #070b09; overflow: hidden; }
  #stage { position: relative; width: 1920px; height: 1080px; overflow: hidden; background: #0A0F0D;
    font-family: 'Noto Sans SC', 'Microsoft YaHei', 'PingFang SC', sans-serif; color: #ECE9DF;
    -webkit-font-smoothing: antialiased; text-rendering: geometricPrecision; }
  #bg { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; z-index: 0; }
  .scene { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; z-index: 2; visibility: hidden; }
  .paper-bg { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px;
    background: radial-gradient(115% 90% at 50% 36%, #FCFBF7 0%, #F4F2EB 52%, #E9E5D9 100%); }
  .grain-overlay { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; pointer-events: none; opacity: .35;
    mix-blend-mode: multiply; background-image: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='320' height='320'><filter id='n'><feTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='2' seed='7' stitchTiles='stitch'/><feColorMatrix type='saturate' values='0'/></filter><rect width='100%' height='100%' filter='url(%23n)' opacity='0.38'/></svg>"); }
  #grain { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; z-index: 190; pointer-events: none; opacity: .40;
    mix-blend-mode: overlay; background-image: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='320' height='320'><filter id='n'><feTurbulence type='fractalNoise' baseFrequency='0.8' numOctaves='2' seed='11' stitchTiles='stitch'/><feColorMatrix type='saturate' values='0'/></filter><rect width='100%' height='100%' filter='url(%23n)' opacity='0.5'/></svg>"); }
  .mono { font-family: 'Cascadia Mono', 'JetBrains Mono', Consolas, 'Courier New', monospace; }
  .serif { font-family: 'Noto Serif SC', 'Songti SC', 'SimSun', 'Noto Serif', serif; }
  .brush { font-family: 'YZ Brush', 'KaiTi', 'STKaiti', serif; font-weight: 400; }
  .c { display: inline-block; white-space: pre; }
  .wf { position: absolute; border-radius: 22px; background: #F3F1EA; overflow: hidden; transform-origin: 50% 50%;
    box-shadow: 0 70px 150px rgba(0,0,0,.66), 0 22px 48px rgba(0,0,0,.45), 0 0 0 1px rgba(255,255,255,.13), 0 0 140px rgba(95,168,172,.10); }
  .wf-inner { position: absolute; left: 0; top: 0; right: 0; bottom: 0; overflow: hidden; border-radius: 22px; }
  .wf-glare { position: absolute; left: 0; top: 0; right: 0; bottom: 0; border-radius: 22px; pointer-events: none;
    box-shadow: inset 0 0 0 1px rgba(255,255,255,.28), inset 0 1px 0 rgba(255,255,255,.5); z-index: 5; }
  .cam { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; transform-origin: 0 0; }
  .cam img.shot { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; display: block; user-select: none; }
  .chip { position: absolute; display: flex; align-items: center; gap: 10px; padding: 11px 22px; border-radius: 999px;
    background: rgba(14,22,19,.78); border: 1px solid rgba(236,233,223,.20); color: #E9EEE9; font-size: 21px; letter-spacing: .04em;
    box-shadow: 0 14px 34px rgba(0,0,0,.4), inset 0 1px 0 rgba(255,255,255,.07); backdrop-filter: blur(10px); white-space: nowrap; z-index: 30; }
  .chip .dot { width: 8px; height: 8px; border-radius: 50%; background: #6FB3B7; box-shadow: 0 0 12px #6FB3B7; flex: none; }
  .chip.gold .dot { background: #D0AC6A; box-shadow: 0 0 12px #D0AC6A; }
  .chip.plain { background: rgba(243,241,234,.92); color: #232A24; border-color: rgba(35,42,36,.14); box-shadow: 0 14px 34px rgba(0,0,0,.28); }
  .chip.plain .dot { background: #2F6A70; box-shadow: none; }
  .key { position: absolute; display: flex; align-items: center; justify-content: center; min-width: 60px; height: 42px; padding: 0 15px;
    border-radius: 10px; background: #FBFAF6; border: 1px solid #CFCBBF; box-shadow: 0 3px 0 #B9B4A7, 0 8px 18px rgba(0,0,0,.20);
    font-family: 'Cascadia Mono', Consolas, monospace; font-size: 19px; font-weight: 600; color: #2B322C; z-index: 30; }
  .ring { position: absolute; border-radius: 14px; border: 2px solid rgba(47,106,112,.85);
    box-shadow: 0 0 0 4px rgba(47,106,112,.10), 0 0 18px rgba(47,106,112,.26); z-index: 28; }
  .cursor { position: absolute; left: 0; top: 0; width: 28px; height: 36px; z-index: 80; pointer-events: none; transform-origin: 4px 3px; filter: drop-shadow(0 4px 6px rgba(0,0,0,.35)); }
  .ripple { position: absolute; left: 0; top: 0; width: 44px; height: 44px; margin: -22px 0 0 -22px; border-radius: 50%; z-index: 79; pointer-events: none;
    border: 2px solid rgba(111,179,183,.95); background: rgba(111,179,183,.18); }
  .chl { position: absolute; top: 0; font-size: 13px; letter-spacing: .16em; color: rgba(236,233,223,.34); white-space: nowrap; transition: none; }
  .chl.on { color: #8FD0D2; }
  .kline { position: absolute; left: 0; top: 1040px; height: 2px; background: rgba(236,233,223,.14); overflow: hidden; }
  #progress { height: 100%; width: 0; background: linear-gradient(90deg, #5FA8AC, #D0AC6A); }
  .glow-teal { color: #7FC2C6; }
  ${extraCss}
</style>
</head>
<body>
<div id="stage">
  <canvas id="bg" width="1920" height="1080"></canvas>
  ${scenesHtml}
  <div id="chrome" style="position:absolute;left:0;top:0;width:1920px;height:1080px;z-index:60;pointer-events:none;">
    <div style="position:absolute;left:110px;top:40px;display:flex;align-items:center;gap:16px;">
      <span class="brush" style="font-size:40px;line-height:1;color:#F3F0E6;letter-spacing:.04em;">砚舟</span>
      <span style="width:1px;height:26px;background:rgba(236,233,223,.24)"></span>
      <span class="mono" style="font-size:13px;letter-spacing:.34em;color:rgba(236,233,223,.52)">YANZHOU</span>
      <span style="font-size:15px;letter-spacing:.18em;color:rgba(236,233,223,.58)">本地优先的小说写作台</span>
    </div>
    <div style="position:absolute;left:110px;right:110px;top:1020px;height:18px;">
      ${chapters.map((c, i) => `<span class="chl" id="chl${i}" style="left:${((c.t / duration) * 100).toFixed(3)}%">${c.n} ${c.name}</span>`).join('')}
    </div>
    <div class="kline" id="kline" style="width:calc(100% - 220px); left:110px;">
      <div id="progress"></div>
    </div>
    <div id="timecode" class="mono" style="position:absolute;right:110px;top:1020px;font-size:13px;letter-spacing:.14em;color:rgba(236,233,223,.48)">00:00 / 00:00</div>
  </div>
  <div id="grain"></div>
</div>
<script>
const TL = ${timeline};
const EASE = {
  linear: t => t,
  outQuad: t => 1 - (1 - t) * (1 - t),
  outCubic: t => 1 - Math.pow(1 - t, 3),
  outQuart: t => 1 - Math.pow(1 - t, 4),
  outQuint: t => 1 - Math.pow(1 - t, 5),
  outExpo: t => t >= 1 ? 1 : 1 - Math.pow(2, -10 * t),
  inCubic: t => t * t * t,
  inOutCubic: t => t < .5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2,
  inOutQuint: t => t < .5 ? 16 * t * t * t * t * t : 1 - Math.pow(-2 * t + 2, 5) / 2,
  outBack: t => { const c1 = 1.70158, c3 = c1 + 1; return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2); },
};
const clamp01 = v => Math.max(0, Math.min(1, v));
const ease = (name, u) => { const fn = EASE[name] || EASE.outCubic; return fn(clamp01(u)); };

const ELS = new Map();
function el(id) { if (!ELS.has(id)) ELS.set(id, document.getElementById(id)); return ELS.get(id); }

function evalTrack(tr, t) {
  const keys = tr.keys;
  if (t <= keys[0][0]) return keys[0][1];
  const last = keys[keys.length - 1];
  if (t >= last[0]) return last[1];
  for (let i = 0; i < keys.length - 1; i++) {
    const a = keys[i], b = keys[i + 1];
    if (t >= a[0] && t <= b[0]) {
      const u = (t - a[0]) / Math.max(1e-6, b[0] - a[0]);
      const e = ease(a[2] || tr.ease || 'outCubic', u);
      const out = {};
      for (const k in b[1]) {
        const va = a[1][k] ?? 0, vb = b[1][k] ?? 0;
        out[k] = va + (vb - va) * e;
      }
      for (const k in a[1]) if (!(k in out)) out[k] = a[1][k];
      return out;
    }
  }
  return last[1];
}

/* ---------------- 背景画布 ---------------- */
const bgCanvas = document.getElementById('bg');
const bgCtx = bgCanvas.getContext('2d');
const DUST = Array.from({ length: 42 }, (_, i) => ({ x: (i * 173 + 37) % 1920, y: (i * 257 + 91) % 1080, r: 1.1 + (i % 4) * 0.55, sp: 5 + (i % 6) * 1.6, ph: i * 1.37 }));
function blob(ctx, x, y, r, c) {
  const g = ctx.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + c[3] + ')');
  g.addColorStop(0.55, 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + (c[3] * 0.38) + ')');
  g.addColorStop(1, 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',0)');
  ctx.fillStyle = g; ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill();
}
function drawBg(t) {
  const ctx = bgCtx, W = 1920, H = 1080;
  const g = ctx.createLinearGradient(0, 0, 0, H);
  g.addColorStop(0, '#0B1210'); g.addColorStop(0.55, '#0F1815'); g.addColorStop(1, '#0A0F0D');
  ctx.fillStyle = g; ctx.fillRect(0, 0, W, H);
  blob(ctx, 0.74 * W + Math.sin(t * 0.06) * 150, 0.24 * H + Math.cos(t * 0.045) * 70, 760, [47, 106, 112, 0.32]);
  blob(ctx, 0.14 * W + Math.cos(t * 0.035) * 120, 0.84 * H + Math.sin(t * 0.05) * 50, 640, [201, 163, 90, 0.10]);
  blob(ctx, 0.5 * W + Math.sin(t * 0.025 + 1.6) * 220, 0.56 * H, 860, [26, 58, 49, 0.36]);
  // 远山墨影
  ctx.fillStyle = 'rgba(4,9,7,0.55)';
  ctx.beginPath();
  ctx.moveTo(0, 1080);
  ctx.lineTo(0, 986);
  const sh = Math.sin(t * 0.08) * 18;
  ctx.bezierCurveTo(260, 930 + sh, 460, 978, 700, 924 + sh * 0.6);
  ctx.bezierCurveTo(930, 874, 1130, 956, 1360, 910 + sh * 0.4);
  ctx.bezierCurveTo(1580, 868, 1760, 922, 1920, 890);
  ctx.lineTo(1920, 1080); ctx.closePath(); ctx.fill();
  ctx.fillStyle = 'rgba(2,6,5,0.55)';
  ctx.beginPath();
  ctx.moveTo(0, 1080); ctx.lineTo(0, 1034);
  ctx.bezierCurveTo(300, 986 - sh * 0.5, 560, 1032, 830, 992);
  ctx.bezierCurveTo(1080, 956, 1300, 1018, 1560, 986 + sh * 0.3);
  ctx.bezierCurveTo(1720, 966, 1840, 984, 1920, 974);
  ctx.lineTo(1920, 1080); ctx.closePath(); ctx.fill();
  for (const d of DUST) {
    const y = ((d.y - t * d.sp) % 1080 + 1080) % 1080;
    const x = d.x + Math.sin(t * 0.32 + d.ph) * 20;
    const a = 0.06 + 0.16 * (0.5 + 0.5 * Math.sin(t * 0.7 + d.ph * 2.1));
    ctx.fillStyle = 'rgba(214,228,219,' + a.toFixed(3) + ')';
    ctx.beginPath(); ctx.arc(x, y, d.r, 0, Math.PI * 2); ctx.fill();
  }
  const vg = ctx.createRadialGradient(W / 2, H * 0.46, H * 0.36, W / 2, H * 0.5, H * 1.0);
  vg.addColorStop(0, 'rgba(0,0,0,0)'); vg.addColorStop(1, 'rgba(0,0,0,0.42)');
  ctx.fillStyle = vg; ctx.fillRect(0, 0, W, H);
}

/* ---------------- 自定义控制器 ---------------- */
${extraJs}

const SCENE_NODES = TL.scenes.map(s => ({ ...s, node: document.getElementById(s.id) }));
let lastT = -1;

function seek(t) {
  t = Math.max(0, Math.min(TL.duration, t));
  lastT = t;
  drawBg(t);
  for (const sc of SCENE_NODES) {
    if (!sc.node) continue;
    const vis = t >= sc.t0 - 0.001 && t <= sc.t1 + 0.001;
    sc.node.style.visibility = vis ? 'visible' : 'hidden';
    if (!vis) { sc.node.style.opacity = 0; continue; }
    const fin = sc.fadeIn == null ? 0.35 : sc.fadeIn;
    const fout = sc.fadeOut == null ? 0.35 : sc.fadeOut;
    const a = fin <= 0.001 ? 1 : clamp01((t - sc.t0) / fin);
    const b = fout <= 0.001 ? 1 : clamp01((sc.t1 - t) / fout);
    sc.node.style.opacity = Math.min(a, b).toFixed(3);
  }
  for (const tr of TL.tracks) {
    const node = el(tr.id);
    if (!node) continue;
    const st = evalTrack(tr, t);
    if ('op' in st) node.style.opacity = st.op;
    if (tr.type === 'cam') {
      const parent = node.parentElement;
      const fw = parent ? parent.clientWidth : 1920;
      const z = Math.max(1, st.z ?? 1);
      // 限制焦点，保证画面始终被 16:9 截图铺满，不露出窗口底色。
      const half = 0.5 / z;
      const fx = Math.min(1 - half, Math.max(half, st.fx ?? 0.5));
      const fy = Math.min(1 - half, Math.max(half, st.fy ?? 0.5));
      const s = (fw / 1920) * z;
      const tx = fw / 2 - fx * 1920 * s;
      const ty = (fw * 1080 / 1920) / 2 - fy * 1080 * s;
      node.style.transform = 'translate(' + tx.toFixed(2) + 'px,' + ty.toFixed(2) + 'px) scale(' + s.toFixed(5) + ')';
    } else if (tr.type === 'none') {
      // 只控制 op 等，不改 transform
    } else {
      const x = st.x ?? 0, y = st.y ?? 0, s = st.s ?? 1, rot = st.rot ?? 0, ry = st.ry ?? 0, rx = st.rx ?? 0, blur = st.blur ?? 0;
      const persp = (ry !== 0 || rx !== 0) ? 'perspective(1800px) ' : '';
      node.style.transform = persp + 'translate3d(' + x.toFixed(2) + 'px,' + y.toFixed(2) + 'px,0) rotate(' + rot.toFixed(2) + 'deg) rotateX(' + rx.toFixed(2) + 'deg) rotateY(' + ry.toFixed(2) + 'deg) scale(' + s.toFixed(4) + ')';
      node.style.filter = blur > 0.02 ? 'blur(' + blur.toFixed(2) + 'px)' : 'none';
    }
  }
  // 章节进度条 & 标签
  const prog = document.getElementById('progress');
  if (prog) prog.style.width = (clamp01(t / TL.duration) * 100).toFixed(3) + '%';
  const tc = document.getElementById('timecode');
  if (tc) {
    const fmt = (v) => { const s = Math.floor(v); const m = Math.floor(s / 60); const ss = s % 60; return String(m).padStart(2, '0') + ':' + String(ss).padStart(2, '0'); };
    tc.textContent = fmt(t) + ' / ' + fmt(TL.duration);
  }
  for (let i = 0; i < TL.chapters.length; i++) {
    const c = TL.chapters[i];
    const node = document.getElementById('chl' + i);
    if (node) node.className = 'chl' + (t >= c.t && t < c.t1 ? ' on' : '');
  }
  if (window.__promoCustom) window.__promoCustom(t);
}

window.__promo = {
  duration: TL.duration,
  seek,
  play() { if (this._raf) cancelAnimationFrame(this._raf); const t0 = performance.now() - (this._t || 0) * 1000; const step = (now) => { const t = (now - t0) / 1000; if (t >= TL.duration) { seek(TL.duration); return; } seek(t); this._t = t; this._raf = requestAnimationFrame(step); }; this._raf = requestAnimationFrame(step); },
  pause() { if (this._raf) cancelAnimationFrame(this._raf); this._raf = null; },
  time() { return lastT; },
};

seek(0);
window.__promoReady = true;
</script>
</body>
</html>`;
}

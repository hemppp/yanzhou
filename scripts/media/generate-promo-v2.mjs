#!/usr/bin/env node
/**
 * 砚舟 · 宣传片 v2（约 91.6 秒，实机界面 + 动态排版 + 旁白 + 原创配乐）。
 *
 * 产物：release/promo/v2/yanzhou-promo-v2.html
 * 依赖：release/promo/v2/shots/*.jpg（capture-final.mjs 产出，2x DPR）与 fonts/yz-brush.woff2。
 *
 * 用法：node scripts/media/generate-promo-v2.mjs
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { renderPage } from './promo-v2-engine.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'release', 'promo', 'v2');
fs.mkdirSync(OUT_DIR, { recursive: true });

/* ------------------------------------------------------------------ */
/* 时间轴                                                              */
/* ------------------------------------------------------------------ */

const DURATION = 91.6;

const T = {
  hook: [0.0, 10.9],
  brand: [10.9, 16.2],
  shelf: [16.2, 24.4],
  editor: [24.4, 37.0],
  pose: [37.0, 43.2],
  lib: [43.2, 55.6],
  ai: [55.6, 66.4],
  tools: [66.4, 73.8],
  desktop: [73.8, 83.1],
  outro: [82.0, DURATION],
};

const chapters = [
  { n: '01', name: '书架', t: T.shelf[0] },
  { n: '02', name: '编辑器', t: T.editor[0] },
  { n: '03', name: '姿态', t: T.pose[0] },
  { n: '04', name: '资料库', t: T.lib[0] },
  { n: '05', name: 'AI 陪写', t: T.ai[0] },
  { n: '06', name: '工具与导出', t: T.tools[0] },
  { n: '07', name: '本地', t: T.desktop[0] },
];

/* ------------------------------------------------------------------ */
/* 动画轨道工具                                                         */
/* ------------------------------------------------------------------ */

const tracks = new Map();

function track(id, keys, opts = {}) {
  const base = { op: 1, x: 0, y: 0, s: 1, rot: 0, ry: 0, rx: 0, blur: 0, z: 1, fx: 0.5, fy: 0.5, ...(opts.base || {}) };
  let cur = { ...base };
  const expanded = keys.map(([t, p, e]) => {
    cur = { ...cur, ...p };
    return [t, { ...cur }, e];
  });
  tracks.set(id, { id, type: opts.type || 'tr', ease: opts.ease || 'outCubic', keys: expanded });
}

function cam(id, keys, ease = 'inOutCubic') {
  track(id, keys, { type: 'cam', ease, base: { z: 1, fx: 0.5, fy: 0.5 } });
}

function fadeUp(id, t, { dur = 0.75, dy = 26, dx = 0, blur = 0, s = 1, ease = 'outExpo', out = null, op = 1 } = {}) {
  const keys = [[t, { op: 0, x: dx, y: dy, blur, s }], [t + dur, { op, x: 0, y: 0, blur: 0, s: 1 }, ease]];
  if (out != null) keys.push([out, { op: 1 }], [out + 0.3, { op: 0, y: -10 }]);
  track(id, keys);
}

function pop(id, t, { dur = 0.55, dy = 16, dx = 0, s = 0.86, ease = 'outBack', out = null } = {}) {
  const keys = [[t, { op: 0, x: dx, y: dy, s }], [t + dur, { op: 1, x: 0, y: 0, s: 1 }, ease]];
  if (out != null) keys.push([out, { op: 1 }], [out + 0.32, { op: 0, y: -8, s: 0.96 }]);
  track(id, keys);
}

function opac(id, keys, ease = 'outCubic') {
  track(id, keys, { type: 'none', ease });
}

let _uid = 0;
function esc(s) {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

/** 逐字入场。返回 span 序列，每个字自带轨道。 */
function chars(text, { t = 0, stagger = 0.05, dur = 0.7, dy = 34, dx = 0, blur = 8, s = 1, ease = 'outExpo', op = 1, prefix = null } = {}) {
  const base = prefix || `ch${++_uid}`;
  let out = '';
  let i = 0;
  for (const ch of Array.from(text)) {
    const id = `${base}_${i}`;
    out += `<span class="c" id="${id}">${ch === ' ' ? '&nbsp;' : esc(ch)}</span>`;
    track(id, [[t + i * stagger, { op: 0, x: dx, y: dy, blur, s }], [t + i * stagger + dur, { op, x: 0, y: 0, blur: 0, s: 1 }, ease]]);
    i++;
  }
  return out;
}

const CURSOR_SVG = `<svg width="30" height="38" viewBox="0 0 30 38" style="display:block;"><path d="M4 3 L4 29 L11.5 22.5 L16.5 33.5 L21 31.5 L16 20.5 L26 20 Z" fill="#FBFAF6" stroke="#1B211D" stroke-width="2.2" stroke-linejoin="round"/></svg>`;

function headerBlock(idPrefix, idx, label, title, t, { size = 60, w = '900px' } = {}) {
  const idxId = `${idPrefix}-idx`;
  const titleId = `${idPrefix}-title`;
  fadeUp(idxId, t, { dur: 0.65, dy: 14, dx: -14 });
  const spans = chars(title, { t: t + 0.14, stagger: 0.045, dur: 0.62, dy: 26, blur: 7, prefix: `${idPrefix}t` });
  return `
  <div id="${idxId}" style="position:absolute;left:110px;top:84px;display:flex;align-items:center;gap:16px;">
    <span class="mono" style="font-size:19px;letter-spacing:.22em;color:#8FD0D2;">${idx}</span>
    <span style="width:42px;height:1px;background:rgba(236,233,223,.30)"></span>
    <span style="font-size:16px;letter-spacing:.34em;color:rgba(236,233,223,.66);">${label}</span>
  </div>
  <div id="${titleId}" class="serif" style="position:absolute;left:106px;top:112px;width:${w};font-size:${size}px;font-weight:800;letter-spacing:.04em;line-height:1.25;color:#F4F1E7;white-space:nowrap;">${spans}</div>`;
}

/* ------------------------------------------------------------------ */
/* S0 冷开场                                                            */
/* ------------------------------------------------------------------ */

function sceneHook() {
  const [t0, t1] = T.hook;
  const html = `
  <div style="position:absolute;inset:0;background:radial-gradient(60% 52% at 50% 44%, rgba(95,168,172,.10), rgba(0,0,0,0) 70%);"></div>
  <svg width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;">
    <circle id="enso0" cx="960" cy="470" r="360" fill="none" stroke="rgba(236,233,223,0.085)" stroke-width="2" stroke-linecap="round" stroke-dasharray="2262" stroke-dashoffset="2262"/>
  </svg>
  <div id="hk-line1" class="serif" style="position:absolute;left:0;top:292px;width:1920px;text-align:center;font-size:60px;font-weight:500;letter-spacing:.14em;color:#B7C4BB;">
    ${chars('写长篇，', { t: 0.55, stagger: 0.075, dur: 0.62, dy: 22, blur: 6, prefix: 'hk1' })}
  </div>
  <div id="hk-line2" class="serif" style="position:absolute;left:0;top:380px;width:1920px;text-align:center;font-size:112px;font-weight:900;letter-spacing:.05em;color:#F5F2E8;white-space:nowrap;">
    ${chars('最怕的不是写不出来。', { t: 1.12, stagger: 0.075, dur: 0.78, dy: 54, blur: 11, prefix: 'hk2' })}
  </div>
  <div id="hk-line3" class="serif" style="position:absolute;left:0;top:404px;width:1920px;text-align:center;font-size:68px;font-weight:600;letter-spacing:.12em;color:#9FD3D6;">
    ${chars('是写到一半', { t: 4.82, stagger: 0.07, dur: 0.62, dy: 26, blur: 7, prefix: 'hk3' })}
  </div>
  <div id="hk-kw" style="position:absolute;left:0;top:540px;width:1920px;display:flex;justify-content:center;gap:74px;">
    <div id="hk-k0" class="serif" style="font-size:102px;font-weight:700;letter-spacing:.10em;color:#F5F2E8;white-space:nowrap;">${chars('人物', { t: 6.05, stagger: 0.09, dur: 0.6, dy: 34, blur: 8, prefix: 'hk4' })}</div>
    <div id="hk-k1" class="serif" style="font-size:102px;font-weight:700;letter-spacing:.10em;color:#F5F2E8;white-space:nowrap;">${chars('伏笔', { t: 6.72, stagger: 0.09, dur: 0.6, dy: 34, blur: 8, prefix: 'hk5' })}</div>
    <div id="hk-k2" class="serif" style="font-size:102px;font-weight:700;letter-spacing:.10em;color:#F5F2E8;white-space:nowrap;">${chars('时间线', { t: 7.34, stagger: 0.085, dur: 0.6, dy: 34, blur: 8, prefix: 'hk6' })}</div>
  </div>
  <div id="hk-lost" class="serif" style="position:absolute;left:0;top:716px;width:1920px;text-align:center;font-size:104px;font-weight:900;letter-spacing:.10em;color:#E7C183;white-space:nowrap;">
    ${chars('全走丢了。', { t: 8.78, stagger: 0.095, dur: 0.72, dy: 42, blur: 10, prefix: 'hk7' })}
  </div>`;

  // 第一句上移淡出，给第二句让位
  track('hk-line1', [[4.2, { op: 1, y: 0 }], [4.85, { op: 0, y: -46 }, 'inOutCubic']]);
  track('hk-line2', [[4.2, { op: 1, y: 0 }], [4.85, { op: 0, y: -70 }, 'inOutCubic']]);
  // 关键词散开
  track('hk-k0', [[8.45, { x: 0, y: 0, rot: 0, op: 1, blur: 0 }], [10.2, { x: -330, y: 60, rot: -9, op: 0.10, blur: 3 }, 'inCubic']]);
  track('hk-k1', [[8.5, { x: 0, y: 0, rot: 0, op: 1, blur: 0 }], [10.3, { x: -40, y: 130, rot: 7, op: 0.08, blur: 3 }, 'inCubic']]);
  track('hk-k2', [[8.55, { x: 0, y: 0, rot: 0, op: 1, blur: 0 }], [10.35, { x: 360, y: 84, rot: 10, op: 0.10, blur: 3 }, 'inCubic']]);

  return html;
}

/* ------------------------------------------------------------------ */
/* S1 品牌                                                              */
/* ------------------------------------------------------------------ */

function sceneBrand() {
  const html = `
  <div class="paper-bg"></div>
  <svg width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;">
    <g fill="#20261F" opacity="0.06">
      <path d="M0 980 C 260 930 430 962 640 916 C 850 870 1040 942 1250 906 C 1460 870 1680 920 1920 880 L1920 1080 L0 1080 Z"/>
    </g>
    <g fill="#20261F" opacity="0.04">
      <path d="M0 1030 C 300 986 520 1020 780 984 C 1020 952 1240 1004 1480 972 C 1690 944 1820 962 1920 948 L1920 1080 L0 1080 Z"/>
    </g>
    <circle id="enso1" cx="960" cy="468" r="318" fill="none" stroke="#20261F" stroke-opacity="0.16" stroke-width="3.2" stroke-linecap="round" stroke-dasharray="1998" stroke-dashoffset="1998"/>
  </svg>
  <div id="brand-title" class="brush" style="position:absolute;left:0;top:282px;width:1920px;text-align:center;font-size:286px;line-height:1.1;letter-spacing:.06em;color:#1D241E;white-space:nowrap;">
    ${chars('砚舟', { t: 11.42, stagger: 0.14, dur: 0.82, dy: 36, blur: 14, s: 1.05, prefix: 'bd1' })}
  </div>
  <div id="brand-seal" style="position:absolute;left:1212px;top:530px;width:82px;height:82px;border-radius:12px;background:#A64B41;color:#F7F2E8;font-family:'Noto Serif SC',serif;font-weight:700;font-size:36px;display:flex;align-items:center;justify-content:center;box-shadow:0 10px 24px rgba(166,75,65,.30);">砚</div>
  <div id="brand-rule" style="position:absolute;left:880px;top:680px;width:160px;height:2px;background:linear-gradient(90deg, rgba(47,106,112,0), #2F6A70 18%, #2F6A70 82%, rgba(47,106,112,0));"></div>
  <div id="brand-sub" class="serif" style="position:absolute;left:0;top:716px;width:1920px;text-align:center;font-size:46px;font-weight:600;letter-spacing:.30em;color:#2F6A70;padding-left:.30em;white-space:nowrap;">本地优先的小说写作台</div>
  <div id="brand-mono" class="mono" style="position:absolute;left:0;top:816px;width:1920px;text-align:center;font-size:15px;letter-spacing:.46em;color:#8B9188;padding-left:.46em;white-space:nowrap;">YANZHOU · LOCAL-FIRST WRITING STUDIO</div>`;

  track('brand-title', [[11.3, { y: 0, s: 1 }], [16.0, { y: -8, s: 1.015 }, 'linear']]);
  track('brand-seal', [[12.2, { op: 0, s: 1.9, rot: -16 }], [12.4, { op: 1, s: 1.0, rot: -5 }, 'outExpo'], [12.47, { s: 0.93 }], [12.6, { s: 1.0 }, 'outBack']]);
  track('brand-rule', [[12.02, { op: 0, s: 0.15 }], [12.55, { op: 1, s: 1 }, 'outExpo']]);
  fadeUp('brand-sub', 12.26, { dur: 0.9, dy: 20, blur: 4 });
  fadeUp('brand-mono', 12.58, { dur: 0.85, dy: 12, dx: 0 });
  return html;
}

/* ------------------------------------------------------------------ */
/* S2 书架                                                              */
/* ------------------------------------------------------------------ */

function sceneShelf() {
  const html = `
  <div id="s2-idx" style="position:absolute;left:110px;top:236px;display:flex;align-items:center;gap:16px;">
    <span class="mono" style="font-size:20px;letter-spacing:.22em;color:#8FD0D2;">01</span>
    <span style="width:44px;height:1px;background:rgba(236,233,223,.30)"></span>
    <span style="font-size:16px;letter-spacing:.34em;color:rgba(236,233,223,.66);">书架</span>
  </div>
  <div id="s2-title" class="serif" style="position:absolute;left:104px;top:276px;font-size:150px;font-weight:900;letter-spacing:.08em;line-height:1.1;color:#F5F2E8;white-space:nowrap;">
    ${chars('书架', { t: 16.42, stagger: 0.1, dur: 0.72, dy: 42, blur: 10, prefix: 's2a' })}
  </div>
  <div id="s2-tag" class="serif" style="position:absolute;left:110px;top:478px;font-size:48px;font-weight:600;line-height:1.52;letter-spacing:.06em;color:#DCE1D8;">
    <div id="s2-tag0">${chars('每本书的进度，', { t: 16.9, stagger: 0.045, dur: 0.6, dy: 22, blur: 5, prefix: 's2b' })}</div>
    <div id="s2-tag1">${chars('一眼看清。', { t: 17.28, stagger: 0.045, dur: 0.6, dy: 22, blur: 5, prefix: 's2c' })}</div>
  </div>
  <div id="s2-sub" style="position:absolute;left:112px;top:668px;font-size:25px;line-height:1.95;color:#AFBBB2;letter-spacing:.03em;">
    <div id="s2-sub0">进度 · 字数 · 目标 · 连续天数</div>
    <div id="s2-sub1">手写与自动写作，分成两个书库</div>
  </div>
  <div id="s2-chips" style="position:absolute;left:110px;top:818px;display:flex;flex-wrap:wrap;gap:13px;width:500px;">
    <span class="chip" id="s2c0" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>全库概览</span>
    <span class="chip" id="s2c1" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>今日目标环</span>
    <span class="chip" id="s2c2" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>最近 7 天</span>
    <span class="chip" id="s2c3" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>双书库</span>
  </div>

  <div class="wf" id="s2-wf" style="left:650px;top:150px;width:1180px;height:664px;">
    <div class="wf-inner">
      <div class="cam" id="s2-cam">
        <img class="shot" id="s2-img1" src="shots/bookshelf.jpg"/>
        <img class="shot" id="s2-img2" src="shots/bookshelf-auto.jpg" style="opacity:0"/>
        <div class="chip" id="s2-chip-a" style="left:300px;top:196px;font-size:22px;opacity:0;"><i class="dot"></i>全库概览 · 连续写作</div>
        <div class="chip gold" id="s2-chip-b" style="left:300px;top:700px;font-size:22px;opacity:0;"><i class="dot"></i>水墨封面 · 目标进度</div>
        <div class="chip plain" id="s2-chip-c" style="left:870px;top:92px;font-size:22px;opacity:0;"><i class="dot"></i>AI 自动写作 · 独立书库</div>
        <div class="cursor" id="s2-cursor" style="opacity:0;">${CURSOR_SVG}</div>
        <div class="ripple" id="s2-rip" style="left:1051px;top:39px;opacity:0;"></div>
      </div>
    </div>
    <div class="wf-glare"></div>
  </div>`;

  fadeUp('s2-idx', 16.3, { dur: 0.6, dy: 12, dx: -12 });
  fadeUp('s2-sub0', 17.62, { dur: 0.7, dy: 16 });
  fadeUp('s2-sub1', 17.82, { dur: 0.7, dy: 16 });
  ['s2c0', 's2c1', 's2c2', 's2c3'].forEach((id, i) => pop(id, 18.0 + i * 0.1, { dur: 0.5, dy: 14, s: 0.86 }));

  // 窗体入场
  track('s2-wf', [[16.2, { op: 0, x: 90, y: 24, ry: -12, s: 0.94 }], [17.05, { op: 1, x: 0, y: 0, ry: 0, s: 1 }, 'outExpo']]);
  cam('s2-cam', [
    [16.2, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [18.3, { z: 1.26, fx: 0.44, fy: 0.215 }, 'inOutCubic'],
    [20.7, { z: 1.32, fx: 0.46, fy: 0.565 }, 'inOutCubic'],
    [22.0, { z: 1.2, fx: 0.5, fy: 0.42 }, 'inOutCubic'],
    [24.4, { z: 1.13, fx: 0.5, fy: 0.45 }, 'outCubic'],
  ]);
  // 窗口内标注
  pop('s2-chip-a', 17.85, { dur: 0.55, dy: 14 }, );
  opac('s2-chip-a', [[17.85, { op: 0 }], [18.2, { op: 1 }], [20.35, { op: 1 }], [20.65, { op: 0 }]]);
  track('s2-chip-a', [[17.85, { y: 14, s: 0.88 }], [18.4, { y: 0, s: 1 }, 'outBack']], { type: 'tr' });
  track('s2-chip-b', [[19.35, { op: 0, y: 14, s: 0.88 }], [19.9, { op: 1, y: 0, s: 1 }, 'outBack'], [22.9, { op: 1 }], [23.25, { op: 0 }]], { type: 'none' });
  track('s2-chip-c', [[22.02, { op: 0, y: 12, s: 0.86 }], [22.55, { op: 1, y: 0, s: 1 }, 'outBack']], { type: 'none' });
  opac('s2-img2', [[21.88, { op: 0 }], [22.16, { op: 1 }]]);
  // 光标点击 AI 自动写作
  track('s2-cursor', [
    [21.1, { op: 0, x: 840, y: 150 }],
    [21.3, { op: 1, x: 840, y: 150 }],
    [21.78, { x: 1051, y: 39 }, 'inOutCubic'],
    [22.5, { x: 1051, y: 39 }],
    [23.15, { x: 1210, y: 330 }, 'inOutCubic'],
    [23.55, { op: 0, x: 1210, y: 330 }],
  ]);
  track('s2-rip', [[21.82, { op: 0, s: 0.2 }], [21.86, { op: 0.95, s: 0.25 }], [22.32, { op: 0, s: 2.1 }, 'outCubic']]);
  return html;
}

/* ------------------------------------------------------------------ */
/* S3 编辑器 + ghost                                                    */
/* ------------------------------------------------------------------ */

function sceneEditor() {
  const html = `
  ${headerBlock('s3', '02', '编辑器', '正文，是唯一的主角。', 24.5, { size: 64, w: '900px' })}
  <div id="s3-chips" style="position:absolute;right:110px;top:96px;display:flex;gap:12px;">
    <span class="chip" id="s3-ch0" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>输入即保存</span>
    <span class="chip" id="s3-ch1" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>实时字数</span>
    <span class="chip gold" id="s3-ch2" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>ghost 预判 · Tab 采纳</span>
  </div>

  <div class="wf" id="s3-wf" style="left:239px;top:196px;width:1442px;height:811px;">
    <div class="wf-inner">
      <div class="cam" id="s3-cam">
        <img class="shot" src="shots/editor.jpg"/>
        <img class="shot" id="s3-ghost" src="shots/ghost.jpg" style="opacity:0"/>
        <img class="shot" id="s3-accepted" src="shots/ghost-accepted.jpg" style="opacity:0"/>
        <div class="ring" id="s3-ring" style="left:742px;top:847px;width:340px;height:50px;opacity:0;"></div>
        <div class="key" id="s3-key" style="left:996px;top:908px;opacity:0;">Tab</div>
        <div id="s3-keyhint" style="position:absolute;left:1076px;top:918px;font-size:18px;color:#6F786F;letter-spacing:.04em;opacity:0;">采纳　·　Esc 忽略</div>
        <div class="chip plain" id="s3-saved" style="left:760px;top:936px;font-size:18px;padding:8px 16px;opacity:0;"><i class="dot"></i>已自动保存</div>
      </div>
    </div>
    <div class="wf-glare"></div>
  </div>`;

  ['s3-ch0', 's3-ch1', 's3-ch2'].forEach((id, i) => pop(id, 25.05 + i * 0.16, { dur: 0.5, dy: 14, s: 0.86 }));
  track('s3-wf', [[24.4, { op: 0, x: 0, y: 46, ry: 7, s: 0.95 }], [25.25, { op: 1, x: 0, y: 0, ry: 0, s: 1 }, 'outExpo']]);
  cam('s3-cam', [
    [24.4, { z: 1.0, fx: 0.5, fy: 0.47 }],
    [27.3, { z: 1.08, fx: 0.5, fy: 0.5 }, 'inOutCubic'],
    [30.3, { z: 1.4, fx: 0.5, fy: 0.775 }, 'inOutCubic'],
    [32.4, { z: 1.66, fx: 0.5, fy: 0.845 }, 'outCubic'],
    [34.3, { z: 1.68, fx: 0.5, fy: 0.845 }, 'linear'],
    [37.0, { z: 1.8, fx: 0.5, fy: 0.86 }, 'outCubic'],
  ]);
  opac('s3-ghost', [[30.05, { op: 0 }], [30.34, { op: 1 }]]);
  track('s3-ring', [[30.75, { op: 0, s: 0.94 }], [31.12, { op: 1, s: 1 }, 'outBack'], [34.12, { op: 1 }], [34.4, { op: 0 }]]);
  track('s3-key', [
    [31.0, { op: 0, y: 10, s: 0.82 }],
    [31.36, { op: 1, y: 0, s: 1 }, 'outBack'],
    [34.2, { op: 1, s: 1, y: 0 }],
    [34.27, { op: 1, s: 0.86, y: 2 }, 'outQuad'],
    [34.38, { op: 1, s: 1, y: 0 }, 'outBack'],
    [34.85, { op: 0, s: 0.96, y: 0 }],
  ]);
  fadeUp('s3-keyhint', 31.25, { dur: 0.5, dy: 0, dx: -10, out: 34.1 });
  opac('s3-accepted', [[34.22, { op: 0 }], [34.5, { op: 1 }]]);
  track('s3-ch2', [[30.55, { s: 1 }], [30.82, { s: 1.09 }, 'outBack'], [31.12, { s: 1 }], [34.2, { s: 1 }], [34.42, { s: 1.08 }, 'outBack'], [34.72, { s: 1 }]]);
  track('s3-saved', [[34.95, { op: 0, y: 12, s: 0.9 }], [35.45, { op: 0.96, y: 0, s: 1 }, 'outBack'], [36.65, { op: 0.96 }], [36.95, { op: 0 }]], { type: 'none' });
  return html;
}

/* ------------------------------------------------------------------ */
/* S4 姿态：纸张 / 夜色 / 专注                                          */
/* ------------------------------------------------------------------ */

function scenePose() {
  const pills = [
    { id: 'pv0', label: '页面视图', t0: 37.5, t1: 38.85 },
    { id: 'pv1', label: '夜间', t0: 38.85, t1: 40.45 },
    { id: 'pv2', label: '专注', t0: 40.45, t1: 99 },
  ];
  const pillsHtml = pills.map((p, i) => `
    <div id="${p.id}" style="position:relative;height:44px;border-radius:999px;overflow:hidden;border:1px solid rgba(236,233,223,.20);opacity:0;">
      <div style="position:absolute;inset:0;display:flex;align-items:center;gap:9px;padding:0 20px;font-size:19px;letter-spacing:.06em;color:rgba(236,233,223,.78);white-space:nowrap;"><span class="mono" style="font-size:13px;opacity:.6;">0${i + 1}</span>${p.label}</div>
      <div id="${p.id}on" style="position:absolute;inset:0;display:flex;align-items:center;gap:9px;padding:0 20px;font-size:19px;letter-spacing:.06em;color:#0C1310;background:#7FC2C6;font-weight:600;white-space:nowrap;opacity:0;"><span class="mono" style="font-size:13px;opacity:.7;">0${i + 1}</span>${p.label}</div>
    </div>`).join('');

  const html = `
  ${headerBlock('s4', '03', '姿态', '换一个姿势，继续写。', 37.06, { size: 60, w: '900px' })}
  <div style="position:absolute;right:110px;top:112px;display:flex;gap:12px;">${pillsHtml}</div>

  <div class="wf" id="s4-wf" style="left:254px;top:206px;width:1412px;height:794px;">
    <div class="wf-inner">
      <div class="cam" id="s4-cam">
        <img class="shot" src="shots/editor.jpg"/>
        <img class="shot" id="s4-img0" src="shots/pageview.jpg" style="opacity:0"/>
        <img class="shot" id="s4-img1" src="shots/night.jpg" style="opacity:0"/>
        <img class="shot" id="s4-img2" src="shots/focus-night.jpg" style="opacity:0"/>
        <div class="cursor" id="s4-cursor" style="opacity:0;">${CURSOR_SVG}</div>
        <div class="ripple" id="s4-rip0" style="left:981px;top:150px;opacity:0;"></div>
        <div class="ripple" id="s4-rip1" style="left:1821px;top:13px;opacity:0;"></div>
        <div class="ripple" id="s4-rip2" style="left:1725px;top:13px;opacity:0;"></div>
      </div>
    </div>
    <div class="wf-glare"></div>
  </div>`;

  pills.forEach((p, i) => pop(p.id, 37.24 + i * 0.1, { dur: 0.5, dy: 12, s: 0.88 }));
  opac('pv0on', [[37.5, { op: 0 }], [37.72, { op: 1 }], [38.82, { op: 1 }], [39.0, { op: 0 }]]);
  opac('pv1on', [[38.86, { op: 0 }], [39.06, { op: 1 }], [40.42, { op: 1 }], [40.6, { op: 0 }]]);
  opac('pv2on', [[40.46, { op: 0 }], [40.66, { op: 1 }]]);

  track('s4-wf', [[37.0, { op: 0, y: 40, s: 0.96 }], [37.8, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s4-cam', [
    [37.0, { z: 1.04, fx: 0.5, fy: 0.48 }],
    [37.85, { z: 1.12, fx: 0.5, fy: 0.47 }, 'inOutCubic'],
    [39.25, { z: 1.06, fx: 0.5, fy: 0.5 }, 'inOutCubic'],
    [40.85, { z: 1.2, fx: 0.5, fy: 0.5 }, 'inOutCubic'],
    [43.2, { z: 1.28, fx: 0.5, fy: 0.52 }, 'outCubic'],
  ]);
  opac('s4-img0', [[37.72, { op: 0 }], [38.0, { op: 1 }]]);
  opac('s4-img1', [[39.06, { op: 0 }], [39.34, { op: 1 }]]);
  opac('s4-img2', [[40.66, { op: 0 }], [40.94, { op: 1 }]]);
  track('s4-cursor', [
    [37.18, { op: 0, x: 1600, y: 110 }],
    [37.32, { op: 1, x: 1600, y: 110 }],
    [37.62, { x: 981, y: 150 }, 'inOutCubic'],
    [38.0, { x: 981, y: 150 }],
    [38.76, { x: 1821, y: 13 }, 'inOutCubic'],
    [39.3, { x: 1821, y: 13 }],
    [40.36, { x: 1725, y: 13 }, 'inOutCubic'],
    [40.95, { op: 1, x: 1725, y: 13 }],
    [41.35, { op: 0, x: 1725, y: 13 }],
  ]);
  track('s4-rip0', [[37.56, { op: 0, s: 0.2 }], [37.6, { op: 0.9, s: 0.25 }], [38.04, { op: 0, s: 2.0 }, 'outCubic']]);
  track('s4-rip1', [[38.9, { op: 0, s: 0.2 }], [38.94, { op: 0.9, s: 0.25 }], [39.38, { op: 0, s: 2.0 }, 'outCubic']]);
  track('s4-rip2', [[40.5, { op: 0, s: 0.2 }], [40.54, { op: 0.9, s: 0.25 }], [40.98, { op: 0, s: 2.0 }, 'outCubic']]);
  return html;
}

/* ------------------------------------------------------------------ */
/* S5 资料库                                                            */
/* ------------------------------------------------------------------ */

function sceneLib() {
  const shots = [
    { img: 'chapters.jpg', t0: 43.2, t1: 45.4, cam: [[43.2, { z: 1.04, fx: 0.5, fy: 0.36 }], [45.4, { z: 1.22, fx: 0.5, fy: 0.38 }, 'outCubic']] },
    { img: 'outline.jpg', t0: 45.4, t1: 47.6, cam: [[45.4, { z: 1.12, fx: 0.56, fy: 0.46 }], [47.6, { z: 1.34, fx: 0.6, fy: 0.4 }, 'outCubic']] },
    { img: 'characters.jpg', t0: 47.6, t1: 49.0, cam: [[47.6, { z: 1.3, fx: 0.38, fy: 0.42 }], [49.0, { z: 1.48, fx: 0.38, fy: 0.38 }, 'outCubic']] },
    { img: 'graph.jpg', t0: 49.0, t1: 50.2, cam: [[49.0, { z: 1.34, fx: 0.52, fy: 0.56 }], [50.2, { z: 1.52, fx: 0.52, fy: 0.6 }, 'outCubic']] },
    { img: 'map.jpg', t0: 50.2, t1: 51.4, cam: [[50.2, { z: 1.5, fx: 0.33, fy: 0.44 }], [51.4, { z: 1.72, fx: 0.33, fy: 0.42 }, 'outCubic']] },
    { img: 'foreshadows.jpg', t0: 51.4, t1: 52.6, cam: [[51.4, { z: 1.34, fx: 0.38, fy: 0.42 }], [52.6, { z: 1.5, fx: 0.38, fy: 0.38 }, 'outCubic']] },
    { img: 'timeline.jpg', t0: 52.6, t1: 53.8, cam: [[52.6, { z: 1.5, fx: 0.513, fy: 0.42 }], [53.8, { z: 1.56, fx: 0.513, fy: 0.56 }, 'inOutCubic']] },
    { img: 'stats.jpg', t0: 53.8, t1: 55.6, cam: [[53.8, { z: 1.3, fx: 0.45, fy: 0.38 }], [55.6, { z: 1.52, fx: 0.45, fy: 0.36 }, 'outCubic']] },
  ];
  const items = [
    ['章节', '列表 · 状态 · 字数'],
    ['大纲', '故事时间 · 分卷'],
    ['角色', '档案 · 欲望 · 恐惧'],
    ['关系图', '力导向布局'],
    ['世界地图', '等距投影 · 地点'],
    ['伏笔', '播种 · 暗示 · 回收'],
    ['时间线', '故事时间排序'],
    ['写作统计', '字数 · 习惯 · 成就'],
  ];

  const shotsHtml = shots.map((s, i) => `
      <div id="s5-sh${i}" class="shotfade" style="position:absolute;inset:0;${i === 0 ? '' : 'opacity:0;'}">
        <div class="cam" id="s5-cam${i}"><img class="shot" src="shots/${s.img}"/></div>
      </div>`).join('');

  const itemsHtml = items.map(([title, desc], i) => `
    <div class="libitem" id="li${i}" style="position:relative;height:70px;padding-left:26px;opacity:0;">
      <span class="libbar" id="libar${i}" style="position:absolute;left:0;top:10px;bottom:10px;width:2px;background:#7FC2C6;opacity:0;"></span>
      <div style="display:flex;align-items:baseline;gap:10px;">
        <span class="mono" style="font-size:13px;color:#7FC2C6;letter-spacing:.08em;">0${i + 1}</span>
        <span class="serif" style="font-size:25px;font-weight:600;color:#F1EEE4;letter-spacing:.04em;">${title}</span>
      </div>
      <div style="margin-top:4px;font-size:15px;color:#98A59C;letter-spacing:.04em;padding-left:28px;">${desc}</div>
    </div>`).join('');

  const html = `
  ${headerBlock('s5', '04', '资料库', '设定，不再散落在文档里。', 43.32, { size: 56, w: '1100px' })}
  <div class="wf" id="s5-wf" style="left:104px;top:206px;width:1280px;height:720px;">
    <div class="wf-inner">${shotsHtml}</div>
    <div class="wf-glare"></div>
  </div>
  <div id="s5-list" style="position:absolute;left:1450px;top:236px;width:370px;opacity:0;">
    <div class="mono" style="font-size:13px;letter-spacing:.3em;color:rgba(236,233,223,.42);margin-bottom:18px;">本页内容</div>
    ${itemsHtml}
  </div>`;

  track('s5-wf', [[43.2, { op: 0, x: 40, s: 0.96 }], [44.0, { op: 1, x: 0, s: 1 }, 'outExpo']]);
  opac('s5-list', [[43.4, { op: 0 }], [44.0, { op: 1 }]]);

  shots.forEach((s, i) => {
    cam(`s5-cam${i}`, s.cam, 'outCubic');
    if (i > 0) opac(`s5-sh${i}`, [[s.t0 - 0.04, { op: 0 }], [s.t0 + 0.24, { op: 1 }]]);
  });
  items.forEach((_, i) => {
    const s = shots[i];
    const active = [[s.t0 - 0.05, { op: 0.3 }], [s.t0 + 0.22, { op: 1 }], [s.t1 - 0.06, { op: 1 }], [s.t1 + 0.2, { op: i === shots.length - 1 ? 1 : 0.3 }]];
    track(`li${i}`, active, { type: 'none' });
    opac(`libar${i}`, [[s.t0 - 0.05, { op: 0 }], [s.t0 + 0.18, { op: 1 }], [s.t1 - 0.08, { op: 1 }], [s.t1 + 0.16, { op: 0 }]]);
  });
  return html;
}

/* ------------------------------------------------------------------ */
/* S6 AI 陪写                                                           */
/* ------------------------------------------------------------------ */

function sceneAi() {
  const chipList = [
    ['对话', 55.95, 0.5], ['拆书', 56.4, 0.55], ['续写', 56.85, 0.55], ['灵感', 57.3, 0.6],
    ['抽卡', 61.0, 0.6, 'gold'], ['风格蒸馏', 61.5, 0.6, 'gold'], ['一致性检查', 62.0, 0.6],
    ['技能库', 62.45, 0.6], ['自定义模型', 62.9, 0.6],
  ];
  const chipsHtml = chipList.map(([label, t, d, cls], i) => `<span class="chip ${cls || ''}" id="aic${i}" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>${label}</span>`).join('');

  const html = `
  ${headerBlock('s6', '05', 'AI 陪写', 'AI 陪写，不替你写。', 55.72, { size: 64, w: '940px' })}
  <div style="position:absolute;right:110px;top:88px;width:830px;display:flex;flex-wrap:wrap;justify-content:flex-end;gap:11px;">${chipsHtml}</div>

  <div class="wf" id="s6-wf" style="left:239px;top:196px;width:1442px;height:811px;">
    <div class="wf-inner">
      <div id="s6-sh0" style="position:absolute;inset:0;">
        <div class="cam" id="s6-cam0">
          <img class="shot" src="shots/ai.jpg"/>
          <div class="ring" id="s6-ring" style="left:60px;top:182px;width:878px;height:236px;opacity:0;"></div>
        </div>
      </div>
      <div id="s6-sh1" style="position:absolute;inset:0;opacity:0;">
        <div class="cam" id="s6-cam1">
          <img class="shot" src="shots/assistant-result.jpg"/>
        </div>
      </div>
    </div>
    <div class="wf-glare"></div>
  </div>
  <div id="s6-note" class="chip plain" style="right:110px;top:938px;font-size:20px;opacity:0;"><i class="dot"></i>流式回复 · 工具调用</div>
  <div id="s6-note2" class="chip plain" style="right:110px;top:938px;font-size:20px;opacity:0;"><i class="dot"></i>候选只作参考 · 点「写入」才落笔</div>`;

  chipList.forEach(([label, t, d, cls], i) => pop(`aic${i}`, t, { dur: 0.5, dy: 14, s: 0.86 }));
  track('s6-wf', [[55.6, { op: 0, y: 44, s: 0.95 }], [56.42, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s6-cam0', [
    [55.6, { z: 1.0, fx: 0.5, fy: 0.44 }],
    [57.0, { z: 1.3, fx: 0.6, fy: 0.38 }, 'inOutCubic'],
    [58.4, { z: 1.44, fx: 0.35, fy: 0.355 }, 'inOutCubic'],
    [61.0, { z: 1.52, fx: 0.335, fy: 0.34 }, 'outCubic'],
  ]);
  cam('s6-cam1', [
    [60.95, { z: 1.42, fx: 0.352, fy: 0.35 }],
    [62.6, { z: 1.5, fx: 0.334, fy: 0.36 }, 'inOutCubic'],
    [64.2, { z: 1.5, fx: 0.334, fy: 0.63 }, 'inOutCubic'],
    [66.4, { z: 1.55, fx: 0.323, fy: 0.66 }, 'outCubic'],
  ]);
  opac('s6-sh1', [[60.86, { op: 0 }], [61.14, { op: 1 }]]);
  track('s6-ring', [[58.6, { op: 0, s: 0.985 }], [59.05, { op: 0.55, s: 1 }, 'outCubic'], [60.6, { op: 0.55 }], [60.95, { op: 0 }]], { type: 'none' });
  track('s6-note', [[56.5, { op: 0, y: 12 }], [57.05, { op: 0.96, y: 0 }, 'outExpo'], [60.4, { op: 0.96 }], [60.72, { op: 0 }]], { type: 'none' });
  track('s6-note2', [[61.4, { op: 0, y: 12 }], [61.95, { op: 0.96, y: 0 }, 'outExpo']], { type: 'none' });
  return html;
}

/* ------------------------------------------------------------------ */
/* S7 工具与导出                                                        */
/* ------------------------------------------------------------------ */

function sceneTools() {
  const fmt = ['Markdown', 'HTML', '纯文本', 'PDF', 'DOCX', 'EPUB'];
  const fmtHtml = fmt.map((f, i) => `<span class="chip" id="fmt${i}" style="position:static;font-size:18px;padding:8px 16px;border-radius:12px;"><i class="dot"></i>${f}</span>`).join('');
  const html = `
  ${headerBlock('s7', '06', '工具与导出', '从扫榜到导出，一条链路。', 66.5, { size: 58, w: '1200px' })}
  <div class="wf" id="s7-wf" style="left:110px;top:200px;width:1300px;height:731px;">
    <div class="wf-inner">
      <div id="s7-sh0" style="position:absolute;inset:0;">
        <div class="cam" id="s7-cam0"><img class="shot" src="shots/plugins.jpg"/></div>
      </div>
      <div id="s7-sh1" style="position:absolute;inset:0;opacity:0;">
        <div class="cam" id="s7-cam1"><img class="shot" src="shots/export.jpg"/></div>
      </div>
    </div>
    <div class="wf-glare"></div>
  </div>
  <div style="position:absolute;left:1464px;top:238px;width:356px;">
    <div id="s7-blkA">
      <div id="s7-a0" class="serif" style="font-size:54px;font-weight:800;color:#F4F1E7;letter-spacing:.04em;white-space:nowrap;">26 个插件</div>
      <div id="s7-a1" style="margin-top:14px;font-size:21px;line-height:1.85;color:#B9C4BC;">按写作模式拆分，<br/>隔离箱运行，按需挂载。</div>
      <div style="margin-top:26px;display:flex;flex-direction:column;gap:12px;align-items:flex-start;">
        <span class="chip" id="s7-a2" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>扫榜 · 四站榜单</span>
        <span class="chip" id="s7-a3" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>联网搜索 · 找资料</span>
        <span class="chip" id="s7-a4" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>发布中心</span>
      </div>
    </div>
    <div id="s7-blkB" style="position:absolute;left:0;top:0;width:356px;">
      <div id="s7-b0" class="serif" style="font-size:54px;font-weight:800;color:#F4F1E7;letter-spacing:.04em;white-space:nowrap;">整书导出</div>
      <div id="s7-b1" style="margin-top:14px;font-size:21px;line-height:1.85;color:#B9C4BC;">按章导出文件夹，<br/>或打包完整项目数据。</div>
      <div id="s7-b2" style="margin-top:26px;display:flex;flex-wrap:wrap;gap:10px;">${fmtHtml}</div>
      <div style="margin-top:16px;display:flex;flex-direction:column;gap:12px;align-items:flex-start;">
        <span class="chip gold" id="s7-b3" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>按章导出 · ZIP</span>
        <span class="chip gold" id="s7-b4" style="position:static;font-size:19px;padding:9px 18px;"><i class="dot"></i>完整数据 · .yanzhou.json</span>
      </div>
    </div>
  </div>`;

  track('s7-wf', [[66.4, { op: 0, x: 44, s: 0.96 }], [67.2, { op: 1, x: 0, s: 1 }, 'outExpo']]);
  cam('s7-cam0', [
    [66.4, { z: 1.75, fx: 0.55, fy: 0.27 }],
    [69.6, { z: 1.95, fx: 0.55, fy: 0.31 }, 'outCubic'],
  ]);
  cam('s7-cam1', [
    [69.55, { z: 2.1, fx: 0.19, fy: 0.17 }],
    [70.7, { z: 2.2, fx: 0.19, fy: 0.2 }, 'inOutCubic'],
    [72.4, { z: 2.2, fx: 0.19, fy: 0.56 }, 'inOutCubic'],
    [73.8, { z: 2.28, fx: 0.19, fy: 0.6 }, 'outCubic'],
  ]);
  track('s7-sh1', [[69.5, { op: 0 }], [69.82, { op: 1 }]]);

  // Block A 进入/退出
  ['s7-a0', 's7-a1'].forEach((id, i) => fadeUp(id, 66.6 + i * 0.14, { dur: 0.7, dy: 22, out: 69.35 }));
  ['s7-a2', 's7-a3', 's7-a4'].forEach((id, i) => { pop(id, 67.0 + i * 0.16, { dur: 0.5, dy: 14, s: 0.86 }); opac(id, [[69.35, { op: 1 }], [69.65, { op: 0 }]]); });
  // Block B 进入
  ['s7-b0', 's7-b1'].forEach((id, i) => fadeUp(id, 69.75 + i * 0.14, { dur: 0.7, dy: 22 }));
  ['fmt0', 'fmt1', 'fmt2', 'fmt3', 'fmt4', 'fmt5'].forEach((id, i) => pop(id, 70.2 + i * 0.07, { dur: 0.45, dy: 12, s: 0.86 }));
  ['s7-b3', 's7-b4'].forEach((id, i) => pop(id, 70.75 + i * 0.14, { dur: 0.5, dy: 14, s: 0.86 }));
  return html;
}

/* ------------------------------------------------------------------ */
/* S8 桌面与本地                                                        */
/* ------------------------------------------------------------------ */

function sceneDesktop() {
  const lines = [
    ['数据在你自己机器上', 'data/novelmuse.db · 每个项目独立库'],
    ['不用登录，也不限次', '没有账号，没有额度，打开就写'],
    ['离线可用，随时备份', '启动自动备份主库，误删也能找回'],
  ];
  const linesHtml = lines.map(([a, b], i) => `
    <div id="dt-l${i}" style="margin-bottom:26px;">
      <div class="serif" style="font-size:50px;font-weight:700;letter-spacing:.05em;color:#F4F1E7;white-space:nowrap;">${chars(a, { t: 76.25 + i * 0.78, stagger: 0.035, dur: 0.55, dy: 20, blur: 5, prefix: `dt${i}` })}</div>
      <div id="dt-s${i}" style="margin-top:8px;font-size:20px;letter-spacing:.05em;color:#96A39A;">${b}</div>
    </div>`).join('');

  const tree = [
    'NovelMuse/',
    '├─ data/novelmuse.db',
    '├─ data/projects/*.db',
    '├─ backups/db/novelmuse-20261215.db',
    '└─ logs/',
  ];
  const treeHtml = tree.map((l, i) => `<div id="dt-t${i}" class="mono" style="font-size:19px;line-height:1.72;color:${i === 0 ? '#DCE4DD' : i === 3 ? '#8FD0D2' : '#9DAEA4'};white-space:pre;">${esc(l)}</div>`).join('');

  const html = `
  ${headerBlock('s8', '07', '桌面与本地', '本地优先，装进桌面。', 73.96, { size: 58, w: '1000px' })}

  <div id="dt-big" style="position:absolute;left:104px;top:274px;display:flex;align-items:baseline;gap:18px;">
    <span id="dt-num" class="serif" style="font-size:300px;font-weight:900;line-height:.95;letter-spacing:-.02em;color:#F5F2E8;display:inline-block;">62</span>
    <span id="dt-unit" class="serif" style="font-size:96px;font-weight:800;color:#7FC2C6;letter-spacing:.04em;display:inline-block;">MB</span>
  </div>
  <div id="dt-cap" style="position:absolute;left:112px;top:606px;font-size:27px;letter-spacing:.1em;color:#C3CCC4;">Tauri 2 桌面版 · 安装包</div>
  <div style="position:absolute;left:112px;top:670px;display:flex;gap:12px;">
    <span class="chip" id="dt-c0" style="position:static;font-size:18px;padding:9px 17px;"><i class="dot"></i>Windows x64</span>
    <span class="chip" id="dt-c1" style="position:static;font-size:18px;padding:9px 17px;"><i class="dot"></i>原生 Rust 后端</span>
    <span class="chip" id="dt-c2" style="position:static;font-size:18px;padding:9px 17px;"><i class="dot"></i>离线可用</span>
  </div>
  <div id="dt-file" style="position:absolute;left:112px;top:742px;width:680px;height:232px;border-radius:20px;background:rgba(14,22,19,.78);border:1px solid rgba(236,233,223,.16);box-shadow:0 24px 60px rgba(0,0,0,.4);padding:20px 28px;opacity:0;">
    <div style="display:flex;align-items:center;gap:10px;margin-bottom:6px;">
      <i style="width:9px;height:9px;border-radius:50%;background:#6FB3B7;box-shadow:0 0 12px #6FB3B7;"></i>
      <span class="mono" style="font-size:13px;letter-spacing:.26em;color:#8FA097;">LOCAL DATA · 本机数据目录</span>
    </div>
    <div id="dt-trees">${treeHtml}</div>
  </div>

  <div style="position:absolute;left:960px;top:270px;width:860px;">
    ${linesHtml}
  </div>`;

  track('dt-num', [[74.55, { op: 0, s: 1.35, blur: 18 }], [75.5, { op: 1, s: 1, blur: 0 }, 'outExpo']]);
  track('dt-unit', [[74.75, { op: 0, x: -16 }], [75.6, { op: 1, x: 0 }, 'outExpo']]);
  fadeUp('dt-cap', 75.15, { dur: 0.7, dy: 16 });
  ['dt-c0', 'dt-c1', 'dt-c2'].forEach((id, i) => pop(id, 75.5 + i * 0.12, { dur: 0.5, dy: 14, s: 0.86 }));
  fadeUp('dt-file', 76.05, { dur: 0.8, dy: 26 });
  tree.forEach((_, i) => fadeUp(`dt-t${i}`, 76.35 + i * 0.13, { dur: 0.55, dy: 0, dx: -16 }));
  ['dt-s0', 'dt-s1', 'dt-s2'].forEach((id, i) => fadeUp(id, 76.85 + i * 0.78, { dur: 0.65, dy: 12 }));
  return html;
}

/* ------------------------------------------------------------------ */
/* S9 片尾                                                              */
/* ------------------------------------------------------------------ */

const STAR_SVG = (size = 34, color = '#1A211B') => `<svg width="${size}" height="${size}" viewBox="0 0 24 24" style="display:block;"><path fill="${color}" d="M12 2.6l2.9 6.05 6.6.9-4.8 4.62 1.18 6.56L12 17.6 6.12 20.73 7.3 14.17 2.5 9.55l6.6-.9L12 2.6z"/></svg>`;

function sceneOutro() {
  const html = `
  <div class="paper-bg"></div>
  <svg width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;">
    <g fill="#20261F" opacity="0.06">
      <path d="M0 990 C 280 944 470 974 700 930 C 930 886 1120 954 1340 918 C 1560 882 1770 930 1920 898 L1920 1080 L0 1080 Z"/>
    </g>
    <g fill="#20261F" opacity="0.04">
      <path d="M0 1036 C 320 996 540 1026 800 994 C 1060 962 1280 1012 1520 982 C 1700 958 1830 972 1920 960 L1920 1080 L0 1080 Z"/>
    </g>
    <circle id="enso2" cx="960" cy="330" r="238" fill="none" stroke="#20261F" stroke-opacity="0.13" stroke-width="3" stroke-linecap="round" stroke-dasharray="1496" stroke-dashoffset="1496"/>
  </svg>
  <div id="out-title" class="brush" style="position:absolute;left:0;top:176px;width:1920px;text-align:center;font-size:196px;line-height:1.1;letter-spacing:.08em;color:#1D241E;white-space:nowrap;">
    ${chars('砚舟', { t: 82.15, stagger: 0.14, dur: 0.75, dy: 30, blur: 12, s: 1.04, prefix: 'ot1' })}
  </div>
  <div id="out-seal" style="position:absolute;left:1134px;top:342px;width:58px;height:58px;border-radius:9px;background:#A64B41;color:#F7F2E8;font-family:'Noto Serif SC',serif;font-weight:700;font-size:26px;display:flex;align-items:center;justify-content:center;box-shadow:0 8px 18px rgba(166,75,65,.28);">砚</div>
  <div id="out-slogan" class="serif" style="position:absolute;left:0;top:438px;width:1920px;text-align:center;font-size:54px;font-weight:600;letter-spacing:.16em;color:#28302A;padding-left:.16em;white-space:nowrap;">
    ${chars('以笔为舟，写完你的故事。', { t: 82.72, stagger: 0.065, dur: 0.62, dy: 24, blur: 6, prefix: 'ot2' })}
  </div>
  <div id="out-line" style="position:absolute;left:900px;top:538px;width:120px;height:2px;background:linear-gradient(90deg, rgba(47,106,112,0), #2F6A70 20%, #2F6A70 80%, rgba(47,106,112,0));"></div>

  <div id="out-card" style="position:absolute;left:410px;top:598px;width:1100px;height:156px;border-radius:26px;background:#121915;box-shadow:0 34px 80px rgba(20,26,22,.42), inset 0 1px 0 rgba(255,255,255,.08);display:flex;align-items:center;padding:0 38px 0 34px;gap:26px;">
    <div style="width:86px;height:86px;border-radius:22px;background:rgba(208,172,106,.14);border:1px solid rgba(208,172,106,.4);display:flex;align-items:center;justify-content:center;flex:none;">
      <div id="out-star" style="transform-origin:50% 50%;">${STAR_SVG(46, '#E3BE7D')}</div>
    </div>
    <div style="flex:1;min-width:0;">
      <div class="mono" style="font-size:13px;letter-spacing:.3em;color:#8FA097;margin-bottom:8px;">OPEN SOURCE · GITHUB</div>
      <div class="mono" style="font-size:35px;letter-spacing:.02em;color:#F4F1E7;white-space:nowrap;">github.com/hemppp/yanzhou</div>
    </div>
    <div id="out-btn" style="flex:none;height:72px;padding:0 34px;border-radius:999px;background:linear-gradient(120deg,#E0BA76,#C99E55);color:#1A211B;display:flex;align-items:center;gap:12px;font-size:26px;font-weight:700;letter-spacing:.04em;box-shadow:0 14px 30px rgba(201,158,85,.35);white-space:nowrap;">
      <span id="out-btn-star" style="display:flex;transform-origin:50% 50%;">${STAR_SVG(26, '#1A211B')}</span>去 GitHub 点个 Star
    </div>
  </div>
  <div id="out-foot" style="position:absolute;left:0;top:790px;width:1920px;text-align:center;font-size:19px;letter-spacing:.30em;color:#7E857C;padding-left:.30em;white-space:nowrap;">本地优先 · 开源 · 62 MB · 无需登录 · 不限次</div>
  <div id="out-stat" class="mono" style="position:absolute;left:0;top:842px;width:1920px;text-align:center;font-size:15px;letter-spacing:.2em;color:#A7ADA4;">+ Star · Fork · Issue 都欢迎</div>
  <div id="out-credit" class="serif" style="position:absolute;left:0;top:896px;width:1920px;text-align:center;font-size:18px;font-weight:500;letter-spacing:.26em;color:#8B9188;padding-left:.26em;white-space:nowrap;">本视频由 DeepSeek 全程制作</div>`;

  track('out-seal', [[83.3, { op: 0, s: 1.8, rot: -14 }], [83.52, { op: 1, s: 1, rot: -5 }, 'outExpo'], [83.6, { s: 0.93 }], [83.72, { s: 1 }, 'outBack']]);
  track('out-line', [[83.0, { op: 0, s: 0.15 }], [83.6, { op: 1, s: 1 }, 'outExpo']]);
  track('out-card', [[86.98, { op: 0, y: 40, s: 0.95 }], [87.7, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  track('out-btn', [[87.55, { op: 0, s: 0.86 }], [88.1, { op: 1, s: 1 }, 'outBack'], [88.5, { s: 1 }], [88.62, { s: 1.06 }, 'outBack'], [88.85, { s: 1 }], [89.35, { s: 1 }], [89.47, { s: 1.06 }, 'outBack'], [89.7, { s: 1 }]]);
  track('out-btn-star', [[88.45, { rot: 0, s: 1 }], [88.65, { rot: -18, s: 1.25 }, 'outBack'], [88.95, { rot: 0, s: 1 }, 'outCubic'], [89.42, { rot: 0, s: 1 }], [89.62, { rot: -18, s: 1.25 }, 'outBack'], [89.92, { rot: 0, s: 1 }, 'outCubic'], [90.2, { rot: -10, s: 1.15 }, 'outBack'], [90.5, { rot: 0, s: 1 }, 'outCubic']]);
  track('out-star', [[87.4, { rot: 0, s: 1 }], [88.3, { rot: 12, s: 1.08 }, 'outBack'], [88.8, { rot: 0, s: 1 }], [89.3, { rot: 12, s: 1.08 }, 'outBack'], [89.8, { rot: 0, s: 1 }]]);
  fadeUp('out-foot', 83.35, { dur: 0.8, dy: 14 });
  fadeUp('out-stat', 88.15, { dur: 0.8, dy: 10 });
  fadeUp('out-credit', 88.45, { dur: 0.85, dy: 8 });
  return html;
}

/* ------------------------------------------------------------------ */
/* 组装                                                                 */
/* ------------------------------------------------------------------ */

const sceneDefs = [
  ['s0', T.hook, sceneHook(), { fadeIn: 0.45, fadeOut: 0.4 }],
  ['s1', T.brand, sceneBrand(), { fadeIn: 0.04, fadeOut: 0.5 }],
  ['s2', T.shelf, sceneShelf(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s3', T.editor, sceneEditor(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s4', T.pose, scenePose(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s5', T.lib, sceneLib(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s6', T.ai, sceneAi(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s7', T.tools, sceneTools(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s8', T.desktop, sceneDesktop(), { fadeIn: 0.35, fadeOut: 0.001 }],
  ['s9', T.outro, sceneOutro(), { fadeIn: 0.04, fadeOut: 0.001 }],
];

const scenesHtml = sceneDefs.map(([id, [t0, t1], html], i) => `<div class="scene" id="${id}" style="z-index:${2 + i};">${html}</div>`).join('\n');
const scenesMeta = sceneDefs.map(([id, [t0, t1], , opts]) => ({ id, t0, t1, ...opts }));

track('chrome', [[T.shelf[0] - 0.05, { op: 0 }], [T.shelf[0] + 0.65, { op: 1 }], [T.outro[0] - 0.05, { op: 1 }], [T.outro[0] + 0.4, { op: 0 }]], { type: 'none' });

// 自定义控制器：墨圈绘制 / 纸面揭幕
const extraJs = `
window.__promoCustom = function(t) {
  const en0 = document.getElementById('enso0');
  if (en0) {
    const len = 2262;
    const p = ease('outCubic', (t - 0.5) / 2.4);
    en0.setAttribute('stroke-dashoffset', (len * (1 - 0.92 * p)).toFixed(1));
    en0.setAttribute('transform', 'rotate(' + (-90 + t * 0.6).toFixed(2) + ' 960 470)');
  }
  const en1 = document.getElementById('enso1');
  if (en1) {
    const len = 1998;
    const p = ease('inOutCubic', (t - 11.25) / 1.8);
    en1.setAttribute('stroke-dashoffset', (len * (1 - 0.9 * p)).toFixed(1));
    en1.setAttribute('transform', 'rotate(' + (-96 + p * 12).toFixed(2) + ' 960 468)');
  }
  const en2 = document.getElementById('enso2');
  if (en2) {
    const len = 1496;
    const p = ease('inOutCubic', (t - 82.15) / 1.6);
    en2.setAttribute('stroke-dashoffset', (len * (1 - 0.88 * p)).toFixed(1));
    en2.setAttribute('transform', 'rotate(' + (-100 + p * 16).toFixed(2) + ' 960 330)');
  }
  const s1 = document.getElementById('s1');
  if (s1) {
    if (t >= 10.9 && t < 12.15) {
      const p = ease('outCubic', (t - 10.9) / 1.08);
      s1.style.clipPath = 'circle(' + (p * 1400).toFixed(1) + 'px at 960px 512px)';
    } else s1.style.clipPath = 'none';
  }
  const s9 = document.getElementById('s9');
  if (s9) {
    if (t >= 82.0 && t < 83.05) {
      const p = ease('inOutQuint', (t - 82.0) / 0.95);
      s9.style.clipPath = 'inset(' + ((1 - p) * 100).toFixed(2) + '% 0 0 0)';
    } else s9.style.clipPath = 'none';
  }
};
`;

const html = renderPage({
  title: '砚舟 · 宣传片 v2',
  duration: DURATION,
  scenesHtml,
  tracks: Array.from(tracks.values()),
  scenesMeta,
  chapters,
  extraJs,
});

const out = path.join(OUT_DIR, 'yanzhou-promo-v2.html');
fs.writeFileSync(out, html, 'utf8');
console.log(`[promo-v2] ${path.relative(ROOT, out)} (${(Buffer.byteLength(html) / 1024).toFixed(1)} KB, ${tracks.size} tracks, ${DURATION}s)`);

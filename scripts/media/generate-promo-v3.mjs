#!/usr/bin/env node
/**
 * 砚舟 · 宣传片 v3（约 92.6 秒，1.4.6 实机界面 + 聚焦手法 + 曼波配音 + 原创配乐）。
 *
 * 内容：AI 对话技能库 → 章节修改提案（红绿对照）→ 分屏写作对比 → 实机写作（ghost 预判）
 *       → 专注模式 → 本地桌面；全程以「聚焦」聚光灯框突出当前操作区域。
 *
 * 产物：release/promo/v3/yanzhou-promo-v3.html
 * 依赖：release/promo/v3/shots/*.jpg（capture-v3.mjs 产出，1920×1080 逻辑视口 2x DPR）
 *       release/promo/v3/fonts/yz-brush.woff2（从 v2 复制）。
 *
 * 用法：node scripts/media/generate-promo-v3.mjs
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { renderPage } from './promo-v2-engine.mjs';
import { DURATION, T, chapters, VOICE, OUTRO } from './promo-v3-timeline.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'release', 'promo', 'v3');
const V2_FONTS = path.join(ROOT, 'release', 'promo', 'v2', 'fonts');
fs.mkdirSync(path.join(OUT_DIR, 'fonts'), { recursive: true });
for (const f of fs.readdirSync(V2_FONTS)) {
  const dst = path.join(OUT_DIR, 'fonts', f);
  if (!fs.existsSync(dst)) fs.copyFileSync(path.join(V2_FONTS, f), dst);
}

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
const STAR_SVG = (size = 34, color = '#1A211B') => `<svg width="${size}" height="${size}" viewBox="0 0 24 24" style="display:block;"><path fill="${color}" d="M12 2.6l2.9 6.05 6.6.9-4.8 4.62 1.18 6.56L12 17.6 6.12 20.73 7.3 14.17 2.5 9.55l6.6-.9L12 2.6z"/></svg>`;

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

/** 应用窗口（1440×810 @ 240,200），内部 .cam 负责缩放/平移 */
function appWindow(id, shotsHtml, extraInside = '') {
  return `
  <div class="wf" id="${id}-wf" style="left:240px;top:200px;width:1440px;height:810px;">
    <div class="wf-inner">
      <div class="cam" id="${id}-cam">
        ${shotsHtml}
        ${extraInside}
      </div>
    </div>
    <div class="wf-glare"></div>
  </div>`;
}

/* ------------------------------------------------------------------ */
/* 聚焦（聚光灯）条目：图像空间坐标 [x,y,w,h]，随相机换算到舞台坐标     */
/* ------------------------------------------------------------------ */

const FOCUS = [];
function focus(t0, t1, camId, rect, label, dim = 0.8) {
  FOCUS.push({ t0: +t0.toFixed(3), t1: +t1.toFixed(3), cam: camId, rect, label, dim });
}

/* ------------------------------------------------------------------ */
/* S0 冷开场                                                            */
/* ------------------------------------------------------------------ */

function sceneHook() {
  const [t0, t1] = T.hook;
  const html = `
  <div style="position:absolute;inset:0;background:radial-gradient(60% 52% at 50% 44%, rgba(95,168,172,.10), rgba(0,0,0,0) 70%);"></div>
  <svg width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;">
    <circle id="enso0" cx="960" cy="500" r="360" fill="none" stroke="rgba(236,233,223,0.085)" stroke-width="2" stroke-linecap="round" stroke-dasharray="2262" stroke-dashoffset="2262"/>
  </svg>
  <div id="hk-wrap" style="position:absolute;left:0;top:0;width:1920px;height:1080px;">
    <div id="hk-line1" class="serif" style="position:absolute;left:0;top:268px;width:1920px;text-align:center;font-size:64px;font-weight:500;letter-spacing:.14em;color:#B7C4BB;">
      ${chars('写小说最怕什么？', { t: t0 + 0.5, stagger: 0.07, dur: 0.62, dy: 22, blur: 6, prefix: 'hk1' })}
    </div>
    <div id="hk-line2" class="serif" style="position:absolute;left:0;top:396px;width:1920px;text-align:center;font-size:112px;font-weight:900;letter-spacing:.05em;color:#F5F2E8;white-space:nowrap;">
      ${chars('不是没灵感，', { t: t0 + 1.90, stagger: 0.075, dur: 0.72, dy: 46, blur: 10, prefix: 'hk2' })}
    </div>
    <div id="hk-line3" class="serif" style="position:absolute;left:0;top:584px;width:1920px;text-align:center;font-size:104px;font-weight:800;letter-spacing:.08em;color:#F5F2E8;white-space:nowrap;">
      ${chars('是改到一半，', { t: t0 + 2.95, stagger: 0.08, dur: 0.66, dy: 34, blur: 8, prefix: 'hk3' })}
    </div>
    <div id="hk-line4" class="serif" style="position:absolute;left:0;top:736px;width:1920px;text-align:center;font-size:104px;font-weight:900;letter-spacing:.08em;color:#E7C183;white-space:nowrap;">
      ${chars('自己都拿不准。', { t: t0 + 4.05, stagger: 0.085, dur: 0.7, dy: 40, blur: 10, prefix: 'hk4' })}
    </div>
  </div>`;
  track('hk-wrap', [[t0, { y: 0, s: 1 }], [t1, { y: -18, s: 1.02 }, 'linear']]);
  return html;
}

/* ------------------------------------------------------------------ */
/* S1 品牌                                                              */
/* ------------------------------------------------------------------ */

function sceneBrand() {
  const [t0, t1] = T.brand;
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
    ${chars('砚舟', { t: t0 + 0.35, stagger: 0.14, dur: 0.82, dy: 36, blur: 14, s: 1.05, prefix: 'bd1' })}
  </div>
  <div id="brand-seal" style="position:absolute;left:1212px;top:530px;width:82px;height:82px;border-radius:12px;background:#A64B41;color:#F7F2E8;font-family:'Noto Serif SC',serif;font-weight:700;font-size:36px;display:flex;align-items:center;justify-content:center;box-shadow:0 10px 24px rgba(166,75,65,.30);">砚</div>
  <div id="brand-rule" style="position:absolute;left:880px;top:680px;width:160px;height:2px;background:linear-gradient(90deg, rgba(47,106,112,0), #2F6A70 18%, #2F6A70 82%, rgba(47,106,112,0));"></div>
  <div id="brand-sub" class="serif" style="position:absolute;left:0;top:716px;width:1920px;text-align:center;font-size:46px;font-weight:600;letter-spacing:.30em;color:#2F6A70;padding-left:.30em;white-space:nowrap;">本地优先的小说写作台</div>
  <div id="brand-ver" class="mono" style="position:absolute;left:0;top:806px;width:1920px;display:flex;justify-content:center;">
    <span style="display:inline-flex;align-items:center;gap:10px;padding:8px 20px;border-radius:999px;border:1px solid rgba(47,106,112,.38);background:rgba(47,106,112,.07);font-size:19px;letter-spacing:.14em;color:#2F6A70;">V1.4.6<span style="width:1px;height:14px;background:rgba(47,106,112,.35)"></span><span style="letter-spacing:.34em;color:#5E7C7B;">LOCAL-FIRST · TAURI 2 · 62 MB</span></span>
  </div>
  <div id="brand-mono" class="mono" style="position:absolute;left:0;top:872px;width:1920px;text-align:center;font-size:15px;letter-spacing:.46em;color:#8B9188;padding-left:.46em;white-space:nowrap;">YANZHOU · WRITE YOUR STORY</div>`;

  track('brand-title', [[t0, { y: 0, s: 1 }], [t1, { y: -8, s: 1.015 }, 'linear']]);
  track('brand-seal', [[t0 + 1.05, { op: 0, s: 1.9, rot: -16 }], [t0 + 1.25, { op: 1, s: 1.0, rot: -5 }, 'outExpo'], [t0 + 1.32, { s: 0.93 }], [t0 + 1.45, { s: 1.0 }, 'outBack']]);
  track('brand-rule', [[t0 + 0.95, { op: 0, s: 0.15 }], [t0 + 1.48, { op: 1, s: 1 }, 'outExpo']]);
  fadeUp('brand-sub', t0 + 2.50, { dur: 0.9, dy: 20, blur: 4 });
  fadeUp('brand-ver', t0 + 0.80, { dur: 0.8, dy: 12 });
  fadeUp('brand-mono', t0 + 2.90, { dur: 0.85, dy: 10 });
  return html;
}

/* ------------------------------------------------------------------ */
/* S2 分屏写作                                                          */
/* ------------------------------------------------------------------ */

function sceneSplit() {
  const [t0, t1] = T.split;
  const html = `
  ${headerBlock('s2', '01', '分屏写作', '正文和 AI，并排。', t0 + 0.12, { size: 60 })}
  ${appWindow('s2', `<img class="shot" src="shots/ai-open.jpg"/>
        <img class="shot" id="s2-i2" src="shots/ai-stream.jpg" style="opacity:0"/>`)}`;

  track('s2-wf', [[t0, { op: 0, y: 46, s: 0.96 }], [t0 + 0.85, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  opac('s2-i2', [[t0 + 2.35, { op: 0 }], [t0 + 2.65, { op: 1 }]]);
  cam('s2-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 1.45, { z: 1.55, fx: 0.33, fy: 0.46 }, 'inOutCubic'],
    [t0 + 2.45, { z: 1.55, fx: 0.33, fy: 0.46 }, 'linear'],
    [t0 + 3.6, { z: 1.55, fx: 0.67, fy: 0.39 }, 'inOutCubic'],
    [t1, { z: 1.62, fx: 0.67, fy: 0.39 }, 'outCubic'],
  ]);
  focus(t0 + 0.85, t0 + 2.45, 's2-cam', [230, 150, 590, 700], '聚焦 · 正文');
  focus(t0 + 2.45, t1, 's2-cam', [985, 96, 910, 190], '聚焦 · AI 对话');
  return html;
}

/* ------------------------------------------------------------------ */
/* S3 AI 技能                                                           */
/* ------------------------------------------------------------------ */

function sceneSkills() {
  const [t0, t1] = T.skills;
  const pB = t0 + 7.45; // 技能列表滚到底（skill-picker-2）——「二十二个技能」
  const pC = t0 + 10.15; // 激活「对白打磨师」（skill-active）——「选『对白打磨师』」
  const pD = t0 + 11.60; // 写下指令（skill-prompt）——「再让它把第一章的对白打磨一遍」
  const pE = t0 + 12.75; // 流式回复（ai-stream）
  const shots = `
        <img class="shot" src="shots/skill-picker.jpg"/>
        <img class="shot" id="s3-i2" src="shots/skill-picker-2.jpg" style="opacity:0"/>
        <img class="shot" id="s3-i3" src="shots/skill-active.jpg" style="opacity:0"/>
        <img class="shot" id="s3-i4" src="shots/skill-prompt.jpg" style="opacity:0"/>
        <img class="shot" id="s3-i5" src="shots/ai-stream.jpg" style="opacity:0"/>`;
  const html = `
  ${headerBlock('s3', '02', 'AI 技能', '点一下，激活一个技能。', t0 + 0.12, { size: 60 })}
  ${appWindow('s3', shots)}`;

  track('s3-wf', [[t0, { op: 0, y: 46, s: 0.96 }], [t0 + 0.85, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s3-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 0.95, { z: 1.38, fx: 0.6377, fy: 0.52 }, 'inOutCubic'],
    [pB - 0.15, { z: 1.38, fx: 0.6377, fy: 0.52 }, 'linear'],
    [pB + 0.65, { z: 1.42, fx: 0.6377, fy: 0.56 }, 'inOutCubic'],
    [pC - 0.15, { z: 1.42, fx: 0.6377, fy: 0.56 }, 'linear'],
    [pC + 0.8, { z: 1.9, fx: 0.737, fy: 0.737 }, 'inOutCubic'],
    [pE - 0.15, { z: 1.9, fx: 0.737, fy: 0.737 }, 'linear'],
    [pE + 0.75, { z: 1.9, fx: 0.737, fy: 0.263 }, 'inOutCubic'],
    [t1, { z: 1.96, fx: 0.737, fy: 0.263 }, 'outCubic'],
  ]);
  opac('s3-i2', [[pB - 0.12, { op: 0 }], [pB + 0.12, { op: 1 }]]);
  opac('s3-i3', [[pC - 0.12, { op: 0 }], [pC + 0.12, { op: 1 }]]);
  opac('s3-i4', [[pD - 0.12, { op: 0 }], [pD + 0.12, { op: 1 }]]);
  opac('s3-i5', [[pE - 0.12, { op: 0 }], [pE + 0.12, { op: 1 }]]);

  focus(t0 + 1.5, pB, 's3-cam', [1214, 172, 460, 776], '聚焦 · 一整座技能库');
  focus(pB, pC, 's3-cam', [1214, 172, 460, 776], '聚焦 · 二十二个技能，点一下激活');
  focus(pC, pD, 's3-cam', [988, 920, 926, 108], '聚焦 · 已激活「对白打磨师」');
  focus(pD, pE, 's3-cam', [988, 920, 926, 108], '聚焦 · 写下指令');
  focus(pE, t1, 's3-cam', [985, 165, 455, 100], '聚焦 · 流式回复');
  return html;
}

/* ------------------------------------------------------------------ */
/* S4 修改提案                                                          */
/* ------------------------------------------------------------------ */

function sceneProposal() {
  const [t0, t1] = T.proposal;
  const qA = t0 + 10.75; // 确认替换 → 提案已写入章节（accepted-toast）——「才会写进正文」
  const qB = qA + 1.45;  // 切到 accepted-editor——「落不落笔，你说了算」
  const shots = `
        <img class="shot" src="shots/proposal-full.jpg"/>
        <img class="shot" id="s4-i2" src="shots/accepted-toast.jpg" style="opacity:0"/>
        <img class="shot" id="s4-i3" src="shots/accepted-editor.jpg" style="opacity:0"/>`;
  const html = `
  ${headerBlock('s4', '03', '修改提案', '改稿先出提案，红绿对照。', t0 + 0.12, { size: 60 })}
  ${appWindow('s4', shots)}`;

  track('s4-wf', [[t0, { op: 0, y: 46, s: 0.96 }], [t0 + 0.85, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s4-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 0.7, { z: 1.0, fx: 0.5, fy: 0.5 }, 'linear'],
    [t0 + 2.0, { z: 1.55, fx: 0.36, fy: 0.45 }, 'inOutCubic'],
    [t0 + 4.5, { z: 1.55, fx: 0.36, fy: 0.45 }, 'linear'],
    [t0 + 5.7, { z: 1.55, fx: 0.64, fy: 0.45 }, 'inOutCubic'],
    [t0 + 6.3, { z: 1.55, fx: 0.64, fy: 0.45 }, 'linear'],
    [t0 + 7.2, { z: 2.4, fx: 0.59, fy: 0.47 }, 'inOutCubic'],
    [t0 + 8.8, { z: 2.4, fx: 0.59, fy: 0.47 }, 'linear'],
    [t0 + 9.5, { z: 1.15, fx: 0.5, fy: 0.5 }, 'inOutCubic'],
    [t0 + 9.9, { z: 1.15, fx: 0.5, fy: 0.5 }, 'linear'],
    [t0 + 10.55, { z: 1.9, fx: 0.6, fy: 0.72 }, 'inOutCubic'],
    [qA - 0.05, { z: 1.9, fx: 0.6, fy: 0.72 }, 'linear'],
    [qA, { z: 1.0, fx: 0.5, fy: 0.5 }, 'linear'],
    [qA + 1.4, { z: 1.0, fx: 0.5, fy: 0.5 }, 'linear'],
    [qA + 2.2, { z: 1.25, fx: 0.42, fy: 0.52 }, 'inOutCubic'],
    [t1, { z: 1.3, fx: 0.42, fy: 0.52 }, 'outCubic'],
  ]);
  opac('s4-i2', [[qA - 0.14, { op: 0 }], [qA + 0.1, { op: 1 }]]);
  opac('s4-i3', [[qB - 0.14, { op: 0 }], [qB + 0.14, { op: 1 }]]);

  focus(t0 + 1.4, t0 + 4.5, 's4-cam', [432, 322, 556, 486], '聚焦 · 原稿（一个字没动）');
  focus(t0 + 4.5, t0 + 6.3, 's4-cam', [980, 322, 556, 486], '聚焦 · 修改稿（绿标为新增）');
  focus(t0 + 6.3, t0 + 9.55, 's4-cam', [1024, 482, 238, 46], '聚焦 · 新增一句「谁？」');
  focus(t0 + 9.55, qA, 's4-cam', [1441, 823, 84, 46], '聚焦 · 确认替换');
  focus(qA, qB, 's4-cam', [1570, 1026, 334, 44], '聚焦 · 提案已写入章节');
  focus(qB, t1, 's4-cam', [240, 470, 580, 130], '聚焦 · 正文同步更新');
  return html;
}

/* ------------------------------------------------------------------ */
/* S5 分屏对比                                                          */
/* ------------------------------------------------------------------ */

function sceneDiff() {
  const [t0, t1] = T.diff;
  const r0 = t0 + 5.6; // 下一处 → diff-split-2——「点『下一处』」
  const r1 = t0 + 6.6; // 下一处 → diff-split-3——「逐个跳过去看」
  const shots = `
        <img class="shot" src="shots/diff-split.jpg"/>
        <img class="shot" id="s5-i2" src="shots/diff-split-2.jpg" style="opacity:0"/>
        <img class="shot" id="s5-i3" src="shots/diff-split-3.jpg" style="opacity:0"/>`;
  const html = `
  ${headerBlock('s5', '04', '分屏对比', '整章对照，逐处跳转。', t0 + 0.12, { size: 60 })}
  ${appWindow('s5', shots)}`;

  track('s5-wf', [[t0, { op: 0, y: 46, s: 0.96 }], [t0 + 0.85, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s5-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 0.7, { z: 1.0, fx: 0.5, fy: 0.5 }, 'linear'],
    [t0 + 1.7, { z: 1.3, fx: 0.3846, fy: 0.3846 }, 'inOutCubic'],
    [t0 + 3.0, { z: 1.3, fx: 0.3846, fy: 0.3846 }, 'linear'],
    [t0 + 4.0, { z: 1.45, fx: 0.5, fy: 0.6 }, 'inOutCubic'],
    [r0, { z: 1.45, fx: 0.5, fy: 0.6 }, 'linear'],
    [r0 + 0.7, { z: 1.45, fx: 0.5, fy: 0.655 }, 'inOutCubic'],
    [r1, { z: 1.45, fx: 0.5, fy: 0.655 }, 'linear'],
    [r1 + 0.7, { z: 1.5, fx: 0.5, fy: 0.655 }, 'inOutCubic'],
    [t1, { z: 1.55, fx: 0.5, fy: 0.655 }, 'outCubic'],
  ]);
  opac('s5-i2', [[r0 - 0.14, { op: 0 }], [r0 + 0.1, { op: 1 }]]);
  opac('s5-i3', [[r1 - 0.14, { op: 0 }], [r1 + 0.1, { op: 1 }]]);

  focus(t0 + 1.0, t0 + 3.1, 's5-cam', [495, 184, 960, 34], '聚焦 · 改动计数与逐处跳转');
  focus(t0 + 3.1, r0, 's5-cam', [985, 556, 490, 150], '聚焦 · 第 1 处改动');
  focus(r0, r1, 's5-cam', [985, 706, 490, 180], '聚焦 · 下一处 · 第 2 处');
  focus(r1, t1, 's5-cam', [985, 690, 490, 220], '聚焦 · 下一处 · 第 3 处');
  return html;
}

/* ------------------------------------------------------------------ */
/* S6 实机写作                                                          */
/* ------------------------------------------------------------------ */

function sceneWrite() {
  const [t0, t1] = T.write;
  const w0 = t0 + 1.25; // write-1
  const wStep = 0.42;
  const g = t0 + 3.5;  // write-ghost——「停笔的时候」
  const a = t0 + 6.3;  // write-accepted（Tab）——「按一下 Tab 才落笔」
  const sL = t0 + 8.75; // 状态栏左组（字数 · 保存状态）——「字数、保存状态」
  const sR = t0 + 10.55; // 状态栏右组（最后修改时间）——「最后修改时间」
  const imgs = [];
  for (let i = 0; i <= 5; i += 1) imgs.push(`<img class="shot" ${i === 0 ? '' : `id="s6-w${i}" style="opacity:0"`} src="shots/write-${i}.jpg"/>`);
  imgs.push(`<img class="shot" id="s6-ghost" src="shots/write-ghost.jpg" style="opacity:0"/>`);
  imgs.push(`<img class="shot" id="s6-accepted" src="shots/write-accepted.jpg" style="opacity:0"/>`);
  const extra = `
        <div class="key" id="s6-key" style="left:812px;top:990px;opacity:0;">Tab</div>
        <div id="s6-keyhint" style="position:absolute;left:888px;top:1000px;font-size:22px;color:#5E6860;letter-spacing:.04em;opacity:0;white-space:nowrap;">按 Tab 采纳</div>`;
  const html = `
  ${headerBlock('s6', '05', '实机写作', '停笔时，下一句递到光标旁。', t0 + 0.12, { size: 56 })}
  ${appWindow('s6', imgs.join('\n        '), extra)}`;

  track('s6-wf', [[t0, { op: 0, y: 46, s: 0.96 }], [t0 + 0.85, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s6-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 0.4, { z: 1.0, fx: 0.5, fy: 0.5 }, 'linear'],
    [t0 + 1.5, { z: 1.75, fx: 0.515, fy: 0.7143 }, 'inOutCubic'],
    [t0 + 7.9, { z: 1.8, fx: 0.515, fy: 0.7143 }, 'linear'],
    [t0 + 8.6, { z: 2.6, fx: 0.1923, fy: 0.8077 }, 'inOutCubic'],
    [sR, { z: 2.6, fx: 0.1923, fy: 0.8077 }, 'linear'],
    [t0 + 11.3, { z: 2.6, fx: 0.8077, fy: 0.8077 }, 'inOutCubic'],
    [t1, { z: 2.65, fx: 0.8077, fy: 0.8077 }, 'outCubic'],
  ]);
  for (let i = 1; i <= 5; i += 1) {
    const t = w0 + (i - 1) * wStep;
    opac(`s6-w${i}`, [[t - 0.1, { op: 0 }], [t + 0.1, { op: 1 }]]);
  }
  opac('s6-ghost', [[g - 0.14, { op: 0 }], [g + 0.1, { op: 1 }]]);
  opac('s6-accepted', [[a - 0.1, { op: 0 }], [a + 0.08, { op: 1 }]]);
  track('s6-key', [
    [g + 0.3, { op: 0, y: 10, s: 0.82 }],
    [g + 0.66, { op: 1, y: 0, s: 1 }, 'outBack'],
    [a + 0.02, { op: 1, s: 1, y: 0 }],
    [a + 0.1, { op: 1, s: 0.86, y: 2 }, 'outQuad'],
    [a + 0.22, { op: 1, s: 1, y: 0 }, 'outBack'],
    [a + 0.85, { op: 0, s: 0.96, y: 0 }],
  ]);
  fadeUp('s6-keyhint', g + 0.5, { dur: 0.5, dy: 0, dx: -10, out: a });

  focus(t0 + 0.9, g, 's6-cam', [712, 922, 566, 112], '聚焦 · 实机输入');
  focus(g, a, 's6-cam', [712, 922, 566, 112], '聚焦 · ghost 预判下一句');
  focus(a, sL, 's6-cam', [712, 922, 566, 112], '聚焦 · 按 Tab 落笔');
  focus(sL, sR, 's6-cam', [4, 1052, 322, 24], '聚焦 · 字数 · 保存状态');
  focus(sR, t1, 's6-cam', [1740, 1052, 174, 24], '聚焦 · 状态栏：最后修改 HH:MM');
  return html;
}

/* ------------------------------------------------------------------ */
/* S7 专注模式                                                          */
/* ------------------------------------------------------------------ */

function sceneFocus() {
  const [t0, t1] = T.focus;
  const html = `
  ${headerBlock('s7', '06', '专注模式', '只剩正文，写到安静。', t0 + 0.12, { size: 60 })}
  ${appWindow('s7', `<img class="shot" src="shots/focus-mode.jpg"/>`)}`;

  track('s7-wf', [[t0, { op: 0, y: 46, s: 0.96 }], [t0 + 0.85, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s7-cam', [
    [t0, { z: 1.05, fx: 0.5, fy: 0.44 }],
    [t0 + 1.4, { z: 1.18, fx: 0.5, fy: 0.44 }, 'inOutCubic'],
    [t1, { z: 1.2, fx: 0.5, fy: 0.44 }, 'outCubic'],
  ]);
  focus(t0 + 0.9, t1, 's7-cam', [718, 42, 500, 850], '聚焦 · 专注模式，只剩正文');
  return html;
}

/* ------------------------------------------------------------------ */
/* S8 本地桌面                                                          */
/* ------------------------------------------------------------------ */

function sceneDesktop() {
  const [t0, t1] = T.desktop;
  const lines = [
    ['数据在你自己机器上', 'data/novelmuse.db · 每个项目独立库'],
    ['不用登录，也不限次', '没有账号，没有额度，打开就写'],
    ['离线可用，随时备份', '启动自动备份主库，误删也能找回'],
  ];
  const linesHtml = lines.map(([a, b], i) => `
    <div id="dt-l${i}" style="margin-bottom:26px;">
      <div class="serif" style="font-size:50px;font-weight:700;letter-spacing:.05em;color:#F4F1E7;white-space:nowrap;">${chars(a, { t: t0 + 1.7 + i * 1.15, stagger: 0.035, dur: 0.55, dy: 20, blur: 5, prefix: `dt${i}` })}</div>
      <div id="dt-s${i}" style="margin-top:8px;font-size:20px;letter-spacing:.05em;color:#96A39A;">${b}</div>
    </div>`).join('');

  const tree = [
    'NovelMuse/',
    '├─ data/novelmuse.db',
    '├─ data/projects/*.db',
    '├─ backups/db/novelmuse-20261219.db',
    '└─ logs/',
  ];
  const treeHtml = tree.map((l, i) => `<div id="dt-t${i}" class="mono" style="font-size:19px;line-height:1.72;color:${i === 0 ? '#DCE4DD' : i === 3 ? '#8FD0D2' : '#9DAEA4'};white-space:pre;">${esc(l)}</div>`).join('');

  const html = `
  ${headerBlock('s8', '07', '本地桌面', '本地优先，装进桌面。', t0 + 0.12, { size: 58, w: '1000px' })}

  <div id="dt-big" style="position:absolute;left:104px;top:274px;display:flex;align-items:baseline;gap:18px;">
    <span id="dt-num" class="serif" style="font-size:300px;font-weight:900;line-height:.95;letter-spacing:-.02em;color:#F5F2E8;display:inline-block;">62</span>
    <span id="dt-unit" class="serif" style="font-size:96px;font-weight:800;color:#7FC2C6;letter-spacing:.04em;display:inline-block;">MB</span>
  </div>
  <div id="dt-cap" style="position:absolute;left:112px;top:606px;font-size:27px;letter-spacing:.1em;color:#C3CCC4;">Tauri 2 桌面版 · 1.4.6 安装包</div>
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

  track('dt-num', [[t0 + 0.35, { op: 0, s: 1.35, blur: 18 }], [t0 + 1.3, { op: 1, s: 1, blur: 0 }, 'outExpo']]);
  track('dt-unit', [[t0 + 0.55, { op: 0, x: -16 }], [t0 + 1.4, { op: 1, x: 0 }, 'outExpo']]);
  fadeUp('dt-cap', t0 + 0.75, { dur: 0.7, dy: 16 });
  ['dt-c0', 'dt-c1', 'dt-c2'].forEach((id, i) => pop(id, t0 + 0.95 + i * 0.12, { dur: 0.5, dy: 14, s: 0.86 }));
  fadeUp('dt-file', t0 + 1.05, { dur: 0.8, dy: 26 });
  tree.forEach((_, i) => fadeUp(`dt-t${i}`, t0 + 1.3 + i * 0.11, { dur: 0.55, dy: 0, dx: -16 }));
  ['dt-s0', 'dt-s1', 'dt-s2'].forEach((id, i) => fadeUp(id, t0 + 2.1 + i * 1.15, { dur: 0.65, dy: 12 }));
  return html;
}

/* ------------------------------------------------------------------ */
/* S9 片尾                                                              */
/* ------------------------------------------------------------------ */

function sceneOutro() {
  const [t0, t1] = T.outro;
  const o = OUTRO;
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
    ${chars('砚舟', { t: o.title, stagger: 0.14, dur: 0.75, dy: 30, blur: 12, s: 1.04, prefix: 'ot1' })}
  </div>
  <div id="out-seal" style="position:absolute;left:1134px;top:342px;width:58px;height:58px;border-radius:9px;background:#A64B41;color:#F7F2E8;font-family:'Noto Serif SC',serif;font-weight:700;font-size:26px;display:flex;align-items:center;justify-content:center;box-shadow:0 8px 18px rgba(166,75,65,.28);">砚</div>
  <div id="out-slogan" class="serif" style="position:absolute;left:0;top:438px;width:1920px;text-align:center;font-size:54px;font-weight:600;letter-spacing:.16em;color:#28302A;padding-left:.16em;white-space:nowrap;">
    ${chars('以笔为舟，写完你的故事。', { t: o.slogan, stagger: 0.065, dur: 0.62, dy: 24, blur: 6, prefix: 'ot2' })}
  </div>
  <div id="out-line" style="position:absolute;left:900px;top:538px;width:120px;height:2px;background:linear-gradient(90deg, rgba(47,106,112,0), #2F6A70 20%, #2F6A70 80%, rgba(47,106,112,0));"></div>

  <div id="out-card" style="position:absolute;left:410px;top:598px;width:1100px;height:156px;border-radius:26px;background:#121915;box-shadow:0 34px 80px rgba(20,26,22,.42), inset 0 1px 0 rgba(255,255,255,.08);display:flex;align-items:center;padding:0 38px 0 34px;gap:26px;">
    <div style="width:86px;height:86px;border-radius:22px;background:rgba(208,172,106,.14);border:1px solid rgba(208,172,106,.4);display:flex;align-items:center;justify-content:center;flex:none;">
      <div id="out-star" style="transform-origin:50% 50%;">${STAR_SVG(46, '#E3BE7D')}</div>
    </div>
    <div style="flex:1;min-width:0;">
      <div class="mono" style="font-size:13px;letter-spacing:.3em;color:#8FA097;margin-bottom:8px;">OPEN SOURCE · GITHUB · V1.4.6</div>
      <div class="mono" style="font-size:35px;letter-spacing:.02em;color:#F4F1E7;white-space:nowrap;">github.com/hemppp/yanzhou</div>
    </div>
    <div id="out-btn" style="flex:none;height:72px;padding:0 34px;border-radius:999px;background:linear-gradient(120deg,#E0BA76,#C99E55);color:#1A211B;display:flex;align-items:center;gap:12px;font-size:26px;font-weight:700;letter-spacing:.04em;box-shadow:0 14px 30px rgba(201,158,85,.35);white-space:nowrap;">
      <span id="out-btn-star" style="display:flex;transform-origin:50% 50%;">${STAR_SVG(26, '#1A211B')}</span>去 GitHub 点个 Star
    </div>
  </div>
  <div id="out-foot" style="position:absolute;left:0;top:790px;width:1920px;text-align:center;font-size:19px;letter-spacing:.24em;color:#7E857C;padding-left:.24em;white-space:nowrap;">砚舟 1.4.6 · 本地优先 · 开源 · 62 MB · 无需登录 · 不限次</div>
  <div id="out-stat" class="mono" style="position:absolute;left:0;top:842px;width:1920px;text-align:center;font-size:15px;letter-spacing:.2em;color:#A7ADA4;">+ Star · Fork · Issue 都欢迎</div>
  <div id="out-credit" class="serif" style="position:absolute;left:0;top:896px;width:1920px;text-align:center;font-size:18px;font-weight:500;letter-spacing:.26em;color:#8B9188;padding-left:.26em;white-space:nowrap;">本片由砚舟 1.4.6 实机录制 · 曼波配音</div>`;

  track('out-seal', [[o.seal, { op: 0, s: 1.8, rot: -14 }], [o.seal + 0.22, { op: 1, s: 1, rot: -5 }, 'outExpo'], [o.seal + 0.3, { s: 0.93 }], [o.seal + 0.42, { s: 1 }, 'outBack']]);
  track('out-line', [[o.slogan + 0.28, { op: 0, s: 0.15 }], [o.slogan + 0.88, { op: 1, s: 1 }, 'outExpo']]);
  track('out-card', [[o.card, { op: 0, y: 40, s: 0.95 }], [o.card + 0.72, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  track('out-btn', [[o.btn, { op: 0, s: 0.86 }], [o.btn + 0.55, { op: 1, s: 1 }, 'outBack'], [o.btn + 0.95, { s: 1 }], [o.btn + 1.07, { s: 1.06 }, 'outBack'], [o.btn + 1.3, { s: 1 }], [o.btn + 1.8, { s: 1 }], [o.btn + 1.92, { s: 1.06 }, 'outBack'], [o.btn + 2.15, { s: 1 }]]);
  track('out-btn-star', [[o.btn + 0.9, { rot: 0, s: 1 }], [o.btn + 1.1, { rot: -18, s: 1.25 }, 'outBack'], [o.btn + 1.4, { rot: 0, s: 1 }, 'outCubic'], [o.btn + 1.87, { rot: 0, s: 1 }], [o.btn + 2.07, { rot: -18, s: 1.25 }, 'outBack'], [o.btn + 2.37, { rot: 0, s: 1 }, 'outCubic'], [o.btn + 2.65, { rot: -10, s: 1.15 }, 'outBack'], [o.btn + 2.95, { rot: 0, s: 1 }, 'outCubic']]);
  track('out-star', [[o.card - 0.6, { rot: 0, s: 1 }], [o.card + 0.3, { rot: 12, s: 1.08 }, 'outBack'], [o.card + 0.8, { rot: 0, s: 1 }], [o.card + 1.3, { rot: 12, s: 1.08 }, 'outBack'], [o.card + 1.8, { rot: 0, s: 1 }]]);
  fadeUp('out-foot', o.foot, { dur: 0.8, dy: 14 });
  fadeUp('out-stat', o.stat, { dur: 0.8, dy: 10 });
  fadeUp('out-credit', o.credit, { dur: 0.85, dy: 8 });
  return html;
}

/* ------------------------------------------------------------------ */
/* 聚焦覆盖层                                                           */
/* ------------------------------------------------------------------ */

const focusHtml = `
<div class="scene" id="s-focus" style="z-index:58;pointer-events:none;">
  <svg id="focus-svg" width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;opacity:0;">
    <defs><filter id="focusBlur" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="10"/></filter></defs>
    <path id="focus-path" fill="#030807" fill-opacity="0.80" fill-rule="evenodd" d=""/>
    <path id="focus-glow" fill="none" stroke="#8FD0D2" stroke-width="12" stroke-opacity="0.85" filter="url(#focusBlur)" d=""/>
  </svg>
  <div id="focus-frame" style="position:absolute;left:0;top:0;width:0;height:0;opacity:0;border-radius:18px;border:2px solid rgba(143,208,210,.95);box-shadow:0 0 0 1px rgba(143,208,210,.30), 0 0 46px rgba(143,208,210,.55), inset 0 0 40px rgba(143,208,210,.10);">
    <i style="position:absolute;left:-3px;top:-3px;width:30px;height:30px;border-left:4px solid #8FD0D2;border-top:4px solid #8FD0D2;border-top-left-radius:18px;"></i>
    <i style="position:absolute;right:-3px;top:-3px;width:30px;height:30px;border-right:4px solid #8FD0D2;border-top:4px solid #8FD0D2;border-top-right-radius:18px;"></i>
    <i style="position:absolute;left:-3px;bottom:-3px;width:30px;height:30px;border-left:4px solid #8FD0D2;border-bottom:4px solid #8FD0D2;border-bottom-left-radius:18px;"></i>
    <i style="position:absolute;right:-3px;bottom:-3px;width:30px;height:30px;border-right:4px solid #8FD0D2;border-bottom:4px solid #8FD0D2;border-bottom-right-radius:18px;"></i>
  </div>
  <div id="focus-label" style="position:absolute;left:0;top:0;opacity:0;display:flex;align-items:center;gap:10px;padding:9px 20px 9px 16px;border-radius:999px;background:rgba(8,16,14,.88);border:1px solid rgba(143,208,210,.55);box-shadow:0 12px 30px rgba(0,0,0,.45), 0 0 26px rgba(143,208,210,.22);color:#EAF4F2;font-size:21px;letter-spacing:.06em;white-space:nowrap;">
    <span style="width:9px;height:9px;border-radius:50%;background:#8FD0D2;box-shadow:0 0 12px #8FD0D2;"></span><span id="focus-label-text"></span>
  </div>
</div>`;

/* ------------------------------------------------------------------ */
/* 组装                                                                 */
/* ------------------------------------------------------------------ */

const sceneDefs = [
  ['s0', T.hook, sceneHook(), { fadeIn: 0.45, fadeOut: 0.4 }],
  ['s1', T.brand, sceneBrand(), { fadeIn: 0.04, fadeOut: 0.5 }],
  ['s2', T.split, sceneSplit(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s3', T.skills, sceneSkills(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s4', T.proposal, sceneProposal(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s5', T.diff, sceneDiff(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s6', T.write, sceneWrite(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s7', T.focus, sceneFocus(), { fadeIn: 0.3, fadeOut: 0.35 }],
  ['s8', T.desktop, sceneDesktop(), { fadeIn: 0.35, fadeOut: 0.001 }],
  ['s9', T.outro, sceneOutro(), { fadeIn: 0.04, fadeOut: 0.001 }],
];

const scenesHtml = sceneDefs.map(([id, [t0, t1], html], i) => `<div class="scene" id="${id}" style="z-index:${2 + i};">${html}</div>`).join('\n')
  + '\n' + focusHtml;
const scenesMeta = sceneDefs.map(([id, [t0, t1], , opts]) => ({ id, t0, t1, ...opts }));
scenesMeta.push({ id: 's-focus', t0: 0, t1: DURATION, fadeIn: 0.001, fadeOut: 0.001 });

track('chrome', [[T.split[0] - 0.05, { op: 0 }], [T.split[0] + 0.65, { op: 1 }], [T.outro[0] - 0.05, { op: 1 }], [T.outro[0] + 0.4, { op: 0 }]], { type: 'none' });

const extraJs = `
const FOCUS = ${JSON.stringify(FOCUS)};
const FOCUS_WIN = [240, 200, 1440, 810];
function focusStageRect(item, tt) {
  const camTr = TL.tracks.find(tr => tr.id === item.cam);
  const st = camTr ? evalTrack(camTr, tt) : { z: 1, fx: 0.5, fy: 0.5 };
  const z = Math.max(1, st.z ?? 1);
  const half = 0.5 / z;
  const fx = Math.min(1 - half, Math.max(half, st.fx ?? 0.5));
  const fy = Math.min(1 - half, Math.max(half, st.fy ?? 0.5));
  const s = (FOCUS_WIN[2] / 1920) * z;
  const tx = FOCUS_WIN[2] / 2 - fx * 1920 * s;
  const ty = (FOCUS_WIN[2] * 1080 / 1920) / 2 - fy * 1080 * s;
  let x0 = FOCUS_WIN[0] + tx + item.rect[0] * s;
  let y0 = FOCUS_WIN[1] + ty + item.rect[1] * s;
  let x1 = x0 + item.rect[2] * s;
  let y1 = y0 + item.rect[3] * s;
  x0 = Math.max(FOCUS_WIN[0] + 4, x0); y0 = Math.max(FOCUS_WIN[1] + 4, y0);
  x1 = Math.min(FOCUS_WIN[0] + FOCUS_WIN[2] - 4, x1); y1 = Math.min(FOCUS_WIN[1] + FOCUS_WIN[3] - 4, y1);
  return [x0, y0, Math.max(8, x1 - x0), Math.max(8, y1 - y0)];
}
window.__promoCustom = function(t) {
  /* 墨圈 */
  const en0 = document.getElementById('enso0');
  if (en0) {
    const len = 2262;
    const p = ease('outCubic', (t - ${(T.hook[0] + 0.5).toFixed(2)}) / 2.4);
    en0.setAttribute('stroke-dashoffset', (len * (1 - 0.92 * p)).toFixed(1));
    en0.setAttribute('transform', 'rotate(' + (-90 + t * 0.6).toFixed(2) + ' 960 500)');
  }
  const en1 = document.getElementById('enso1');
  if (en1) {
    const len = 1998;
    const p = ease('inOutCubic', (t - ${(T.brand[0] + 0.35).toFixed(2)}) / 1.8);
    en1.setAttribute('stroke-dashoffset', (len * (1 - 0.9 * p)).toFixed(1));
    en1.setAttribute('transform', 'rotate(' + (-96 + p * 12).toFixed(2) + ' 960 468)');
  }
  const en2 = document.getElementById('enso2');
  if (en2) {
    const len = 1496;
    const p = ease('inOutCubic', (t - ${OUTRO.title.toFixed(2)}) / 1.6);
    en2.setAttribute('stroke-dashoffset', (len * (1 - 0.88 * p)).toFixed(1));
    en2.setAttribute('transform', 'rotate(' + (-100 + p * 16).toFixed(2) + ' 960 330)');
  }
  /* 聚焦覆盖层 */
  const fsvg = document.getElementById('focus-svg');
  const fpath = document.getElementById('focus-path');
  const fglow = document.getElementById('focus-glow');
  const fframe = document.getElementById('focus-frame');
  const flabel = document.getElementById('focus-label');
  const flabelText = document.getElementById('focus-label-text');
  if (!fsvg) return;
  let k = -1;
  for (let i = 0; i < FOCUS.length; i++) if (t >= FOCUS[i].t0 - 0.001) k = i;
  let cur = null, prev = null, adjPrev = false, adjNext = false;
  if (k >= 0 && t <= FOCUS[k].t1 + 0.001) {
    cur = FOCUS[k];
    adjPrev = k > 0 && Math.abs(FOCUS[k - 1].t1 - cur.t0) < 0.03;
    adjNext = k + 1 < FOCUS.length && Math.abs(FOCUS[k + 1].t0 - cur.t1) < 0.03;
    if (adjPrev) prev = FOCUS[k - 1];
  }
  if (!cur) {
    fsvg.style.opacity = 0; fframe.style.opacity = 0; flabel.style.opacity = 0;
    return;
  }
  const aIn = adjPrev ? 1 : ease('outCubic', (t - cur.t0) / 0.4);
  const aOut = adjNext ? 1 : ease('outCubic', (cur.t1 - t) / 0.35);
  const alpha = Math.max(0, Math.min(1, Math.min(aIn, aOut)));
  const dim = cur.dim ?? 0.8;
  let r = focusStageRect(cur, t);
  let dimNow = dim;
  if (prev && t < cur.t0 + 0.55) {
    const p = ease('inOutCubic', (t - cur.t0) / 0.55);
    const r0 = focusStageRect(prev, prev.t1 - 0.05);
    r = [r0[0] + (r[0] - r0[0]) * p, r0[1] + (r[1] - r0[1]) * p, r0[2] + (r[2] - r0[2]) * p, r0[3] + (r[3] - r0[3]) * p];
    const pd = prev.dim ?? 0.8;
    dimNow = pd + (dim - pd) * p;
  }
  const x = r[0], y = r[1], w = r[2], h = r[3];
  const hole = 'M' + x.toFixed(1) + ' ' + y.toFixed(1) + ' H' + (x + w).toFixed(1) + ' V' + (y + h).toFixed(1) + ' H' + x.toFixed(1) + ' Z';
  fpath.setAttribute('d', 'M0 0 H1920 V1080 H0 Z M0 36 H1920 V198 H0 Z ' + hole);
  fpath.setAttribute('fill-opacity', dimNow.toFixed(3));
  fglow.setAttribute('d', hole);
  fsvg.style.opacity = alpha.toFixed(3);
  fframe.style.opacity = alpha.toFixed(3);
  fframe.style.left = x.toFixed(1) + 'px';
  fframe.style.top = y.toFixed(1) + 'px';
  fframe.style.width = w.toFixed(1) + 'px';
  fframe.style.height = h.toFixed(1) + 'px';
  let ly = y - 52;
  if (ly < FOCUS_WIN[1]) {
    const below = y + h + 14;
    ly = below + 46 < FOCUS_WIN[1] + FOCUS_WIN[3] ? below : y - 52;
  }
  const lx = Math.max(FOCUS_WIN[0], Math.min(FOCUS_WIN[0] + FOCUS_WIN[2] - 360, x));
  if (flabelText.textContent !== cur.label) flabelText.textContent = cur.label;
  flabel.style.opacity = alpha.toFixed(3);
  flabel.style.transform = 'translate(' + lx.toFixed(1) + 'px,' + ly.toFixed(1) + 'px)';
};
`;

const html = renderPage({
  title: '砚舟 · 宣传片 v3（1.4.6）',
  duration: DURATION,
  scenesHtml,
  tracks: Array.from(tracks.values()),
  scenesMeta,
  chapters,
  extraJs,
});

const out = path.join(OUT_DIR, 'yanzhou-promo-v3.html');
fs.writeFileSync(out, html, 'utf8');
console.log(`[promo-v3] ${path.relative(ROOT, out)} (${(Buffer.byteLength(html) / 1024).toFixed(1)} KB, ${tracks.size} tracks, ${FOCUS.length} focus cues, ${DURATION}s)`);

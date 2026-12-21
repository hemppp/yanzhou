#!/usr/bin/env node
/**
 * 砚舟 · 宣传片 v4（约 89.2 秒 · 系统文台账篇 · 赛博 HUD 风格）。
 *
 * 新思路：从「系统文作者最怕的账算不清」切入，重点讲三件事：
 *   01 系统积分结余（逐笔重放、赠予不扣分、负结余标红）
 *   02 系统内物品获取（积分定价、兑换 / 奖励 / 赠予挂账）
 *   03 物品转手流转（gained / lost / transferred / held，按章记录并自动推导当前持有者）
 *
 * 产物：release/promo/v4/yanzhou-promo-v4.html
 * 依赖：release/promo/v4/shots/*.jpg（capture.mjs 产出，1920×1080 逻辑视口 2x DPR）
 * 用法：node scripts/media/generate-promo-v4.mjs
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DURATION, T, chapters, VOICE, OUTRO } from './promo-v4-timeline.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'release', 'promo', 'v4');
fs.mkdirSync(OUT_DIR, { recursive: true });

/* ------------------------------------------------------------------ */
/* 动画轨道工具                                                         */
/* ------------------------------------------------------------------ */

const tracks = new Map();

function track(id, keys, opts = {}) {
  const base = { op: 1, x: 0, y: 0, s: 1, rot: 0, blur: 0, z: 1, fx: 0.5, fy: 0.5, ...(opts.base || {}) };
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

function fadeUp(id, t, { dur = 0.6, dy = 24, dx = 0, blur = 0, s = 1, ease = 'outExpo', out = null, op = 1 } = {}) {
  const keys = [[t, { op: 0, x: dx, y: dy, blur, s }], [t + dur, { op, x: 0, y: 0, blur: 0, s: 1 }, ease]];
  if (out != null) keys.push([out, { op: 1 }], [out + 0.28, { op: 0, y: -10 }]);
  track(id, keys);
}

function pop(id, t, { dur = 0.45, dy = 16, dx = 0, s = 0.88, ease = 'outBack', out = null } = {}) {
  const keys = [[t, { op: 0, x: dx, y: dy, s }], [t + dur, { op: 1, x: 0, y: 0, s: 1 }, ease]];
  if (out != null) keys.push([out, { op: 1 }], [out + 0.26, { op: 0, y: -8, s: 0.97 }]);
  track(id, keys);
}

function opac(id, keys, ease = 'outCubic') {
  track(id, keys, { type: 'none', ease });
}

let _uid = 0;
function esc(s) {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

/** 逐字入场（无衬线粗体）。 */
function chars(text, { t = 0, stagger = 0.04, dur = 0.55, dy = 30, dx = 0, blur = 8, s = 1, ease = 'outExpo', op = 1, prefix = null } = {}) {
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

const ICON = {
  coins: `<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6"/><path d="M18.09 10.37A6 6 0 1 1 10.34 18"/><path d="M7 6h1v4"/><path d="m16.71 13.88.7.71-2.82 2.82"/></svg>`,
  box: `<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/></svg>`,
  flow: `<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="3"/><path d="M6 9v6a3 3 0 0 0 3 3h6"/><circle cx="18" cy="18" r="3"/><path d="M15 6h3v3"/></svg>`,
  star: `<svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2.6l2.9 6.05 6.6.9-4.8 4.62 1.18 6.56L12 17.6 6.12 20.73 7.3 14.17 2.5 9.55l6.6-.9L12 2.6z"/></svg>`,
  check: `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>`,
  warn: `<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>`,
};

function headerBlock(idPrefix, idx, label, title, t, { size = 50, w = '1500px' } = {}) {
  const idxId = `${idPrefix}-idx`;
  const titleId = `${idPrefix}-title`;
  fadeUp(idxId, t, { dur: 0.55, dy: 12, dx: -14 });
  const spans = chars(title, { t: t + 0.12, stagger: 0.035, dur: 0.55, dy: 22, blur: 6, prefix: `${idPrefix}t` });
  return `
  <div id="${idxId}" style="position:absolute;left:96px;top:52px;display:flex;align-items:center;gap:14px;">
    <span class="mono" style="font-size:18px;letter-spacing:.2em;color:#5CF2E3;">${idx}</span>
    <span style="width:36px;height:1px;background:rgba(92,242,227,.45)"></span>
    <span style="font-size:15px;letter-spacing:.32em;color:rgba(214,238,235,.62);">${label}</span>
  </div>
  <div id="${titleId}" class="bold" style="position:absolute;left:92px;top:78px;width:${w};font-size:${size}px;font-weight:800;letter-spacing:.02em;line-height:1.2;color:#F1FBFA;white-space:nowrap;text-shadow:0 0 34px rgba(92,242,227,.18);">${spans}</div>`;
}

/** 应用窗口（1536×864 @ 192,152），内部 .cam 使用 1920×1080 截图坐标 */
function appWindow(id, shotsHtml, extraInside = '') {
  return `
  <div class="wf" id="${id}-wf" style="left:192px;top:152px;width:1536px;height:864px;">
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
/* S0 冷开场                                                            */
/* ------------------------------------------------------------------ */

function sceneHook() {
  const [t0, t1] = T.hook;
  const html = `
  <div style="position:absolute;inset:0;background:radial-gradient(58% 52% at 38% 46%, rgba(92,242,227,.10), rgba(0,0,0,0) 72%), radial-gradient(40% 40% at 82% 72%, rgba(255,92,122,.10), rgba(0,0,0,0) 70%);"></div>
  <div id="hk-wrap" style="position:absolute;left:0;top:0;width:1920px;height:1080px;">
    <div class="bold" style="position:absolute;left:104px;top:214px;font-size:58px;font-weight:700;letter-spacing:.05em;color:#B9D3D3;white-space:nowrap;">
      ${chars('写系统文，最怕什么？', { t: t0 + 0.45, stagger: 0.055, dur: 0.5, dy: 20, blur: 5, prefix: 'hk1' })}
    </div>
    <div class="bold" style="position:absolute;left:104px;top:326px;font-size:94px;font-weight:800;letter-spacing:.03em;color:#8FA9AD;white-space:nowrap;">
      ${chars('不是设定太大，', { t: t0 + 1.55, stagger: 0.055, dur: 0.55, dy: 34, blur: 8, prefix: 'hk2' })}
    </div>
    <div class="bold" style="position:absolute;left:104px;top:452px;font-size:94px;font-weight:900;letter-spacing:.03em;color:#F2FBFA;white-space:nowrap;">
      ${chars('是写着写着——', { t: t0 + 2.75, stagger: 0.06, dur: 0.5, dy: 30, blur: 8, prefix: 'hk3' })}
    </div>
    <div class="bold" style="position:absolute;left:104px;top:596px;font-size:102px;font-weight:900;letter-spacing:.03em;color:#FF5C7A;white-space:nowrap;text-shadow:0 0 42px rgba(255,92,122,.38);">
      ${chars('积分对不上，', { t: t0 + 4.15, stagger: 0.065, dur: 0.55, dy: 34, blur: 9, prefix: 'hk4' })}
    </div>
    <div class="bold" style="position:absolute;left:104px;top:734px;font-size:96px;font-weight:900;letter-spacing:.02em;color:#FFC857;white-space:nowrap;text-shadow:0 0 42px rgba(255,200,87,.30);">
      ${chars('装备不知道在谁手里。', { t: t0 + 5.15, stagger: 0.05, dur: 0.5, dy: 30, blur: 9, prefix: 'hk5' })}
    </div>
  </div>

  <div class="hud-card" id="hk-card-a" style="left:1262px;top:214px;width:566px;height:254px;padding:22px 24px;border-color:rgba(255,92,122,.45);box-shadow:0 30px 80px rgba(0,0,0,.6), 0 0 44px rgba(255,92,122,.14);">
    <div class="mono" style="font-size:13px;letter-spacing:.24em;color:#FF7A92;">SYSTEM LEDGER // 校验失败</div>
    <div style="margin-top:16px;display:flex;flex-direction:column;gap:11px;font-size:20px;">
      <div style="display:flex;justify-content:space-between;color:#B9D3D3;"><span>第 1 章　获得</span><span class="mono" style="color:#5CF2E3;">+100</span></div>
      <div style="display:flex;justify-content:space-between;color:#B9D3D3;"><span>第 2 章　消耗</span><span class="mono" style="color:#FF5C7A;">-120</span></div>
      <div style="height:1px;background:rgba(255,255,255,.10);margin:2px 0;"></div>
      <div style="display:flex;justify-content:space-between;align-items:baseline;">
        <span style="color:#F2FBFA;font-weight:700;">当前结余</span>
        <span id="hk-bad-bal" class="mono" style="font-size:42px;font-weight:800;color:#FF5C7A;text-shadow:0 0 22px rgba(255,92,122,.55);">ERR</span>
      </div>
    </div>
  </div>

  <div class="hud-card" id="hk-card-b" style="left:1340px;top:520px;width:488px;height:250px;padding:22px 24px;border-color:rgba(255,200,87,.42);box-shadow:0 30px 80px rgba(0,0,0,.6), 0 0 44px rgba(255,200,87,.12);">
    <div class="mono" style="font-size:13px;letter-spacing:.24em;color:#FFC857;">ITEM TRACK // 当前持有者</div>
    <div style="margin-top:14px;display:flex;align-items:center;gap:16px;">
      <div style="width:58px;height:58px;border-radius:14px;border:1px solid rgba(255,200,87,.4);display:flex;align-items:center;justify-content:center;color:#FFC857;background:rgba(255,200,87,.07);">
        <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="12" cy="12" r="9"/><path d="m15 9-2.2 5.2L8 16l2.2-5.2L15 9z"/></svg>
      </div>
      <div>
        <div style="font-size:26px;font-weight:800;color:#F2FBFA;">乌木罗盘</div>
        <div class="mono" style="font-size:13px;color:rgba(214,238,235,.55);margin-top:3px;">积分定价 120 · 第 2 章入账</div>
      </div>
    </div>
    <div style="margin-top:18px;display:flex;align-items:baseline;gap:12px;">
      <span style="font-size:17px;color:#B9D3D3;">现在在谁手里？</span>
      <span id="hk-bad-owner" class="bold" style="font-size:38px;font-weight:900;color:#FFC857;">???</span>
    </div>
    <div class="mono" style="margin-top:8px;font-size:13px;color:rgba(214,238,235,.45);">沈青梧 → 顾行舟 → 阿蘅 → ???</div>
  </div>`;

  track('hk-wrap', [[t0, { y: 0, s: 1 }], [t1, { y: -16, s: 1.015 }, 'linear']]);
  pop('hk-card-a', t0 + 3.55, { dx: 70, dy: 0, s: 0.94, dur: 0.55 });
  pop('hk-card-b', t0 + 4.75, { dx: 70, dy: 0, s: 0.94, dur: 0.55 });
  track('hk-card-a', [[t0 + 3.55, { op: 0, x: 70, y: 0, s: 0.94 }], [t0 + 4.1, { op: 1, x: 0, y: 0, s: 1 }, 'outBack'], [t1 - 0.35, { op: 1 }], [t1, { op: 0, x: -24 }]]);
  track('hk-card-b', [[t0 + 4.75, { op: 0, x: 70, y: 0, s: 0.94 }], [t0 + 5.3, { op: 1, x: 0, y: 0, s: 1 }, 'outBack'], [t1 - 0.35, { op: 1 }], [t1, { op: 0, x: -24 }]]);
  return html;
}

/* ------------------------------------------------------------------ */
/* S1 品牌                                                              */
/* ------------------------------------------------------------------ */

function sceneBrand() {
  const [t0, t1] = T.brand;
  const html = `
  <div style="position:absolute;inset:0;background:radial-gradient(55% 55% at 50% 42%, rgba(92,242,227,.15), rgba(0,0,0,0) 70%);"></div>
  <svg width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;">
    <g id="bd-ring" style="transform-origin:960px 452px;">
      <circle cx="960" cy="452" r="330" fill="none" stroke="rgba(92,242,227,.28)" stroke-width="2" stroke-dasharray="14 22"/>
      <circle cx="960" cy="452" r="408" fill="none" stroke="rgba(255,200,87,.16)" stroke-width="1.5" stroke-dasharray="4 16"/>
      <circle cx="960" cy="452" r="256" fill="none" stroke="rgba(92,242,227,.14)" stroke-width="1.5"/>
    </g>
  </svg>
  <div id="brand-title" class="bold" style="position:absolute;left:0;top:252px;width:1920px;text-align:center;font-size:268px;line-height:1.1;letter-spacing:.08em;color:#F2FBFA;white-space:nowrap;text-shadow:0 0 70px rgba(92,242,227,.32), 0 0 140px rgba(92,242,227,.16);">
    ${chars('砚舟', { t: t0 + 0.25, stagger: 0.12, dur: 0.72, dy: 30, blur: 12, s: 1.04, prefix: 'bd1' })}
  </div>
  <div id="brand-seal" style="position:absolute;left:1240px;top:508px;width:78px;height:78px;border-radius:14px;background:#A64B41;color:#F7F2E8;font-family:'Noto Serif SC','SimSun',serif;font-weight:700;font-size:34px;display:flex;align-items:center;justify-content:center;box-shadow:0 12px 28px rgba(166,75,65,.42);">砚</div>
  <div id="brand-rule" style="position:absolute;left:820px;top:676px;width:280px;height:2px;background:linear-gradient(90deg, rgba(92,242,227,0), #5CF2E3 20%, #FFC857 80%, rgba(255,200,87,0));"></div>
  <div id="brand-sub" class="bold" style="position:absolute;left:0;top:706px;width:1920px;text-align:center;font-size:48px;font-weight:800;letter-spacing:.18em;color:#5CF2E3;padding-left:.18em;white-space:nowrap;text-shadow:0 0 28px rgba(92,242,227,.30);">系统文作者的活台账</div>
  <div id="brand-ver" class="mono" style="position:absolute;left:0;top:798px;width:1920px;display:flex;justify-content:center;">
    <span style="display:inline-flex;align-items:center;gap:12px;padding:9px 22px;border-radius:999px;border:1px solid rgba(92,242,227,.38);background:rgba(92,242,227,.07);font-size:18px;letter-spacing:.14em;color:#8FF4EA;">V1.4.8<span style="width:1px;height:14px;background:rgba(92,242,227,.35)"></span><span style="letter-spacing:.28em;color:#7FA3A5;">LOCAL-FIRST · TAURI 2 · 63 MB</span></span>
  </div>
  <div id="brand-boot" class="mono" style="position:absolute;left:0;top:884px;width:1920px;text-align:center;font-size:15px;letter-spacing:.12em;color:rgba(160,205,205,.62);line-height:1.9;">
    <div id="bb1">[ OK ]&nbsp; SYSTEM LEDGER ONLINE</div>
    <div id="bb2">[ OK ]&nbsp; ITEM FLOW TRACKER READY</div>
    <div id="bb3">[ OK ]&nbsp; CREDIT BALANCE ENGINE SYNCED</div>
  </div>`;

  track('bd-ring', [[t0, { rot: -8, s: 0.96 }], [t1, { rot: 8, s: 1.04 }, 'linear']]);
  track('brand-title', [[t0, { y: 0, s: 1 }], [t1, { y: -8, s: 1.015 }, 'linear']]);
  track('brand-seal', [[t0 + 0.95, { op: 0, s: 1.9, rot: -16 }], [t0 + 1.15, { op: 1, s: 1.0, rot: -5 }, 'outExpo'], [t0 + 1.22, { s: 0.93 }], [t0 + 1.35, { s: 1.0 }, 'outBack']]);
  track('brand-rule', [[t0 + 0.85, { op: 0, s: 0.15 }], [t0 + 1.35, { op: 1, s: 1 }, 'outExpo']]);
  fadeUp('brand-sub', t0 + 2.1, { dur: 0.75, dy: 18, blur: 4 });
  fadeUp('brand-ver', t0 + 0.6, { dur: 0.7, dy: 10 });
  fadeUp('bb1', t0 + 1.2, { dur: 0.4, dy: 8 });
  fadeUp('bb2', t0 + 1.75, { dur: 0.4, dy: 8 });
  fadeUp('bb3', t0 + 2.3, { dur: 0.4, dy: 8 });
  return html;
}

/* ------------------------------------------------------------------ */
/* S2 台账总览                                                          */
/* ------------------------------------------------------------------ */

function sceneOverview() {
  const [t0, t1] = T.overview;
  const html = `
  ${headerBlock('s2', '01', '台账总览', '积分、物品、角色、章节，一本账。', t0 + 0.1, { size: 48 })}
  ${appWindow('s2', `<img class="shot" src="shots/workbench-dark.jpg"/>`)}
  <div id="ov-cards" style="position:absolute;left:0;top:0;width:1920px;height:1080px;">
    <div class="hud-card ov-card" id="ov1" style="left:1264px;top:420px;width:540px;height:118px;padding:18px 20px;display:flex;align-items:center;gap:16px;">
      <div style="width:52px;height:52px;border-radius:12px;border:1px solid rgba(92,242,227,.4);display:flex;align-items:center;justify-content:center;color:#5CF2E3;background:rgba(92,242,227,.08);flex:none;">${ICON.coins}</div>
      <div>
        <div class="mono" style="font-size:12px;letter-spacing:.2em;color:#5CF2E3;">01 · CREDIT LEDGER</div>
        <div style="font-size:25px;font-weight:800;color:#F2FBFA;margin-top:2px;">系统积分结余</div>
        <div style="font-size:15px;color:rgba(214,238,235,.66);margin-top:2px;">每一笔流水，自动结出余额</div>
      </div>
    </div>
    <div class="hud-card ov-card" id="ov2" style="left:1264px;top:556px;width:540px;height:118px;padding:18px 20px;display:flex;align-items:center;gap:16px;">
      <div style="width:52px;height:52px;border-radius:12px;border:1px solid rgba(255,200,87,.4);display:flex;align-items:center;justify-content:center;color:#FFC857;background:rgba(255,200,87,.08);flex:none;">${ICON.box}</div>
      <div>
        <div class="mono" style="font-size:12px;letter-spacing:.2em;color:#FFC857;">02 · ITEM ACQUIRE</div>
        <div style="font-size:25px;font-weight:800;color:#F2FBFA;margin-top:2px;">系统内物品获取</div>
        <div style="font-size:15px;color:rgba(214,238,235,.66);margin-top:2px;">兑换 / 奖励 / 赠予，都能挂账</div>
      </div>
    </div>
    <div class="hud-card ov-card" id="ov3" style="left:1264px;top:692px;width:540px;height:118px;padding:18px 20px;display:flex;align-items:center;gap:16px;">
      <div style="width:52px;height:52px;border-radius:12px;border:1px solid rgba(143,124,255,.45);display:flex;align-items:center;justify-content:center;color:#A99BFF;background:rgba(143,124,255,.10);flex:none;">${ICON.flow}</div>
      <div>
        <div class="mono" style="font-size:12px;letter-spacing:.2em;color:#A99BFF;">03 · ITEM FLOW</div>
        <div style="font-size:25px;font-weight:800;color:#F2FBFA;margin-top:2px;">物品转手流转</div>
        <div style="font-size:15px;color:rgba(214,238,235,.66);margin-top:2px;">获得 · 失去 · 接手 · 持有</div>
      </div>
    </div>
  </div>`;

  track('s2-wf', [[t0, { op: 0, y: 44, s: 0.965 }], [t0 + 0.75, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s2-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 1.1, { z: 1.06, fx: 0.47, fy: 0.47 }, 'inOutCubic'],
    [t1, { z: 1.1, fx: 0.46, fy: 0.46 }, 'outCubic'],
  ]);
  pop('ov1', t0 + 1.15, { dx: 50, dy: 0, dur: 0.5 });
  pop('ov2', t0 + 2.15, { dx: 50, dy: 0, dur: 0.5 });
  pop('ov3', t0 + 3.15, { dx: 50, dy: 0, dur: 0.5 });
  return html;
}

/* ------------------------------------------------------------------ */
/* S3 系统积分结余                                                      */
/* ------------------------------------------------------------------ */

function sceneCredits() {
  const [t0, t1] = T.credits;
  const html = `
  ${headerBlock('s3', '02', '系统积分结余', '每一笔，都自动结出余额。', t0 + 0.1, { size: 50 })}
  ${appWindow('s3', `<img class="shot" src="shots/credits-full.jpg"/>`, `
    <div id="cr-hl-col" class="hl hl-cyan" style="left:668px;top:204px;width:176px;height:360px;opacity:0;"></div>
    <div id="cr-hl-gift" class="hl hl-amber" style="left:54px;top:294px;width:1848px;height:48px;opacity:0;"></div>
    <div id="cr-hl-neg" class="hl hl-red" style="left:54px;top:337px;width:1848px;height:48px;opacity:0;"></div>
    <div id="cr-hl-final" class="hl hl-cyan" style="left:54px;top:509px;width:1848px;height:48px;opacity:0;"></div>
    <div id="cr-row-now" class="hl hl-cyan" style="left:54px;top:252px;width:1848px;height:48px;opacity:0;"></div>
    <div id="cr-row-now-label" class="mono" style="position:absolute;left:0;top:0;font-size:15px;letter-spacing:.1em;padding:5px 12px;border-radius:999px;background:rgba(6,12,18,.92);border:1px solid currentColor;opacity:0;white-space:nowrap;z-index:9;"></div>

    <div id="cr-sum" class="hud-card" style="left:1034px;top:242px;width:412px;height:392px;padding:22px 24px;border-color:rgba(92,242,227,.42);box-shadow:0 24px 70px rgba(0,0,0,.55), 0 0 42px rgba(92,242,227,.12);">
      <div class="mono" style="font-size:12px;letter-spacing:.22em;color:#5CF2E3;">SYSTEM LEDGER // 实时结余</div>
      <div style="margin-top:16px;display:flex;align-items:baseline;gap:12px;">
        <span id="cr-big" class="mono" style="font-size:74px;font-weight:800;line-height:1;color:#F2FBFA;letter-spacing:-.02em;">—</span>
        <span id="cr-big-sub" style="font-size:15px;color:rgba(214,238,235,.66);">实时结余</span>
      </div>
      <div style="height:1px;background:rgba(255,255,255,.10);margin:20px 0 16px;"></div>
      <div style="display:flex;flex-direction:column;gap:11px;font-size:18px;">
        <div style="display:flex;justify-content:space-between;"><span style="color:#B9D3D3;">累计获得</span><span class="mono" style="color:#5CF2E3;font-weight:700;">+1050</span></div>
        <div style="display:flex;justify-content:space-between;"><span style="color:#B9D3D3;">累计消耗</span><span class="mono" style="color:#FF5C7A;font-weight:700;">-360</span></div>
        <div style="display:flex;justify-content:space-between;"><span style="color:#B9D3D3;">系统赠予</span><span class="mono" style="color:#FFC857;font-weight:700;">1 次 · 不扣分</span></div>
      </div>
      <div id="cr-alert" style="margin-top:18px;display:flex;align-items:center;gap:8px;padding:9px 12px;border-radius:10px;border:1px solid rgba(255,92,122,.5);background:rgba(255,92,122,.12);color:#FF7A92;font-size:15px;font-weight:700;opacity:0;">
        <span style="display:inline-flex;">${ICON.warn}</span><span>第 2 章中途透支 · 结余 -20</span>
      </div>
      <div id="cr-ok" style="margin-top:18px;display:flex;align-items:center;gap:8px;padding:9px 12px;border-radius:10px;border:1px solid rgba(92,242,227,.35);background:rgba(92,242,227,.08);color:#8FF4EA;font-size:15px;font-weight:700;opacity:0;">
        <span style="display:inline-flex;">${ICON.check}</span><span>7 笔流水重放完成 · 结余 690</span>
      </div>
    </div>
  `)}`;

  track('s3-wf', [[t0, { op: 0, y: 44, s: 0.965 }], [t0 + 0.75, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s3-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 0.95, { z: 1.35, fx: 0.39, fy: 0.37 }, 'inOutCubic'],
    [t0 + 11.2, { z: 1.35, fx: 0.39, fy: 0.37 }, 'linear'],
    [t0 + 12.0, { z: 1.36, fx: 0.392, fy: 0.37 }, 'inOutCubic'],
    [t1, { z: 1.36, fx: 0.392, fy: 0.37 }, 'linear'],
  ]);
  pop('cr-sum', t0 + 1.25, { dx: 60, dy: 0, dur: 0.5 });
  return html;
}

/* ------------------------------------------------------------------ */
/* S4 系统内物品获取                                                    */
/* ------------------------------------------------------------------ */

function sceneAcquire() {
  const [t0, t1] = T.acquire;
  const pMap = t0 + 10.0; // 切到「缺页海图」
  const html = `
  ${headerBlock('s4', '03', '系统内物品获取', '系统给的每件东西，都挂得上账。', t0 + 0.1, { size: 50 })}
  ${appWindow('s4', `
      <img class="shot" src="shots/items-wood.jpg"/>
      <img class="shot" id="s4-map" src="shots/items-map.jpg" style="opacity:0"/>
      <div id="s4-hl-card" class="hl hl-cyan" style="left:370px;top:186px;width:640px;height:274px;opacity:0;"></div>
      <div id="s4-hl-price" class="hl hl-amber" style="left:370px;top:752px;width:640px;height:86px;opacity:0;"></div>
      <div id="s4-card-wood" class="hud-card" style="left:1034px;top:196px;width:466px;height:566px;padding:22px 24px;border-color:rgba(92,242,227,.42);">
        <div class="mono" style="font-size:12px;letter-spacing:.22em;color:#5CF2E3;">ITEM FILE // 物品档案</div>
        <div style="margin-top:16px;display:flex;align-items:center;gap:14px;">
          <div style="width:54px;height:54px;border-radius:13px;border:1px solid rgba(92,242,227,.4);display:flex;align-items:center;justify-content:center;color:#5CF2E3;background:rgba(92,242,227,.08);flex:none;">
            <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><circle cx="12" cy="12" r="9"/><path d="m15 9-2.2 5.2L8 16l2.2-5.2L15 9z"/></svg>
          </div>
          <div>
            <div style="font-size:32px;font-weight:900;color:#F2FBFA;line-height:1.1;">乌木罗盘</div>
            <div style="font-size:15px;color:rgba(214,238,235,.6);margin-top:4px;">器具 · 线索</div>
          </div>
        </div>
        <div style="height:1px;background:rgba(255,255,255,.10);margin:18px 0 14px;"></div>
        <div style="display:flex;flex-direction:column;gap:11px;font-size:17px;">
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">积分定价</span><span class="mono" style="color:#FFC857;font-weight:700;">120</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">获取方式</span><span style="color:#F2FBFA;font-weight:600;">系统商城兑换</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">扣除积分</span><span class="mono" style="color:#FF5C7A;font-weight:700;">-120</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">归属</span><span style="color:#F2FBFA;font-weight:600;">沈青梧</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">状态</span><span style="color:#5CF2E3;font-weight:600;">已入账 · 第 2 章</span></div>
        </div>
        <div style="margin-top:20px;padding:11px 12px;border-radius:10px;border:1px solid rgba(92,242,227,.32);background:rgba(92,242,227,.07);color:#8FF4EA;font-size:15px;font-weight:700;display:flex;align-items:center;gap:8px;">
          <span style="display:inline-flex;">${ICON.check}</span><span>账目与物品，同步落库</span>
        </div>
      </div>
      <div id="s4-card-map" class="hud-card" style="left:1034px;top:196px;width:466px;height:566px;padding:22px 24px;border-color:rgba(255,200,87,.45);opacity:0;">
        <div class="mono" style="font-size:12px;letter-spacing:.22em;color:#FFC857;">ITEM FILE // 物品档案</div>
        <div style="margin-top:16px;display:flex;align-items:center;gap:14px;">
          <div style="width:54px;height:54px;border-radius:13px;border:1px solid rgba(255,200,87,.42);display:flex;align-items:center;justify-content:center;color:#FFC857;background:rgba(255,200,87,.08);flex:none;">
            <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><path d="M3 6l6-2 6 2 6-2v14l-6 2-6-2-6 2V6z"/><path d="M9 4v14M15 6v14"/></svg>
          </div>
          <div>
            <div style="font-size:32px;font-weight:900;color:#F2FBFA;line-height:1.1;">缺页海图</div>
            <div style="font-size:15px;color:rgba(214,238,235,.6);margin-top:4px;">图卷 · 线索</div>
          </div>
        </div>
        <div style="height:1px;background:rgba(255,255,255,.10);margin:18px 0 14px;"></div>
        <div style="display:flex;flex-direction:column;gap:11px;font-size:17px;">
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">积分定价</span><span class="mono" style="color:#FFC857;font-weight:700;">300</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">获取方式</span><span style="color:#FFC857;font-weight:700;">系统赠予</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">扣除积分</span><span class="mono" style="color:#FFC857;font-weight:700;">0</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">归属</span><span style="color:#F2FBFA;font-weight:600;">沈青梧</span></div>
          <div style="display:flex;justify-content:space-between;"><span style="color:#9DB8BA;">状态</span><span style="color:#5CF2E3;font-weight:600;">已入账 · 第 1 章</span></div>
        </div>
        <div style="margin-top:20px;padding:11px 12px;border-radius:10px;border:1px solid rgba(255,200,87,.35);background:rgba(255,200,87,.08);color:#FFD57F;font-size:15px;font-weight:700;display:flex;align-items:center;gap:8px;">
          <span style="display:inline-flex;">${ICON.check}</span><span>只记一笔 gift，不扣积分</span>
        </div>
      </div>
  `)}`;

  track('s4-wf', [[t0, { op: 0, y: 44, s: 0.965 }], [t0 + 0.75, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s4-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 0.95, { z: 1.30, fx: 0.40, fy: 0.42 }, 'inOutCubic'],
    [t0 + 7.2, { z: 1.30, fx: 0.40, fy: 0.42 }, 'linear'],
    [t0 + 8.0, { z: 1.34, fx: 0.385, fy: 0.40 }, 'inOutCubic'],
    [pMap - 0.3, { z: 1.34, fx: 0.385, fy: 0.40 }, 'linear'],
    [pMap + 0.4, { z: 1.30, fx: 0.40, fy: 0.42 }, 'inOutCubic'],
    [t1, { z: 1.33, fx: 0.39, fy: 0.42 }, 'outCubic'],
  ]);
  opac('s4-map', [[pMap - 0.05, { op: 0 }], [pMap + 0.22, { op: 1 }]]);
  track('s4-card-wood', [[t0 + 1.1, { op: 0, x: 50, y: 0, s: 1 }], [t0 + 1.6, { op: 1, x: 0, y: 0, s: 1 }, 'outBack'], [pMap - 0.38, { op: 1, x: 0 }], [pMap - 0.08, { op: 0, x: -30 }]]);
  track('s4-card-map', [[pMap - 0.05, { op: 0, x: 40, y: 0, s: 1 }], [pMap + 0.42, { op: 1, x: 0, y: 0, s: 1 }, 'outBack']]);
  opac('s4-hl-card', [[t0 + 1.3, { op: 0 }], [t0 + 1.7, { op: 1 }], [t0 + 6.8, { op: 1 }], [t0 + 7.1, { op: 0 }]]);
  opac('s4-hl-price', [[t0 + 6.9, { op: 0 }], [t0 + 7.3, { op: 1 }], [pMap - 0.25, { op: 1 }], [pMap, { op: 0 }]]);
  return html;
}

/* ------------------------------------------------------------------ */
/* S5 物品转手流转                                                      */
/* ------------------------------------------------------------------ */

function sceneTransfer() {
  const [t0, t1] = T.transfer;
  const v2 = VOICE.transfer2 - t0; // 约 7.9
  const gCh2 = v2 + 0.25;
  const gCh3 = v2 + 2.15;
  const gCh4 = v2 + 3.95;
  const gCount = v2 + 5.65;
  const gNow = v2 + 6.55;
  const html = `
  ${headerBlock('s5', '04', '物品转手流转', '谁拿到、谁失去、谁接手，按章记清。', t0 + 0.1, { size: 50 })}
  ${appWindow('s5', `
      <img class="shot" src="shots/items-wood.jpg"/>
      <div id="s5-hl-ov" class="hl hl-cyan" style="left:370px;top:348px;width:640px;height:66px;opacity:0;"></div>
      <div id="s5-hl-list" class="hl hl-cyan" style="left:68px;top:156px;width:292px;height:44px;opacity:0;"></div>

      <div id="s5-panel" class="hud-card" style="left:1032px;top:140px;width:722px;height:716px;padding:22px 24px;border-color:rgba(143,124,255,.42);box-shadow:0 24px 70px rgba(0,0,0,.55), 0 0 44px rgba(143,124,255,.12);">
        <div style="display:flex;align-items:center;justify-content:space-between;">
          <div>
            <div class="mono" style="font-size:12px;letter-spacing:.22em;color:#A99BFF;">ITEM FLOW // 乌木罗盘 · 流转史</div>
            <div style="margin-top:8px;display:flex;align-items:baseline;gap:10px;">
              <span id="s5-count" class="mono" style="font-size:22px;font-weight:800;color:#F2FBFA;">6</span>
              <span style="font-size:15px;color:rgba(214,238,235,.62);">条流转记录 · 按章排序</span>
            </div>
          </div>
          <div id="s5-now-badge" class="mono" style="font-size:12px;letter-spacing:.14em;padding:6px 12px;border-radius:999px;border:1px solid rgba(92,242,227,.4);color:#5CF2E3;background:rgba(92,242,227,.08);">AUTO DERIVED</div>
        </div>

        <div id="s5-legend" style="display:flex;gap:8px;margin-top:16px;flex-wrap:wrap;">
          <span class="act act-gain">gained · 获得</span>
          <span class="act act-lost">lost · 失去</span>
          <span class="act act-trans">transferred · 接手</span>
          <span class="act act-held">held · 持有</span>
        </div>

        <div style="position:absolute;left:24px;top:162px;width:674px;height:1px;background:rgba(255,255,255,.10);"></div>

        <div id="s5-g-ch2" style="position:absolute;left:24px;top:180px;width:674px;">
          <div class="mono" style="font-size:12px;letter-spacing:.16em;color:rgba(214,238,235,.45);">第 2 章</div>
          <div style="margin-top:8px;display:flex;align-items:center;gap:10px;font-size:20px;">
            <span style="font-weight:800;color:#F2FBFA;">沈青梧</span>
            <span class="act act-gain">gained · 获得</span>
            <span style="color:rgba(214,238,235,.6);font-size:16px;">系统商城兑换 · -120 积分</span>
          </div>
        </div>

        <div id="s5-g-ch3" style="position:absolute;left:24px;top:284px;width:674px;">
          <div class="mono" style="font-size:12px;letter-spacing:.16em;color:rgba(214,238,235,.45);">第 3 章</div>
          <div style="margin-top:8px;display:flex;align-items:center;gap:10px;font-size:20px;">
            <span style="font-weight:800;color:#C9DBDB;">沈青梧</span>
            <span class="act act-held">held · 持有</span>
            <span style="color:rgba(214,238,235,.55);font-size:16px;">临时使用</span>
          </div>
          <div style="margin-top:9px;display:flex;align-items:center;gap:10px;font-size:20px;">
            <span style="font-weight:800;color:#5CF2E3;">顾行舟</span>
            <span class="act act-trans">transferred · 接手</span>
            <span class="act act-lost">lost · 失去</span>
            <span style="color:rgba(214,238,235,.55);font-size:16px;">沈青梧 → 顾行舟</span>
          </div>
        </div>

        <div id="s5-g-ch4" style="position:absolute;left:24px;top:432px;width:674px;">
          <div class="mono" style="font-size:12px;letter-spacing:.16em;color:rgba(214,238,235,.45);">第 4 章</div>
          <div style="margin-top:8px;display:flex;align-items:center;gap:10px;font-size:20px;">
            <span style="font-weight:800;color:#5CF2E3;">阿蘅</span>
            <span class="act act-trans">transferred · 接手</span>
            <span class="act act-lost">lost · 失去</span>
            <span style="color:rgba(214,238,235,.55);font-size:16px;">顾行舟 → 阿蘅</span>
          </div>
        </div>

        <div style="position:absolute;left:24px;top:544px;width:674px;height:1px;background:rgba(255,255,255,.10);"></div>

        <div id="s5-result" style="position:absolute;left:24px;top:562px;width:674px;display:flex;align-items:center;justify-content:space-between;">
          <div>
            <div class="mono" style="font-size:12px;letter-spacing:.18em;color:rgba(214,238,235,.5);">当前持有者 · 由流转史自动推导</div>
            <div style="margin-top:6px;display:flex;align-items:baseline;gap:12px;">
              <span style="font-size:42px;font-weight:900;color:#5CF2E3;text-shadow:0 0 26px rgba(92,242,227,.35);">阿蘅</span>
              <span class="mono" style="font-size:14px;color:rgba(214,238,235,.55);">1 人</span>
            </div>
          </div>
          <div style="width:112px;height:112px;border-radius:50%;border:2px solid rgba(92,242,227,.42);display:flex;align-items:center;justify-content:center;background:radial-gradient(circle, rgba(92,242,227,.18), rgba(92,242,227,.02) 70%);">
            <div style="text-align:center;">
              <div class="mono" style="font-size:12px;letter-spacing:.12em;color:rgba(214,238,235,.6);">CURRENT</div>
              <div style="font-size:26px;font-weight:900;color:#F2FBFA;margin-top:2px;">阿蘅</div>
            </div>
          </div>
        </div>
      </div>
  `)}`;

  track('s5-wf', [[t0, { op: 0, y: 44, s: 0.965 }], [t0 + 0.75, { op: 1, y: 0, s: 1 }, 'outExpo']]);
  cam('s5-cam', [
    [t0, { z: 1.0, fx: 0.5, fy: 0.5 }],
    [t0 + 1.0, { z: 1.25, fx: 0.52, fy: 0.48 }, 'inOutCubic'],
    [t0 + 7.6, { z: 1.25, fx: 0.52, fy: 0.48 }, 'linear'],
    [t0 + 8.4, { z: 1.27, fx: 0.53, fy: 0.49 }, 'inOutCubic'],
    [t1, { z: 1.28, fx: 0.535, fy: 0.49 }, 'outCubic'],
  ]);
  track('s5-panel', [[t0 + 0.9, { op: 0, x: 56, y: 0, s: 0.97 }], [t0 + 1.45, { op: 1, x: 0, y: 0, s: 1 }, 'outBack']]);
  pop('s5-legend', t0 + 1.1, { dur: 0.45, dy: 10 });
  track('s5-g-ch2', [[gCh2, { op: 0, x: 24 }], [gCh2 + 0.45, { op: 1, x: 0 }, 'outExpo']]);
  track('s5-g-ch3', [[gCh3, { op: 0, x: 24 }], [gCh3 + 0.45, { op: 1, x: 0 }, 'outExpo']]);
  track('s5-g-ch4', [[gCh4, { op: 0, x: 24 }], [gCh4 + 0.45, { op: 1, x: 0 }, 'outExpo']]);
  track('s5-result', [[gNow, { op: 0, y: 18, s: 0.96 }], [gNow + 0.55, { op: 1, y: 0, s: 1 }, 'outBack']]);
  track('s5-count', [[gCount, { op: 0.35, s: 1 }], [gCount + 0.22, { op: 1, s: 1.35 }, 'outExpo'], [gCount + 0.55, { s: 1 }, 'outBack']]);
  opac('s5-hl-ov', [[t0 + 1.2, { op: 0 }], [t0 + 1.6, { op: 1 }], [gCh2 + 0.3, { op: 1 }], [gCh2 + 0.7, { op: 0.55 }], [gNow, { op: 1 }]]);
  opac('s5-hl-list', [[t0 + 1.3, { op: 0 }], [t0 + 1.7, { op: 1 }], [gCh2, { op: 1 }], [gCh2 + 0.5, { op: 0 }]]);
  return html;
}

/* ------------------------------------------------------------------ */
/* S6 本地桌面                                                          */
/* ------------------------------------------------------------------ */

function sceneDesktop() {
  const [t0, t1] = T.desktop;
  const html = `
  ${headerBlock('s6', '05', '本地桌面', '六十三兆，数据在自己机器上。', t0 + 0.1, { size: 50 })}
  <div style="position:absolute;left:96px;top:226px;width:840px;">
    <div id="s6-num" class="mono" style="font-size:210px;font-weight:800;line-height:1;letter-spacing:-.04em;color:#F2FBFA;text-shadow:0 0 60px rgba(92,242,227,.30);">63<span style="font-size:72px;color:#5CF2E3;margin-left:12px;">MB</span></div>
    <div id="s6-sub" style="margin-top:18px;font-size:25px;font-weight:700;color:#8FF4EA;letter-spacing:.06em;">Tauri 2 · Rust + Bun · 单文件安装包</div>
    <div id="s6-chips" style="margin-top:34px;display:flex;gap:14px;flex-wrap:wrap;">
      <span class="big-chip" id="s6-c1">本地优先</span>
      <span class="big-chip" id="s6-c2">不用登录</span>
      <span class="big-chip" id="s6-c3">不限次数</span>
      <span class="big-chip" id="s6-c4">26 个插件</span>
    </div>
  </div>
  <div id="s6-term" class="hud-card" style="left:1044px;top:236px;width:780px;height:560px;padding:26px 30px;border-color:rgba(92,242,227,.38);">
    <div style="display:flex;align-items:center;gap:8px;margin-bottom:20px;">
      <span style="width:11px;height:11px;border-radius:50%;background:#FF5C7A;"></span>
      <span style="width:11px;height:11px;border-radius:50%;background:#FFC857;"></span>
      <span style="width:11px;height:11px;border-radius:50%;background:#5CF2E3;"></span>
      <span class="mono" style="margin-left:10px;font-size:13px;letter-spacing:.16em;color:rgba(214,238,235,.5);">YANZHOU TERMINAL</span>
    </div>
    <div class="mono" style="font-size:20px;line-height:2.0;color:#CFE8E6;">
      <div id="s6-l0" style="color:#5CF2E3;">$ yanzhou --status</div>
      <div id="s6-l1"><span style="color:#5CF2E3;">[OK]</span> version &nbsp;&nbsp;&nbsp;1.4.8</div>
      <div id="s6-l2"><span style="color:#5CF2E3;">[OK]</span> data &nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;C:\\Users\\you\\AppData\\Roaming\\NovelMuse</div>
      <div id="s6-l3"><span style="color:#5CF2E3;">[OK]</span> login &nbsp;&nbsp;&nbsp;&nbsp;&nbsp;not required</div>
      <div id="s6-l4"><span style="color:#5CF2E3;">[OK]</span> limits &nbsp;&nbsp;&nbsp;&nbsp;unlimited</div>
      <div id="s6-l5"><span style="color:#FFC857;">[OK]</span> plugins &nbsp;&nbsp;&nbsp;26 mounted</div>
      <div id="s6-l6" style="color:rgba(214,238,235,.45);">&gt; system ledger ready_</div>
    </div>
  </div>`;

  pop('s6-num', t0 + 0.25, { dy: 30, dur: 0.6 });
  fadeUp('s6-sub', t0 + 0.65, { dur: 0.6, dy: 18 });
  ['c1', 'c2', 'c3', 'c4'].forEach((c, i) => pop(`s6-${c}`, t0 + 1.05 + i * 0.16, { dy: 14, dur: 0.4 }));
  track('s6-term', [[t0 + 0.45, { op: 0, x: 60, y: 0, s: 0.97 }], [t0 + 1.0, { op: 1, x: 0, y: 0, s: 1 }, 'outExpo']]);
  ['l0', 'l1', 'l2', 'l3', 'l4', 'l5', 'l6'].forEach((id, i) => fadeUp(`s6-${id}`, t0 + 1.0 + i * 0.17, { dur: 0.3, dy: 8, dx: -10 }));
  return html;
}

/* ------------------------------------------------------------------ */
/* S7 片尾                                                              */
/* ------------------------------------------------------------------ */

function sceneOutro() {
  const [t0, t1] = T.outro;
  const html = `
  <div style="position:absolute;inset:0;background:radial-gradient(52% 52% at 50% 42%, rgba(92,242,227,.14), rgba(0,0,0,0) 70%), radial-gradient(34% 34% at 74% 70%, rgba(255,200,87,.08), rgba(0,0,0,0) 72%);"></div>
  <svg width="1920" height="1080" viewBox="0 0 1920 1080" style="position:absolute;left:0;top:0;">
    <g id="ot-ring" style="transform-origin:960px 360px;">
      <circle cx="960" cy="360" r="290" fill="none" stroke="rgba(92,242,227,.22)" stroke-width="2" stroke-dasharray="12 20"/>
      <circle cx="960" cy="360" r="360" fill="none" stroke="rgba(255,200,87,.12)" stroke-width="1.5" stroke-dasharray="4 16"/>
    </g>
  </svg>
  <div id="ot-title" class="bold" style="position:absolute;left:0;top:198px;width:1920px;text-align:center;font-size:196px;line-height:1.1;letter-spacing:.08em;color:#F2FBFA;white-space:nowrap;text-shadow:0 0 64px rgba(92,242,227,.30);">
    ${chars('砚舟', { t: t0 + 0.2, stagger: 0.1, dur: 0.65, dy: 26, blur: 10, s: 1.04, prefix: 'ot1' })}
  </div>
  <div id="ot-seal" style="position:absolute;left:1160px;top:386px;width:64px;height:64px;border-radius:12px;background:#A64B41;color:#F7F2E8;font-family:'Noto Serif SC','SimSun',serif;font-weight:700;font-size:28px;display:flex;align-items:center;justify-content:center;box-shadow:0 10px 24px rgba(166,75,65,.38);">砚</div>
  <div id="ot-slogan" class="bold" style="position:absolute;left:0;top:496px;width:1920px;text-align:center;font-size:46px;font-weight:800;letter-spacing:.08em;color:#EAF6F4;white-space:nowrap;">以笔为舟，把系统文写成一本明白账。</div>
  <div id="ot-chips" style="position:absolute;left:0;top:586px;width:1920px;display:flex;justify-content:center;gap:18px;">
    <span class="big-chip" id="ot-c1">积分算得清</span>
    <span class="big-chip" id="ot-c2">物品有来路</span>
    <span class="big-chip" id="ot-c3">转手有迹可循</span>
  </div>

  <div id="ot-card" class="hud-card" style="left:560px;top:692px;width:800px;height:142px;padding:22px 28px;display:flex;align-items:center;justify-content:space-between;border-color:rgba(92,242,227,.4);box-shadow:0 28px 80px rgba(0,0,0,.6), 0 0 46px rgba(92,242,227,.12);">
    <div style="display:flex;align-items:center;gap:18px;">
      <div style="width:62px;height:62px;border-radius:16px;background:rgba(92,242,227,.10);border:1px solid rgba(92,242,227,.35);display:flex;align-items:center;justify-content:center;color:#5CF2E3;">
        <svg width="34" height="34" viewBox="0 0 24 24" fill="currentColor"><path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56v-2.17c-3.2.7-3.87-1.36-3.87-1.36-.52-1.33-1.28-1.68-1.28-1.68-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.77 2.7 1.26 3.36.96.1-.75.4-1.26.73-1.55-2.55-.29-5.24-1.28-5.24-5.7 0-1.26.45-2.29 1.19-3.1-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.18 1.18a11 11 0 0 1 5.8 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.59.23 2.76.11 3.05.74.81 1.19 1.84 1.19 3.1 0 4.43-2.7 5.4-5.27 5.69.42.36.79 1.07.79 2.16v3.2c0 .31.21.68.8.56A11.5 11.5 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5z"/></svg>
      </div>
      <div>
        <div style="font-size:28px;font-weight:800;color:#F2FBFA;">hemppp / yanzhou</div>
        <div style="font-size:16px;color:rgba(214,238,235,.62);margin-top:4px;">本地优先的小说写作台 · 开源 · 免费</div>
      </div>
    </div>
    <div id="ot-btn" style="display:flex;align-items:center;gap:10px;padding:15px 24px;border-radius:14px;background:#5CF2E3;color:#051016;font-size:21px;font-weight:900;box-shadow:0 0 0 0 rgba(92,242,227,.5), 0 10px 30px rgba(92,242,227,.25);">
      <span style="display:inline-flex;">${ICON.star}</span><span>点个 Star</span>
    </div>
  </div>

  <div id="ot-toast" class="hud-card" style="left:1218px;top:656px;width:560px;height:72px;padding:0 22px;display:flex;align-items:center;gap:12px;border-color:rgba(255,200,87,.55);box-shadow:0 20px 60px rgba(0,0,0,.6), 0 0 36px rgba(255,200,87,.16);">
    <span style="display:inline-flex;color:#FFC857;">${ICON.warn}</span>
    <span style="font-size:20px;font-weight:800;color:#FFD57F;">系统提示：道友请留步，点个 Star 再走。</span>
  </div>

  <div id="ot-foot" class="mono" style="position:absolute;left:0;top:868px;width:1920px;text-align:center;font-size:14px;letter-spacing:.28em;color:rgba(160,205,205,.5);">本片由砚舟 1.4.8 实机录制 · 原创合成配乐</div>`;

  track('ot-ring', [[t0, { rot: -6, s: 0.96 }], [t1, { rot: 8, s: 1.04 }, 'linear']]);
  track('ot-title', [[t0, { y: 0, s: 1 }], [t1, { y: -6, s: 1.01 }, 'linear']]);
  track('ot-seal', [[t0 + 0.85, { op: 0, s: 1.8, rot: -14 }], [t0 + 1.05, { op: 1, s: 1, rot: -5 }, 'outExpo'], [t0 + 1.12, { s: 0.94 }], [t0 + 1.25, { s: 1 }, 'outBack']]);
  fadeUp('ot-slogan', t0 + 1.2, { dur: 0.7, dy: 18 });
  fadeUp('ot-c1', VOICE.outro1 + 0.1, { dur: 0.4, dy: 12 });
  fadeUp('ot-c2', VOICE.outro1 + 1.35, { dur: 0.4, dy: 12 });
  fadeUp('ot-c3', VOICE.outro1 + 2.4, { dur: 0.4, dy: 12 });
  track('ot-card', [[OUTRO.card, { op: 0, y: 28, s: 0.96 }], [OUTRO.card + 0.55, { op: 1, y: 0, s: 1 }, 'outBack']]);
  track('ot-btn', [[OUTRO.btn, { s: 1 }], [OUTRO.btn + 0.15, { s: 1.12 }, 'outExpo'], [OUTRO.btn + 0.45, { s: 1 }, 'outBack']]);
  track('ot-toast', [[OUTRO.toast, { op: 0, x: 30, y: 0, s: 0.94 }], [OUTRO.toast + 0.45, { op: 1, x: 0, y: 0, s: 1 }, 'outBack']]);
  fadeUp('ot-foot', t0 + 1.3, { dur: 0.6, dy: 8 });
  return html;
}

/* ------------------------------------------------------------------ */
/* 页面组装                                                             */
/* ------------------------------------------------------------------ */

const scenes = [
  { id: 'sc-hook', t0: T.hook[0], t1: T.hook[1], html: sceneHook(), fadeIn: 0.01, fadeOut: 0.3 },
  { id: 'sc-brand', t0: T.brand[0], t1: T.brand[1], html: sceneBrand(), fadeIn: 0.3, fadeOut: 0.3 },
  { id: 'sc-overview', t0: T.overview[0], t1: T.overview[1], html: sceneOverview(), fadeIn: 0.01, fadeOut: 0.25 },
  { id: 'sc-credits', t0: T.credits[0], t1: T.credits[1], html: sceneCredits(), fadeIn: 0.01, fadeOut: 0.25 },
  { id: 'sc-acquire', t0: T.acquire[0], t1: T.acquire[1], html: sceneAcquire(), fadeIn: 0.01, fadeOut: 0.25 },
  { id: 'sc-transfer', t0: T.transfer[0], t1: T.transfer[1], html: sceneTransfer(), fadeIn: 0.01, fadeOut: 0.25 },
  { id: 'sc-desktop', t0: T.desktop[0], t1: T.desktop[1], html: sceneDesktop(), fadeIn: 0.01, fadeOut: 0.25 },
  { id: 'sc-outro', t0: T.outro[0], t1: T.outro[1], html: sceneOutro(), fadeIn: 0.25, fadeOut: 0.01 },
];

const scenesHtml = scenes.map((s) => `<div class="scene" id="${s.id}">${s.html}</div>`).join('\n');
const scenesMeta = scenes.map((s) => ({ id: s.id, t0: s.t0, t1: s.t1, fadeIn: s.fadeIn, fadeOut: s.fadeOut }));

const page = `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<title>砚舟 · 宣传片 v4（系统文台账篇）</title>
<style>
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; width: 100%; height: 100%; background: #04070C; overflow: hidden; }
  #stage { position: relative; width: 1920px; height: 1080px; overflow: hidden; background: #05080F;
    font-family: 'Noto Sans SC', 'Microsoft YaHei', 'PingFang SC', sans-serif; color: #EAF6F4;
    -webkit-font-smoothing: antialiased; text-rendering: geometricPrecision; }
  #bg { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; z-index: 0; }
  .scene { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; z-index: 2; visibility: hidden; }
  .mono { font-family: 'Cascadia Mono', 'JetBrains Mono', Consolas, 'Courier New', monospace; }
  .bold { font-family: 'Noto Sans SC', 'Microsoft YaHei', 'PingFang SC', sans-serif; }
  .c { display: inline-block; white-space: pre; }
  .wf { position: absolute; border-radius: 18px; background: #080C13; overflow: hidden; transform-origin: 50% 50%;
    box-shadow: 0 60px 140px rgba(0,0,0,.72), 0 22px 48px rgba(0,0,0,.5), 0 0 0 1px rgba(92,242,227,.30), 0 0 110px rgba(92,242,227,.12); }
  .wf-inner { position: absolute; left: 0; top: 0; right: 0; bottom: 0; overflow: hidden; border-radius: 18px; }
  .wf-glare { position: absolute; left: 0; top: 0; right: 0; bottom: 0; border-radius: 18px; pointer-events: none;
    box-shadow: inset 0 0 0 1px rgba(255,255,255,.10), inset 0 1px 0 rgba(255,255,255,.18); z-index: 5; }
  .cam { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; transform-origin: 0 0; }
  .cam img.shot { position: absolute; left: 0; top: 0; width: 1920px; height: 1080px; display: block; user-select: none; }
  .hud-card { position: absolute; background: rgba(7,13,21,.975); border: 1px solid rgba(92,242,227,.38); border-radius: 16px;
    box-shadow: 0 24px 70px rgba(0,0,0,.55), inset 0 1px 0 rgba(255,255,255,.06); z-index: 20; }
  .hl { position: absolute; border: 2px solid #5CF2E3; border-radius: 10px; pointer-events: none; z-index: 8; }
  .hl-cyan { border-color: #5CF2E3; box-shadow: 0 0 0 3px rgba(92,242,227,.14), 0 0 24px rgba(92,242,227,.34); background: rgba(92,242,227,.05); }
  .hl-amber { border-color: #FFC857; box-shadow: 0 0 0 3px rgba(255,200,87,.14), 0 0 24px rgba(255,200,87,.32); background: rgba(255,200,87,.05); }
  .hl-red { border-color: #FF5C7A; box-shadow: 0 0 0 3px rgba(255,92,122,.15), 0 0 26px rgba(255,92,122,.36); background: rgba(255,92,122,.06); }
  .act { display: inline-flex; align-items: center; padding: 3px 10px; border-radius: 999px; font-size: 13px; font-weight: 700; letter-spacing: .02em; white-space: nowrap; }
  .act-gain { color: #7FF5C8; background: rgba(92,242,175,.10); border: 1px solid rgba(92,242,175,.38); }
  .act-lost { color: #FF7A92; background: rgba(255,92,122,.10); border: 1px solid rgba(255,92,122,.40); }
  .act-trans { color: #5CF2E3; background: rgba(92,242,227,.10); border: 1px solid rgba(92,242,227,.42); }
  .act-held { color: #FFC857; background: rgba(255,200,87,.09); border: 1px solid rgba(255,200,87,.36); }
  .big-chip { display: inline-flex; align-items: center; padding: 12px 24px; border-radius: 999px; border: 1px solid rgba(92,242,227,.34);
    background: rgba(92,242,227,.07); color: #9FF5EC; font-size: 22px; font-weight: 700; letter-spacing: .04em; }
  .chl { position: absolute; top: 0; font-size: 13px; letter-spacing: .16em; color: rgba(214,238,235,.34); white-space: nowrap; }
  .chl.on { color: #5CF2E3; }
  .kline { position: absolute; left: 0; top: 1044px; height: 2px; background: rgba(214,238,235,.12); overflow: hidden; }
  #progress { height: 100%; width: 0; background: linear-gradient(90deg, #5CF2E3, #FFC857); box-shadow: 0 0 12px rgba(92,242,227,.6); }
</style>
</head>
<body>
<div id="stage">
  <canvas id="bg" width="1920" height="1080"></canvas>
  ${scenesHtml}
  <div id="chrome" style="position:absolute;left:0;top:0;width:1920px;height:1080px;z-index:60;pointer-events:none;">
    <div style="position:absolute;left:96px;top:16px;display:flex;align-items:center;gap:14px;">
      <span class="bold" style="font-size:30px;font-weight:900;letter-spacing:.06em;color:#F2FBFA;">砚舟</span>
      <span style="width:1px;height:20px;background:rgba(92,242,227,.35)"></span>
      <span class="mono" style="font-size:12px;letter-spacing:.28em;color:rgba(160,205,205,.62);">YANZHOU // SYSTEM LEDGER</span>
    </div>
    <div class="mono" style="position:absolute;right:96px;top:20px;display:flex;align-items:center;gap:10px;font-size:12px;letter-spacing:.2em;color:rgba(160,205,205,.62);">
      <span style="width:8px;height:8px;border-radius:50%;background:#5CF2E3;box-shadow:0 0 10px #5CF2E3;"></span><span>V1.4.8</span>
    </div>
    <div style="position:absolute;left:96px;right:96px;top:1030px;height:18px;">
      ${chapters.map((c, i) => `<span class="chl" id="chl${i}" style="left:${((c.t / DURATION) * 100).toFixed(3)}%">${c.n} ${c.name}</span>`).join('')}
    </div>
    <div class="kline" style="width:calc(100% - 192px); left:96px;"><div id="progress"></div></div>
    <div id="timecode" class="mono" style="position:absolute;right:96px;top:1028px;font-size:13px;letter-spacing:.14em;color:rgba(160,205,205,.55)">00:00 / 00:00</div>
  </div>
</div>
<script>
const TL = ${JSON.stringify({ duration: DURATION, scenes: scenesMeta, tracks: [...tracks.values()], chapters })};
const META = ${JSON.stringify({ T, VOICE, OUTRO })};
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
      for (const k in b[1]) { const va = a[1][k] ?? 0, vb = b[1][k] ?? 0; out[k] = va + (vb - va) * e; }
      for (const k in a[1]) if (!(k in out)) out[k] = a[1][k];
      return out;
    }
  }
  return last[1];
}

/* ---------------- 赛博 HUD 背景 ---------------- */
const bgCanvas = document.getElementById('bg');
const bgCtx = bgCanvas.getContext('2d');
const PARTS = Array.from({ length: 54 }, (_, i) => ({ x: (i * 197 + 53) % 1920, y: (i * 271 + 89) % 1080, sp: 14 + (i % 7) * 5, r: 1 + (i % 3) * 0.6, ph: i * 1.9 }));
function glow(ctx, x, y, r, c) {
  const g = ctx.createRadialGradient(x, y, 0, x, y, r);
  g.addColorStop(0, 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + c[3] + ')');
  g.addColorStop(0.55, 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + (c[3] * 0.32) + ')');
  g.addColorStop(1, 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',0)');
  ctx.fillStyle = g; ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill();
}
function drawBg(t) {
  const ctx = bgCtx, W = 1920, H = 1080;
  const g = ctx.createLinearGradient(0, 0, 0, H);
  g.addColorStop(0, '#04070D'); g.addColorStop(0.55, '#060B14'); g.addColorStop(1, '#04070C');
  ctx.fillStyle = g; ctx.fillRect(0, 0, W, H);
  glow(ctx, 0.78 * W + Math.sin(t * 0.09) * 140, 0.24 * H + Math.cos(t * 0.07) * 70, 760, [92, 242, 227, 0.15]);
  glow(ctx, 0.16 * W + Math.cos(t * 0.06) * 120, 0.82 * H + Math.sin(t * 0.08) * 60, 620, [255, 200, 87, 0.075]);
  glow(ctx, 0.5 * W + Math.sin(t * 0.05 + 1.4) * 200, 0.52 * H, 820, [46, 70, 150, 0.16]);
  // 透视网格
  ctx.save();
  ctx.strokeStyle = 'rgba(92,242,227,0.055)';
  ctx.lineWidth = 1;
  const off = (t * 18) % 64;
  for (let x = -64 + off; x < W + 64; x += 64) { ctx.beginPath(); ctx.moveTo(x, 0); ctx.lineTo(x, H); ctx.stroke(); }
  for (let y = -64 + off * 0.6; y < H + 64; y += 64) { ctx.beginPath(); ctx.moveTo(0, y); ctx.lineTo(W, y); ctx.stroke(); }
  ctx.restore();
  // 数据粒子
  for (const p of PARTS) {
    const y = ((p.y - t * p.sp) % 1080 + 1080) % 1080;
    const x = p.x + Math.sin(t * 0.5 + p.ph) * 16;
    const a = 0.12 + 0.28 * (0.5 + 0.5 * Math.sin(t * 1.2 + p.ph * 2.0));
    ctx.fillStyle = p.ph % 3 < 1 ? 'rgba(255,200,87,' + a.toFixed(3) + ')' : 'rgba(92,242,227,' + a.toFixed(3) + ')';
    ctx.fillRect(x, y, p.r * 2.4, p.r * 0.9);
  }
  // 扫描线
  const sy = (t * 70) % 1180 - 40;
  const sg = ctx.createLinearGradient(0, sy - 30, 0, sy + 30);
  sg.addColorStop(0, 'rgba(92,242,227,0)'); sg.addColorStop(0.5, 'rgba(92,242,227,0.045)'); sg.addColorStop(1, 'rgba(92,242,227,0)');
  ctx.fillStyle = sg; ctx.fillRect(0, sy - 30, W, 60);
  const vg = ctx.createRadialGradient(W / 2, H * 0.48, H * 0.36, W / 2, H * 0.5, H * 1.02);
  vg.addColorStop(0, 'rgba(0,0,0,0)'); vg.addColorStop(1, 'rgba(0,0,0,0.46)');
  ctx.fillStyle = vg; ctx.fillRect(0, 0, W, H);
}

/* ---------------- 分镜内自定义动效（逐帧确定性） ---------------- */
function setBox(id, show, top, color) {
  const n = el(id); if (!n) return;
  n.style.opacity = show ? 1 : 0;
  if (show) {
    if (top != null) n.style.top = top + 'px';
    if (color) { n.style.borderColor = color; n.style.boxShadow = '0 0 0 3px ' + color + '22, 0 0 24px ' + color + '55'; }
  }
}
function promoCustom(t) {
  // Hook 故障文字
  const badBal = el('hk-bad-bal');
  if (badBal) badBal.textContent = Math.floor(t * 5) % 2 === 0 ? '-20' : 'ERR';
  const badOwner = el('hk-bad-owner');
  if (badOwner) { const arr = ['???', '沈青梧', '顾行舟', '阿蘅', '???']; badOwner.textContent = arr[Math.floor(t * 3.1) % arr.length]; }

  // 积分结余
  const c0 = META.T.credits[0];
  const rowTops = [252, 295, 338, 381, 424, 467, 510];
  const balances = [100, 100, -20, 130, 430, 190, 690];
  const kinds = ['gain', 'gift', 'spend', 'gain', 'gain', 'spend', 'gain'];
  const stepTimes = [6.25, 6.75, 7.25, 7.75, 8.25, 8.75, 9.25].map(x => c0 + x);
  const colBal = el('cr-hl-col');
  if (colBal) colBal.style.opacity = (t >= c0 + 5.9 && t <= c0 + 10.7) ? 1 : 0;

  const big = el('cr-big'), sub = el('cr-big-sub'), alert = el('cr-alert'), ok = el('cr-ok');
  let activeIdx = -1;
  for (let i = 0; i < stepTimes.length; i++) if (t >= stepTimes[i]) activeIdx = i;
  const inScan1 = t >= c0 + 0.9 && t < c0 + 5.9;
  const inSteps = t >= stepTimes[0] && t < stepTimes[6] + 0.45;
  const inNeg = t >= c0 + 11.45 && t < c0 + 15.55;
  const inFinal = t >= c0 + 15.75 && t <= c0 + 18.6;
  let nowIdx = -1;
  if (inScan1) nowIdx = Math.floor((t - (c0 + 0.9)) / 0.68) % 7;
  if (inSteps) nowIdx = activeIdx;
  if (inNeg) nowIdx = 2;
  if (inFinal) nowIdx = 6;
  const kindColor = { gain: '#5CF2E3', gift: '#FFC857', spend: '#FF5C7A' };
  if (nowIdx >= 0) {
    setBox('cr-row-now', true, rowTops[nowIdx], kindColor[kinds[nowIdx]]);
    const lbl = el('cr-row-now-label');
    if (lbl) {
      lbl.style.opacity = 1;
      lbl.style.left = '752px';
      lbl.style.top = (rowTops[nowIdx] + 10) + 'px';
      lbl.style.color = kindColor[kinds[nowIdx]];
      lbl.textContent = inNeg ? '⚠ -20' : inFinal ? '最终 690' : inSteps ? ('余 ' + balances[nowIdx]) : '流水';
    }
  } else {
    setBox('cr-row-now', false);
    const lbl = el('cr-row-now-label'); if (lbl) lbl.style.opacity = 0;
  }
  if (el('cr-hl-gift')) el('cr-hl-gift').style.opacity = (t >= stepTimes[1] - 0.05 && t < stepTimes[2] - 0.02) ? 1 : 0;
  if (el('cr-hl-neg')) el('cr-hl-neg').style.opacity = inNeg ? 1 : 0;
  if (el('cr-hl-final')) el('cr-hl-final').style.opacity = inFinal ? 1 : 0;
  if (big) {
    if (inNeg) { big.textContent = '-20'; big.style.color = '#FF5C7A'; sub.textContent = '结余为负 · 中途透支'; }
    else if (inFinal) { big.textContent = '690'; big.style.color = '#5CF2E3'; sub.textContent = '最终结余'; }
    else if (activeIdx >= 0) {
      big.textContent = String(balances[activeIdx]);
      big.style.color = balances[activeIdx] < 0 ? '#FF5C7A' : '#F2FBFA';
      sub.textContent = '实时结余';
    } else { big.textContent = '7'; big.style.color = '#F2FBFA'; sub.textContent = '条流水 · 按章重放'; }
  }
  if (alert) alert.style.opacity = inNeg ? 1 : 0;
  if (ok) ok.style.opacity = inFinal ? 1 : 0;

  // 流转面板：六条计数脉冲
  const cnt = el('s5-count');
  if (cnt) {
    const g = META.VOICE.transfer2 - META.T.transfer[0] + 5.65;
    const d = t - (META.T.transfer[0] + g);
    cnt.style.color = d >= 0 && d < 0.9 ? '#5CF2E3' : '#F2FBFA';
  }
  const badge = el('s5-now-badge');
  if (badge) {
    const g = META.T.transfer[0] + (META.VOICE.transfer2 - META.T.transfer[0] + 6.55);
    const on = t >= g;
    badge.style.color = on ? '#051016' : '#5CF2E3';
    badge.style.background = on ? '#5CF2E3' : 'rgba(92,242,227,.08)';
    badge.textContent = on ? 'DERIVED · 阿蘅' : 'AUTO DERIVED';
  }
}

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
    const fin = sc.fadeIn == null ? 0.25 : sc.fadeIn;
    const fout = sc.fadeOut == null ? 0.25 : sc.fadeOut;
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
      const half = 0.5 / z;
      const fx = Math.min(1 - half, Math.max(half, st.fx ?? 0.5));
      const fy = Math.min(1 - half, Math.max(half, st.fy ?? 0.5));
      const s = (fw / 1920) * z;
      const tx = fw / 2 - fx * 1920 * s;
      const ty = (fw * 1080 / 1920) / 2 - fy * 1080 * s;
      node.style.transform = 'translate(' + tx.toFixed(2) + 'px,' + ty.toFixed(2) + 'px) scale(' + s.toFixed(5) + ')';
    } else if (tr.type === 'none') {
      // 只控制 op 等
    } else {
      const x = st.x ?? 0, y = st.y ?? 0, s = st.s ?? 1, rot = st.rot ?? 0, blur = st.blur ?? 0;
      node.style.transform = 'translate3d(' + x.toFixed(2) + 'px,' + y.toFixed(2) + 'px,0) rotate(' + rot.toFixed(2) + 'deg) scale(' + s.toFixed(4) + ')';
      node.style.filter = blur > 0.02 ? 'blur(' + blur.toFixed(2) + 'px)' : 'none';
    }
  }
  const prog = el('progress');
  if (prog) prog.style.width = (clamp01(t / TL.duration) * 100).toFixed(3) + '%';
  const tc = el('timecode');
  if (tc) {
    const fmt = (v) => { const s = Math.floor(v); const m = Math.floor(s / 60); const ss = s % 60; return String(m).padStart(2, '0') + ':' + String(ss).padStart(2, '0'); };
    tc.textContent = fmt(t) + ' / ' + fmt(TL.duration);
  }
  for (let i = 0; i < TL.chapters.length; i++) {
    const c = TL.chapters[i];
    const node = el('chl' + i);
    if (node) node.className = 'chl' + (t >= c.t && t < c.t1 ? ' on' : '');
  }
  promoCustom(t);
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

const outFile = path.join(OUT_DIR, 'yanzhou-promo-v4.html');
fs.writeFileSync(outFile, page, 'utf8');
console.log(`[promo-v4] 合成页 → ${path.relative(ROOT, outFile)}（${(page.length / 1024).toFixed(0)} KB，${DURATION}s，${tracks.size} 条轨道）`);

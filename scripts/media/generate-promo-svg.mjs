#!/usr/bin/env node
/**
 * 砚舟宣传片（SVG 动画）生成器。
 *
 * 产物：
 *   docs/media/yanzhou-promo.svg   独立 SVG，浏览器直接播放（27s，1920×1080）
 *   docs/media/yanzhou-promo.html  带控制条的播放器（内联 SVG，可暂停/重播）
 *
 * 设计口径：空山雨后 · 水墨主题；纸色底、墨色字、青灰强调色、朱砂印章。
 * 动画全部用 SMIL（<animate>/<animateTransform>/<set>），不依赖脚本与外部资源。
 *
 * 用法：
 *   node scripts/media/generate-promo-svg.mjs
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'docs', 'media');

const W = 1920;
const H = 1080;
const DUR = 27;

const C = {
  paper: '#F3F1EA',
  paper2: '#FBFAF6',
  ink: '#20261F',
  ink2: '#4C544C',
  mute: '#8B9188',
  line: '#DAD6CB',
  teal: '#2F6A70',
  teal2: '#5E9296',
  red: '#A64B41',
  soft: '#EFEDE5',
  soft2: '#E7E4DA',
};

const BRUSH = "STXingkai, '华文行楷', KaiTi, '楷体', 'Songti SC', serif";
const SERIF = "'Songti SC', 'SimSun', 'Noto Serif SC', serif";
const SANS = "'Microsoft YaHei', 'PingFang SC', 'Noto Sans SC', sans-serif";
const MONO = "'Cascadia Mono', 'JetBrains Mono', Consolas, monospace";
const EASE = '0.22 0.8 0.25 1';

/* ------------------------------------------------------------------ */
/* SMIL helpers                                                        */
/* ------------------------------------------------------------------ */

function keyTimes(n) {
  if (n === 2) return '0;1';
  if (n === 3) return '0;.5;1';
  if (n === 4) return '0;.33;.67;1';
  return Array.from({ length: n }, (_, i) => (i / (n - 1)).toFixed(3)).join(';');
}

function anim(attr, values, begin, dur, opts = {}) {
  const n = values.split(';').length;
  const splines = Array.from({ length: n - 1 }, () => opts.ease || EASE).join(';');
  return `<animate attributeName="${attr}" values="${values}" keyTimes="${keyTimes(n)}" begin="${begin}s" dur="${dur}s" fill="freeze" calcMode="${opts.linear ? 'linear' : 'spline'}"${
    opts.linear ? '' : ` keySplines="${splines}"`
  }${opts.repeat ? ` repeatCount="${opts.repeat}"` : ''}/>`;
}

const fadeIn = (begin, dur = 0.7, to = '1') => anim('opacity', `0;${to}`, begin, dur);
const fadeOut = (begin, dur = 0.5) => anim('opacity', '1;0', begin, dur);
const moveY = (begin, dur = 0.8, dy = 22) =>
  `<animateTransform attributeName="transform" type="translate" values="0 ${dy};0 0" keyTimes="0;1" begin="${begin}s" dur="${dur}s" fill="freeze" calcMode="spline" keySplines="${EASE}"/>`;
const moveX = (begin, dur = 0.8, dx = 28) =>
  `<animateTransform attributeName="transform" type="translate" values="${dx} 0;0 0" keyTimes="0;1" begin="${begin}s" dur="${dur}s" fill="freeze" calcMode="spline" keySplines="${EASE}"/>`;

/** 进入：淡入 + 上移（作用在无静态 transform 的内层组上）。 */
const enter = (begin, dur = 0.8, dy = 22) => fadeIn(begin, dur) + moveY(begin, dur, dy);

/** 场景：在 inT 淡入、outT 淡出（后写出的动画优先级更高）。 */
const scene = (inT, outT, body) =>
  `<g opacity="0">${fadeIn(inT, 0.7)}${fadeOut(outT, 0.55)}${body}</g>`;

/* ------------------------------------------------------------------ */
/* Mask (soft-edge reveal)                                             */
/* ------------------------------------------------------------------ */

let maskSeq = 0;
const maskDefs = [];

function revealMask(x, y, w, h, begin, dur, blurId = 'edgeBlur') {
  const id = `rm${++maskSeq}`;
  maskDefs.push(
    `<mask id="${id}" maskUnits="userSpaceOnUse"><rect x="${x}" y="${y}" width="0" height="${h}" fill="#fff" filter="url(#${blurId})">${anim(
      'width',
      `0;${w}`,
      begin,
      dur,
    )}</rect></mask>`,
  );
  return `url(#${id})`;
}

function textWidth(text, size, spacingEm = 0.06) {
  const spacing = size * spacingEm;
  return text.length * size + (text.length - 1) * spacing + 32;
}

/* ------------------------------------------------------------------ */
/* Shared building blocks                                              */
/* ------------------------------------------------------------------ */

function background() {
  return `
  <rect width="${W}" height="${H}" fill="url(#paperGrad)"/>
  <g fill="${C.ink}" opacity="0.09">
    <path d="M0 1004 C 210 918 352 952 520 892 C 690 832 806 918 968 876 C 1150 828 1272 902 1436 862 C 1614 818 1762 878 1920 840 L1920 1080 L0 1080 Z">
      <animateTransform attributeName="transform" type="translate" values="0 0;26 0;0 0" dur="${DUR}s" repeatCount="indefinite"/>
    </path>
  </g>
  <g fill="${C.ink}" opacity="0.055">
    <path d="M0 1042 C 240 982 400 1016 610 968 C 800 924 940 990 1120 952 C 1320 910 1480 976 1640 940 C 1780 908 1860 928 1920 916 L1920 1080 L0 1080 Z">
      <animateTransform attributeName="transform" type="translate" values="0 0;-18 0;0 0" dur="${DUR}s" repeatCount="indefinite"/>
    </path>
  </g>
  <g fill="#FFFFFF" opacity="0.5">
    <ellipse cx="520" cy="1012" rx="360" ry="26">
      <animateTransform attributeName="transform" type="translate" values="0 0;60 0;0 0" dur="${DUR}s" repeatCount="indefinite"/>
    </ellipse>
    <ellipse cx="1360" cy="1040" rx="420" ry="22" opacity="0.7">
      <animateTransform attributeName="transform" type="translate" values="0 0;-48 0;0 0" dur="${DUR}s" repeatCount="indefinite"/>
    </ellipse>
  </g>
  <rect width="${W}" height="${H}" filter="url(#grain)" opacity="0.32"/>
  <rect width="${W}" height="${H}" fill="url(#vignette)"/>`;
}

function indexLabel(text, t) {
  return `
  <g transform="translate(160 300)">
    <g opacity="0">${enter(t, 0.65, 14)}
      <rect x="0" y="-9" width="34" height="2" rx="1" fill="${C.teal}" opacity="0.9"/>
      <text x="52" y="0" font-family="${SANS}" font-size="14" letter-spacing="0.34em" fill="${C.teal}">${text}</text>
    </g>
  </g>`;
}

function captionTitle(title, t, y = 470) {
  const w = textWidth(title, 62, 0.08);
  const mask = revealMask(160, y - 78, w, 104, t + 0.1, 1.05);
  return `
  <g mask="${mask}">
    <text x="160" y="${y}" font-family="${SERIF}" font-size="62" font-weight="600" letter-spacing="0.08em" fill="${C.ink}">${title}</text>
  </g>`;
}

function captionLines(lines, t, y = 552) {
  return lines
    .map(
      (line, i) => `
    <g transform="translate(160 ${y + i * 50})">
      <g opacity="0">${enter(t + 0.28 + i * 0.12, 0.7, 14)}
        <text x="0" y="0" font-family="${SANS}" font-size="23" letter-spacing="0.02em" fill="${C.ink2}">${line}</text>
      </g>
    </g>`,
    )
    .join('');
}

/* ------------------------------------------------------------------ */
/* Scene 1 · 题字                                                       */
/* ------------------------------------------------------------------ */

function sceneHero() {
  const titleMask = revealMask(680, 380, 560, 250, 0.35, 1.35);
  return `
  <g opacity="0">${fadeIn(0, 0.4)}${fadeOut(4.05, 0.55)}
    <g transform="translate(960 500)">
      <circle r="268" fill="none" stroke="${C.ink}" stroke-opacity="0.11" stroke-width="2" pathLength="1" stroke-dasharray="1" stroke-dashoffset="1">
        ${anim('stroke-dashoffset', '1;0', 0.2, 2.1)}
      </circle>
      <circle r="238" fill="none" stroke="${C.ink}" stroke-opacity="0.05" stroke-width="1"/>
    </g>

    <g transform="translate(960 336)">
      <g opacity="0">${enter(0.9, 0.8, 12)}
        <text text-anchor="middle" font-family="${SANS}" font-size="17" letter-spacing="0.42em" fill="${C.mute}">本地优先的小说写作台</text>
      </g>
    </g>

    <g mask="${titleMask}">
      <text x="960" y="590" text-anchor="middle" font-family="${BRUSH}" font-size="232" letter-spacing="0.06em" fill="${C.ink}">砚舟</text>
    </g>

    <g transform="translate(960 704)">
      <g opacity="0">${enter(1.55, 0.85, 16)}
        <text text-anchor="middle" font-family="${SERIF}" font-size="30" letter-spacing="0.4em" fill="${C.ink2}">以笔为舟 · 思绪如雨处</text>
      </g>
    </g>

    <rect x="824" y="758" width="0" height="2" rx="1" fill="${C.teal}" opacity="0.85">
      ${anim('width', '0;272', 2.25, 0.9)}
    </rect>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* Scene 2 · 编辑器                                                     */
/* ------------------------------------------------------------------ */

const PROSE = [
  '雨是入夜后开始的。起初只是窗玻璃上一层薄雾，',
  '后来连成线，把整条巷子洗成一片发亮的黑。',
  '他放下伞，没有推门。檐下的水一滴一滴砸在石阶上，',
  '像谁在数着一段还没开始的往事。',
];

function iconHome() {
  return `<path d="M-7 0 L0 -7 L7 0 M-4 -1 V6 H4 V-1" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>`;
}
function iconDoc() {
  return `<rect x="-6" y="-8" width="12" height="16" rx="2" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M-3 -3 H3 M-3 1 H3 M-3 5 H1" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>`;
}
function iconPeople() {
  return `<circle cx="-2.5" cy="-3" r="3" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M-8 7 C-8 2 -5 0 -2.5 0 C0 0 3 2 3 7" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><circle cx="5" cy="-2" r="2.2" fill="none" stroke="currentColor" stroke-width="1.2" opacity="0.7"/>`;
}
function iconPin() {
  return `<path d="M0 -8 C4 -8 6 -5 6 -2 C6 2 0 8 0 8 C0 8 -6 2 -6 -2 C-6 -5 -4 -8 0 -8 Z" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cy="-2" r="1.8" fill="currentColor"/>`;
}
function iconSpark() {
  return `<path d="M0 -8 L2 -2 L8 0 L2 2 L0 8 L-2 2 L-8 0 L-2 -2 Z" fill="currentColor" opacity="0.85"/>`;
}

function editorWindow(t) {
  const count0 = 5.9;
  return `
  <g transform="translate(840 232)">
    <g opacity="0">${enter(t, 0.9, 34)}
      <rect width="960" height="648" rx="22" fill="${C.paper2}" stroke="${C.line}" filter="url(#cardShadow)"/>
      <path d="M0 22 Q0 0 22 0 H938 Q960 0 960 22 V56 H0 Z" fill="${C.soft}"/>
      <circle cx="30" cy="28" r="5" fill="${C.line}"/>
      <circle cx="50" cy="28" r="5" fill="${C.line}"/>
      <circle cx="70" cy="28" r="5" fill="${C.line}"/>
      <text x="104" y="34" font-family="${SANS}" font-size="14" letter-spacing="0.06em" fill="${C.mute}">雨夜行舟 · 第一章 夜雨</text>
      <text x="936" y="34" text-anchor="end" font-family="${SANS}" font-size="12" fill="${C.teal}">已保存</text>

      <line x1="72" y1="56" x2="72" y2="648" stroke="${C.line}"/>
      <g color="${C.mute}">
        <g transform="translate(36 104)"><g opacity="0">${enter(t + 0.15, 0.5, 8)}${iconHome()}</g></g>
        <g transform="translate(36 162)" color="${C.teal}"><g opacity="0">${enter(t + 0.22, 0.5, 8)}${iconDoc()}</g></g>
        <g transform="translate(36 220)"><g opacity="0">${enter(t + 0.29, 0.5, 8)}${iconPeople()}</g></g>
        <g transform="translate(36 278)"><g opacity="0">${enter(t + 0.36, 0.5, 8)}${iconPin()}</g></g>
        <g transform="translate(36 336)"><g opacity="0">${enter(t + 0.43, 0.5, 8)}${iconSpark()}</g></g>
      </g>

      <g transform="translate(112 132)">
        <g opacity="0">${enter(t + 0.2, 0.7, 12)}
          <text font-family="${SERIF}" font-size="38" font-weight="600" letter-spacing="0.06em" fill="${C.ink}">第一章 夜雨</text>
        </g>
      </g>

      <g transform="translate(112 176)">
        <g opacity="0">${fadeIn(t + 0.35, 0.5)}
          <text font-family="${SANS}" font-size="14" fill="${C.mute}"><tspan fill="${C.ink2}" font-weight="600">1,284</tspan> 字 · 已保存 · 本章 D1</text>
        </g>
      </g>

      ${PROSE.map(
        (line, i) => `
      <g transform="translate(112 ${248 + i * 44})">
        <g opacity="0">${enter(t + 0.55 + i * 0.22, 0.65, 10)}
          <text font-family="${SERIF}" font-size="21" letter-spacing="0.01em" fill="${C.ink}">${line}</text>
        </g>
      </g>`,
      ).join('')}

      <g transform="translate(112 470)">
        <g opacity="0">${enter(7.45, 0.7, 10)}
          <rect x="-10" y="-6" width="66" height="30" rx="15" fill="${C.teal}" opacity="0.10"/>
          <text x="23" y="14" text-anchor="middle" font-family="${SANS}" font-size="12" letter-spacing="0.08em" fill="${C.teal}">预判</text>
          <text x="72" y="15" font-family="${SERIF}" font-size="19" font-style="italic" fill="${C.teal2}">（他放下伞，没有推门。）</text>
          <line x1="70" y1="28" x2="470" y2="28" stroke="${C.teal2}" stroke-opacity="0.35" stroke-dasharray="3 5"/>
        </g>
      </g>

      <g transform="translate(112 584)">
        <rect width="736" height="1" fill="${C.line}" opacity="0.7"/>
      </g>
      <g transform="translate(112 608)">
        <g opacity="0">${fadeIn(t + 0.5, 0.5)}
          <rect x="0" y="-14" width="96" height="28" rx="14" fill="${C.soft}"/>
          <text x="12" y="5" font-family="${SANS}" font-size="12" fill="${C.mute}">专注模式</text>
          <text x="112" y="5" font-family="${SANS}" font-size="12" fill="${C.mute}">今日 +612 字</text>
        </g>
      </g>
      <rect x="700" y="596" width="2" height="24" fill="${C.teal}">
        <animate attributeName="opacity" values="1;1;0;0" keyTimes="0;.45;.5;1" dur="1.1s" repeatCount="indefinite"/>
      </rect>
    </g>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* Scene 3 · 资料                                                       */
/* ------------------------------------------------------------------ */

const MATERIALS = [
  ['人物', '12 位角色 · 关系图', '12'],
  ['地点', '8 处场景 · 世界地图', '08'],
  ['伏笔', '23 条伏笔 · 逾期 2', '23'],
  ['大纲', '5 卷 · 32 章 · 故事时间', '32'],
];

const MAT_ICONS = [iconPeople(), iconPin(), `<path d="M0 -8 L7 0 L0 8 L-7 0 Z" fill="none" stroke="currentColor" stroke-width="1.4"/><circle r="2" fill="currentColor"/>`, `<path d="M-8 -6 H8 M-8 0 H8 M-8 6 H4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><circle cx="6" cy="6" r="2" fill="currentColor"/>`];

function knowledgeGraph(t) {
  const nodes = [
    [80, 130, '角色'],
    [220, 70, '地点'],
    [300, 250, '事件'],
    [150, 330, '伏笔'],
    [40, 260, '道具'],
  ];
  const edges = [
    [0, 1],
    [1, 2],
    [2, 3],
    [3, 4],
    [4, 0],
    [0, 3],
  ];
  return `
  <g transform="translate(740 300)">
    <g opacity="0">${fadeIn(t, 0.8)}
      ${edges
        .map(([a, b]) => {
          const [x1, y1] = nodes[a];
          const [x2, y2] = nodes[b];
          return `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="${C.teal2}" stroke-opacity="0.30" stroke-width="1.2" stroke-dasharray="4 6"/>`;
        })
        .join('')}
      ${nodes
        .map(
          ([x, y, label], i) => `
        <g transform="translate(${x} ${y})">
          <g opacity="0">${fadeIn(t + 0.1 + i * 0.1, 0.6)}
            <circle r="${i === 0 ? 26 : 18}" fill="${C.paper2}" stroke="${C.teal2}" stroke-opacity="0.45"/>
            <circle r="${i === 0 ? 6 : 4}" fill="${C.teal}" opacity="0.8"/>
            <text y="${i === 0 ? 48 : 38}" text-anchor="middle" font-family="${SANS}" font-size="13" letter-spacing="0.12em" fill="${C.mute}">${label}</text>
          </g>
        </g>`,
        )
        .join('')}
    </g>
  </g>`;
}

function materialCards(t) {
  return MATERIALS.map(
    ([title, sub, count], i) => `
    <g transform="translate(1060 ${262 + i * 132})">
      <g opacity="0">${fadeIn(t + i * 0.16, 0.65)}${moveX(t + i * 0.16, 0.7, 34)}
        <rect width="620" height="112" rx="18" fill="${C.paper2}" stroke="${C.line}" filter="url(#cardShadowSoft)"/>
        <g transform="translate(48 56)" color="${C.teal}">${MAT_ICONS[i]}</g>
        <text x="92" y="46" font-family="${SERIF}" font-size="24" font-weight="600" letter-spacing="0.06em" fill="${C.ink}">${title}</text>
        <text x="92" y="78" font-family="${SANS}" font-size="15" letter-spacing="0.02em" fill="${C.mute}">${sub}</text>
        <text x="560" y="64" text-anchor="end" font-family="${SERIF}" font-size="30" fill="${C.teal}" opacity="0.75">${count}</text>
      </g>
    </g>`,
  ).join('');
}

/* ------------------------------------------------------------------ */
/* Scene 4 · AI                                                        */
/* ------------------------------------------------------------------ */

function chatCard(t) {
  const replyLines = ['雨声先落在瓦上，', '再一滴一滴，落进石阶的缝里。', '他站了很久，才想起收伞。'];
  return `
  <g transform="translate(1010 250)">
    <g opacity="0">${enter(t, 0.9, 30)}
      <rect width="800" height="620" rx="22" fill="${C.paper2}" stroke="${C.line}" filter="url(#cardShadow)"/>

      <g transform="translate(36 44)">
        <g color="${C.teal}" transform="scale(1.1)">${iconSpark()}</g>
        <text x="26" y="5" font-family="${SANS}" font-size="17" font-weight="600" letter-spacing="0.08em" fill="${C.ink}">AI 对话</text>
        <circle cx="700" cy="0" r="4" fill="${C.teal}" opacity="0.8"/>
        <text x="712" y="5" text-anchor="end" font-family="${SANS}" font-size="12" fill="${C.mute}">已就绪</text>
      </g>
      <line x1="0" y1="76" x2="800" y2="76" stroke="${C.line}" opacity="0.7"/>

      <g transform="translate(470 122)">
        <g opacity="0">${enter(t + 0.45, 0.6, 10)}
          <rect width="290" height="60" rx="18" fill="${C.teal}"/>
          <text x="24" y="37" font-family="${SANS}" font-size="16" fill="#F7F5EF">把这段雨夜写得更克制</text>
        </g>
      </g>

      <g transform="translate(40 212)">
        <g opacity="0">${enter(t + 0.7, 0.6, 10)}
          <rect width="600" height="178" rx="18" fill="${C.soft}"/>
        </g>
        <g transform="translate(28 40)" opacity="0">${fadeIn(t + 1.0, 0.5)}
          <circle cx="0" cy="-6" r="3" fill="${C.teal2}"/><circle cx="14" cy="-6" r="3" fill="${C.teal2}" opacity="0.6"/><circle cx="28" cy="-6" r="3" fill="${C.teal2}" opacity="0.35"/>
          <animate attributeName="opacity" values="1;1;0;0" keyTimes="0;.3;.34;1" dur="1.6s" begin="${t + 0.7}s" fill="freeze"/>
        </g>
        ${replyLines
          .map(
            (line, i) => `
        <g transform="translate(28 ${54 + i * 38})">
          <g opacity="0">${enter(t + 1.15 + i * 0.28, 0.6, 8)}
            <text font-family="${SERIF}" font-size="19" fill="${C.ink}">${line}</text>
          </g>
        </g>`,
          )
          .join('')}
        <rect x="28" y="152" width="2" height="18" fill="${C.teal}">
          <animate attributeName="opacity" values="1;1;0;0" keyTimes="0;.45;.5;1" dur="1.1s" repeatCount="indefinite"/>
        </rect>
      </g>

      <g transform="translate(40 500)">
        <g opacity="0">${fadeIn(t + 0.6, 0.6)}
          <rect width="720" height="56" rx="16" fill="${C.paper}" stroke="${C.line}"/>
          <text x="22" y="35" font-family="${SANS}" font-size="15" fill="${C.mute}">和 AI 一起推敲这一章…</text>
          <circle cx="688" cy="28" r="18" fill="${C.teal}"/>
          <path d="M680 28 H696 M690 21 L697 28 L690 35" fill="none" stroke="#F7F5EF" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
        </g>
      </g>

      <g transform="translate(40 584)" opacity="0">${fadeIn(t + 2.0, 0.6)}
        <rect width="120" height="26" rx="13" fill="${C.soft}"/>
        <text x="60" y="17" text-anchor="middle" font-family="${SANS}" font-size="11" letter-spacing="0.08em" fill="${C.mute}">续写建议 · 可接管</text>
      </g>
    </g>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* Scene 5 · 插件与导出                                                 */
/* ------------------------------------------------------------------ */

const PLUGIN_GLYPHS = '文章人物地图事时伏笔注纲参快计分导发排音搜榜抽脑风简'.split('');

function pluginGrid(t) {
  const cols = 7;
  const size = 76;
  const gap = 14;
  return `
  <g transform="translate(960 268)">
    ${PLUGIN_GLYPHS.map((glyph, i) => {
      const x = (i % cols) * (size + gap);
      const y = Math.floor(i / cols) * (size + gap);
      const accent = [3, 9, 16, 22].includes(i);
      return `
      <g transform="translate(${x} ${y})">
        <g opacity="0">${fadeIn(t + i * 0.028, 0.45)}${moveY(t + i * 0.028, 0.5, 14)}
          <rect width="${size}" height="${size}" rx="18" fill="${accent ? C.soft : C.paper2}" stroke="${accent ? C.teal2 : C.line}" stroke-opacity="${accent ? '0.6' : '1'}"/>
          <text x="${size / 2}" y="${size / 2 + 10}" text-anchor="middle" font-family="${SERIF}" font-size="27" fill="${accent ? C.teal : C.ink2}">${glyph}</text>
        </g>
      </g>`;
    }).join('')}
    <g transform="translate(0 372)" opacity="0">${fadeIn(t + 0.75, 0.6)}
      <text font-family="${SANS}" font-size="17" letter-spacing="0.16em" fill="${C.mute}">26 个插件 · 按需挂载</text>
    </g>
  </g>`;
}

function exportFolder(t) {
  const files = ['第一章.md', '第十二章.md', '第三十二章.md'];
  return `
  <g transform="translate(1636 292)">
    <g opacity="0">${enter(t + 0.4, 0.7, 20)}
      <path d="M0 46 H232 V242 Q232 258 216 258 H16 Q0 258 0 242 Z" fill="${C.soft2}" stroke="#CBC7BB"/>
      <path d="M0 46 H92 L108 64 H0 Z" fill="#DCD8CC" stroke="#CBC7BB"/>
      <rect x="0" y="246" width="232" height="12" rx="0" fill="${C.soft}" opacity="0.9"/>
      <rect x="28" y="94" width="176" height="1" fill="${C.line}"/>
      <rect x="28" y="124" width="128" height="1" fill="${C.line}" opacity="0.7"/>
      <rect x="28" y="154" width="152" height="1" fill="${C.line}" opacity="0.5"/>
      <rect x="28" y="184" width="112" height="1" fill="${C.line}" opacity="0.35"/>
    </g>
    ${files
      .map(
        (label, i) => `
    <g opacity="0">${fadeIn(t + 0.9 + i * 0.12, 0.4)}
      <animateTransform attributeName="transform" type="translate" values="36 ${-56 - i * 58};${30 + i * 11} ${68 + i * 38}" keyTimes="0;1" begin="${t + 1.3 + i * 0.25}s" dur="0.9s" fill="freeze" calcMode="spline" keySplines="${EASE}"/>
      <rect width="176" height="46" rx="10" fill="#FFFFFF" stroke="${C.teal2}" stroke-opacity="0.8" filter="url(#cardShadowSoft)"/>
      <rect x="0" y="0" width="5" height="46" rx="2" fill="${C.teal}" opacity="0.55"/>
      <text x="18" y="28" font-family="${MONO}" font-size="12" fill="${C.ink2}">${label}</text>
      <rect x="138" y="16" width="24" height="14" rx="3" fill="${C.teal}" opacity="0.22"/>
      <path d="M144 23 L148 27 L154 19" fill="none" stroke="${C.teal}" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>
    </g>`,
      )
      .join('')}
    <g transform="translate(0 300)" opacity="0">${fadeIn(t + 1.0, 0.6)}
      <text font-family="${SANS}" font-size="17" letter-spacing="0.16em" fill="${C.mute}">整书按章导出</text>
    </g>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* Scene 6 · 片尾                                                       */
/* ------------------------------------------------------------------ */

function sceneEnd() {
  const titleMask = revealMask(770, 430, 380, 190, 24.05, 1.1);
  return `
  <g opacity="0">${fadeIn(23.7, 0.7)}
    <g transform="translate(960 372)" opacity="0">${fadeIn(23.9, 0.35)}
      <g transform="rotate(-5)">
        <rect x="-38" y="-38" width="76" height="76" rx="8" fill="none" stroke="${C.red}" stroke-width="2.6"/>
        <text x="0" y="16" text-anchor="middle" font-family="${BRUSH}" font-size="46" fill="${C.red}">砚</text>
      </g>
    </g>

    <g mask="${titleMask}">
      <text x="960" y="600" text-anchor="middle" font-family="${BRUSH}" font-size="156" letter-spacing="0.06em" fill="${C.ink}">砚舟</text>
    </g>

    <g transform="translate(960 664)">
      <g opacity="0">${enter(24.55, 0.8, 14)}
        <text text-anchor="middle" font-family="${SERIF}" font-size="26" letter-spacing="0.62em" fill="${C.ink2}">伴写小说工具</text>
      </g>
    </g>

    <rect x="750" y="712" width="0" height="2" rx="1" fill="${C.teal}" opacity="0.8">
      ${anim('width', '0;420', 24.85, 0.9)}
    </rect>

    <g transform="translate(960 766)" opacity="0">${fadeIn(25.0, 0.7)}
      <text text-anchor="middle" font-family="${SANS}" font-size="19" letter-spacing="0.16em" fill="${C.ink2}">本地优先 · 无需登录 · 数据在你自己机器上</text>
    </g>

    <g transform="translate(960 828)" opacity="0">${fadeIn(25.18, 0.6)}
      <text text-anchor="middle" font-family="${MONO}" font-size="16" letter-spacing="0.04em" fill="${C.teal}">github.com/hemppp/yanzhou</text>
    </g>

    <g transform="translate(960 862)" opacity="0">${fadeIn(25.28, 0.6)}
      <text text-anchor="middle" font-family="${SANS}" font-size="13" letter-spacing="0.18em" fill="${C.mute}">Tauri 桌面版 · 62 MB · 2026</text>
    </g>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* Assemble                                                            */
/* ------------------------------------------------------------------ */

function buildSvg() {
  const content = [
    background(),
    sceneHero(),
    scene(4.3, 9.75, editorWindow(4.3)),
    scene(9.9, 14.5, indexLabel('02 — 资料', 9.95) + captionTitle('资料与设定', 9.95, 452) + captionLines(['人物、地点、道具、伏笔与时间线，', '在一处收拢；跨章引用，不会走丢。'], 10.05, 548) + knowledgeGraph(10.0) + materialCards(10.05)),
    scene(14.6, 19.55, indexLabel('03 — AI', 14.65) + captionTitle('AI 陪写', 14.65, 452) + `<g transform="translate(160 540)" opacity="0">${fadeIn(15.0, 0.7)}<text font-family="${SERIF}" font-size="44" font-weight="600" letter-spacing="0.06em" fill="${C.ink2}">不替你写</text></g>` + captionLines(['对话、续写、灵感与风格蒸馏，', '随时接管，也可以随时关掉。'], 15.0, 612) + chatCard(14.9)),
    scene(19.6, 23.55, indexLabel('04 — 扩展', 19.65) + captionTitle('插件与导出', 19.65, 452) + captionLines(['二十余个插件按需挂载；', '整本书按「文件夹 + 章节」导出。'], 19.75, 548) + pluginGrid(19.9) + exportFolder(19.9)),
    sceneEnd(),
    `<g transform="translate(1848 1044)" opacity="0.55">
      <text text-anchor="end" font-family="${SANS}" font-size="11" letter-spacing="0.42em" fill="${C.mute}">YANZHOU · 2026</text>
    </g>`,
    // scene 2 caption is separate so the editor group can be its own scene
    scene(4.3, 9.75, indexLabel('01 — 写作', 4.35) + captionTitle('沉浸式写作', 4.35, 452) + captionLines(['章节正文、专注模式与分屏对照；', '自动保存，字数和写作时长实时统计。'], 4.45, 548)),
  ].join('');

  const masks = maskDefs.join('');

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" style="max-width:100vw;height:auto;display:block" role="img" aria-labelledby="promoTitle promoDesc">
  <title id="promoTitle">砚舟 · 宣传片</title>
  <desc id="promoDesc">砚舟小说写作台的 27 秒水墨动画：题字、编辑器、资料库、AI 对话、插件与导出、片尾。</desc>
  <defs>
    <linearGradient id="paperGrad" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#F7F5EF"/>
      <stop offset="1" stop-color="#EFECE2"/>
    </linearGradient>
    <radialGradient id="vignette" cx="50%" cy="42%" r="74%">
      <stop offset="58%" stop-color="${C.ink}" stop-opacity="0"/>
      <stop offset="100%" stop-color="${C.ink}" stop-opacity="0.10"/>
    </radialGradient>
    <filter id="grain" x="0" y="0" width="100%" height="100%">
      <feTurbulence type="fractalNoise" baseFrequency="0.82" numOctaves="2" seed="7" stitchTiles="stitch"/>
      <feColorMatrix type="saturate" values="0"/>
      <feComponentTransfer><feFuncA type="table" tableValues="0 0.055"/></feComponentTransfer>
    </filter>
    <filter id="edgeBlur" x="-20%" y="-20%" width="140%" height="140%">
      <feGaussianBlur stdDeviation="11"/>
    </filter>
    <filter id="cardShadow" x="-15%" y="-15%" width="130%" height="140%">
      <feDropShadow dx="0" dy="22" stdDeviation="34" flood-color="${C.ink}" flood-opacity="0.10"/>
    </filter>
    <filter id="cardShadowSoft" x="-15%" y="-15%" width="130%" height="150%">
      <feDropShadow dx="0" dy="12" stdDeviation="20" flood-color="${C.ink}" flood-opacity="0.07"/>
    </filter>
    ${masks}
  </defs>
  ${content}
</svg>`;
}

function buildHtml(svg) {
  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>砚舟 · 宣传片</title>
<style>
  :root { color-scheme: dark; }
  html, body { margin: 0; height: 100%; background: #0F110F; }
  body { display: flex; flex-direction: column; align-items: center; justify-content: center; font-family: system-ui, sans-serif; }
  .stage { width: min(96vw, 160vh); aspect-ratio: 16 / 9; background: ${C.paper}; border-radius: 12px; overflow: hidden; box-shadow: 0 30px 90px rgba(0,0,0,.45); }
  .stage svg { display: block; width: 100%; height: 100%; }
  .bar { display: flex; align-items: center; gap: 14px; margin-top: 16px; color: #B9BEB6; font-size: 13px; letter-spacing: .08em; }
  .bar button { border: 1px solid #3A403A; background: #1A1D1A; color: #DDE1DA; border-radius: 999px; padding: 7px 16px; font: inherit; cursor: pointer; }
  .bar button:hover { border-color: ${C.teal2}; color: #fff; }
  @media (max-width: 720px) { .bar { font-size: 12px; } }
</style>
</head>
<body>
  <div class="stage">${svg}</div>
  <div class="bar">
    <button id="toggle">暂停</button>
    <button id="restart">重播</button>
    <span>27s · 1920×1080 · SVG</span>
  </div>
<script>
  const svg = document.querySelector('.stage svg');
  const toggle = document.getElementById('toggle');
  let paused = false;
  toggle.addEventListener('click', () => {
    if (paused) { svg.unpauseAnimations(); toggle.textContent = '暂停'; }
    else { svg.pauseAnimations(); toggle.textContent = '播放'; }
    paused = !paused;
  });
  document.getElementById('restart').addEventListener('click', () => {
    svg.setCurrentTime(0);
    if (paused) { svg.unpauseAnimations(); toggle.textContent = '暂停'; paused = false; }
  });
  window.__promo = {
    seek(t) { svg.pauseAnimations(); svg.setCurrentTime(t); paused = true; toggle.textContent = '播放'; },
    play() { svg.unpauseAnimations(); paused = false; toggle.textContent = '暂停'; },
    pause() { svg.pauseAnimations(); paused = true; toggle.textContent = '播放'; },
  };
</script>
</body>
</html>`;
}

function main() {
  fs.mkdirSync(OUT_DIR, { recursive: true });
  const svg = buildSvg();
  const html = buildHtml(svg);
  const svgPath = path.join(OUT_DIR, 'yanzhou-promo.svg');
  const htmlPath = path.join(OUT_DIR, 'yanzhou-promo.html');
  fs.writeFileSync(svgPath, svg, 'utf8');
  fs.writeFileSync(htmlPath, html, 'utf8');
  const kb = (s) => (Buffer.byteLength(s, 'utf8') / 1024).toFixed(1);
  console.log(`[promo] svg  → ${path.relative(ROOT, svgPath)} (${kb(svg)} KB)`);
  console.log(`[promo] html → ${path.relative(ROOT, htmlPath)} (${kb(html)} KB)`);
}

main();

#!/usr/bin/env node
/**
 * 砚舟全功能宣传片（详细版，约 109 秒）。
 *
 * 产物：
 *   docs/media/yanzhou-promo-detailed.svg
 *   docs/media/yanzhou-promo-detailed.html
 *
 * 分镜：开篇 → 书架 → 创作台 → 编辑器（两幕）→ 章节与大纲 → 资料库（两幕）
 *       → AI（两幕）→ 工具与扩展 → 桌面与本地 → 片尾。
 * 全部 SMIL，无外部依赖；片尾常驻，重播用播放器。
 *
 * 用法：node scripts/media/generate-promo-detailed.mjs
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  W,
  H,
  C,
  BRUSH,
  SERIF,
  SANS,
  MONO,
  anim,
  fadeIn,
  fadeOut,
  enter,
  scene,
  revealMask,
  background,
  indexLabel,
  captionTitle,
  captionLines,
  featureGrid,
  defs,
  htmlPlayer,
} from './promo-kit.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'docs', 'media');
const DUR = 109;

/* ------------------------------------------------------------------ */
/* 通用窗口外壳                                                         */
/* ------------------------------------------------------------------ */

function frame(w, h, title, bar = 46) {
  return `
    <rect width="${w}" height="${h}" rx="20" fill="${C.paper2}" stroke="${C.line}" filter="url(#cardShadow)"/>
    <path d="M0 20 Q0 0 20 0 H${w - 20} Q${w} 0 ${w} 20 V${bar} H0 Z" fill="${C.soft}"/>
    <circle cx="26" cy="${bar / 2}" r="4.5" fill="${C.line}"/>
    <circle cx="44" cy="${bar / 2}" r="4.5" fill="${C.line}"/>
    <circle cx="62" cy="${bar / 2}" r="4.5" fill="${C.line}"/>
    <text x="88" y="${bar / 2 + 5}" font-family="${SANS}" font-size="13" letter-spacing="0.06em" fill="${C.mute}">${title}</text>`;
}

function mock(t, x, y, w, h, title, body) {
  return `<g transform="translate(${x} ${y})"><g opacity="0">${enter(t, 0.8, 26)}
    <g>
      <animateTransform attributeName="transform" type="translate" values="0 0;0 -3;0 0" dur="7.8s" begin="-1.4s" repeatCount="indefinite"/>
      ${frame(w, h, title)}${body}
    </g>
  </g></g>`;
}

function line(x1, y1, x2, y2, opacity = 1) {
  return `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="${C.line}" opacity="${opacity}"/>`;
}

/* ------------------------------------------------------------------ */
/* 开篇                                                                 */
/* ------------------------------------------------------------------ */

function sceneHero() {
  const titleMask = revealMask(680, 380, 560, 250, 0.35, 1.2);
  return `
  <g opacity="0">${fadeIn(0, 0.4)}${fadeOut(4.65, 0.55)}
    <g transform="translate(960 500)">
      <circle r="268" fill="none" stroke="${C.ink}" stroke-opacity="0.11" stroke-width="2" pathLength="1" stroke-dasharray="1" stroke-dashoffset="1">
        ${anim('stroke-dashoffset', '1;0', 0.2, 2.0)}
      </circle>
      <circle r="238" fill="none" stroke="${C.ink}" stroke-opacity="0.05" stroke-width="1"/>
    </g>
    <g transform="translate(960 336)">
      <g opacity="0">${enter(0.85, 0.8, 12)}
        <text text-anchor="middle" font-family="${SANS}" font-size="17" letter-spacing="0.42em" fill="${C.mute}">本地优先的小说写作台</text>
      </g>
    </g>
    <g mask="${titleMask}">
      <text x="960" y="590" text-anchor="middle" font-family="${BRUSH}" font-size="232" letter-spacing="0.06em" fill="${C.ink}">砚舟</text>
    </g>
    <g transform="translate(960 704)">
      <g opacity="0">${enter(1.45, 0.85, 16)}
        <text text-anchor="middle" font-family="${SERIF}" font-size="30" letter-spacing="0.4em" fill="${C.ink2}">以笔为舟 · 思绪如雨处</text>
      </g>
    </g>
    <g transform="translate(960 762)">
      <g opacity="0">${enter(2.3, 0.8, 12)}
        <text text-anchor="middle" font-family="${SANS}" font-size="15" letter-spacing="0.34em" fill="${C.mute}">从书架到成书，全部功能，一处收拢</text>
      </g>
    </g>
    <rect x="824" y="806" width="0" height="2" rx="1" fill="${C.teal}" opacity="0.85">
      ${anim('width', '0;272', 2.7, 0.9)}
    </rect>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* 书架                                                                 */
/* ------------------------------------------------------------------ */

function bookshelfMock(t) {
  const w = 1100;
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <rect x="${w / 2 - 120}" y="12" width="240" height="24" rx="12" fill="${C.paper}" stroke="${C.line}"/>
      <rect x="${w / 2 - 116}" y="15" width="116" height="18" rx="9" fill="${C.soft2}"/>
      <text x="${w / 2 - 58}" y="28" text-anchor="middle" font-family="${SANS}" font-size="11" fill="${C.ink2}">手写台</text>
      <text x="${w / 2 + 58}" y="28" text-anchor="middle" font-family="${SANS}" font-size="11" fill="${C.mute}">AI 自动写作</text>
      <rect x="${w - 350}" y="12" width="186" height="24" rx="12" fill="${C.paper}" stroke="${C.line}"/>
      <text x="${w - 336}" y="28" font-family="${SANS}" font-size="11" fill="${C.mute}">搜索作品</text>
      <rect x="${w - 148}" y="12" width="120" height="24" rx="12" fill="${C.teal}"/>
      <text x="${w - 88}" y="28" text-anchor="middle" font-family="${SANS}" font-size="11" fill="#F7F5EF">＋ 新建</text>
    </g>

    <g opacity="0">${fadeIn(t + 0.45, 0.5)}
      <text x="30" y="86" font-family="${SANS}" font-size="11" letter-spacing="0.16em" fill="${C.mute}">全库概览</text>
      ${[
        ['2', '部作品'],
        ['128,400', '总字数'],
        ['32', '章'],
        ['7', '天连续'],
        ['1,284', '今日字数'],
      ]
        .map(
          ([v, k], i) => `
        <text x="${30 + i * 150}" y="120" font-family="${SERIF}" font-size="22" fill="${C.ink}">${v}</text>
        <text x="${30 + i * 150}" y="140" font-family="${SANS}" font-size="11" fill="${C.mute}">${k}</text>`,
        )
        .join('')}
      <g transform="translate(960 108)">
        <circle r="26" fill="none" stroke="${C.line}" stroke-width="5"/>
        <circle r="26" fill="none" stroke="${C.teal}" stroke-width="5" pathLength="1" stroke-dasharray="1" stroke-dashoffset="0.72" stroke-linecap="round" transform="rotate(-90)"/>
        <text y="5" text-anchor="middle" font-family="${SANS}" font-size="11" fill="${C.ink2}">18 / 2000</text>
      </g>
    </g>

    <g opacity="0">${fadeIn(t + 0.65, 0.5)}
      ${[
        ['雨夜行舟', '32 章 · 128,400 字 · 手写台', 30],
        ['山海旧梦', '12 章 · 46,200 字 · AI 写作', 410],
      ]
        .map(
          ([name, meta, x]) => `
        <rect x="${x}" y="152" width="360" height="56" rx="12" fill="${C.paper}" stroke="${C.line}"/>
        <text x="${x + 18}" y="176" font-family="${SERIF}" font-size="17" fill="${C.ink}">${name}</text>
        <text x="${x + 18}" y="195" font-family="${SANS}" font-size="10.5" fill="${C.mute}">${meta}</text>`,
        )
        .join('')}
    </g>`;
  return mock(t, 660, 196, w, 220, '砚舟 · 墨香书阁', body);
}

/* ------------------------------------------------------------------ */
/* 创作台                                                               */
/* ------------------------------------------------------------------ */

function shellMock(t) {
  const w = 1100;
  const icons = ['⌂', '▤', '人', '◎', '✦'];
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <text x="88" y="86" font-family="${SANS}" font-size="12" fill="${C.mute}">雨夜行舟 / <tspan fill="${C.ink2}">第一章 夜雨</tspan></text>
      <text x="${w - 190}" y="86" font-family="${SANS}" font-size="11" fill="${C.mute}">重写</text>
      <text x="${w - 140}" y="86" font-family="${SANS}" font-size="11" fill="${C.mute}">夜间</text>
      <text x="${w - 90}" y="86" font-family="${SANS}" font-size="11" fill="${C.mute}">设置</text>
    </g>

    <g opacity="0">${fadeIn(t + 0.45, 0.5)}
      <rect x="0" y="46" width="56" height="230" fill="${C.paper}" opacity="0.6"/>
      <line x1="56" y1="46" x2="56" y2="230" stroke="${C.line}"/>
      ${icons
        .map(
          (g, i) => `
        <g transform="translate(28 ${86 + i * 30})">
          <circle r="12" fill="${i === 1 ? C.soft2 : 'none'}"/>
          <text y="5" text-anchor="middle" font-family="${SERIF}" font-size="14" fill="${i === 1 ? C.teal : C.mute}">${g}</text>
        </g>`,
        )
        .join('')}
      <rect x="74" y="100" width="150" height="26" rx="8" fill="${C.soft}"/>
      <text x="86" y="118" font-family="${SANS}" font-size="11" fill="${C.ink2}">第一章 夜雨</text>
      <text x="252" y="118" font-family="${SANS}" font-size="11" fill="${C.mute}">章节</text>
      <text x="310" y="118" font-family="${SANS}" font-size="11" fill="${C.mute}">AI 对话</text>
    </g>

    <g opacity="0">${fadeIn(t + 0.6, 0.5)}
      <text x="90" y="156" font-family="${SERIF}" font-size="13" fill="${C.ink2}">雨是入夜后开始的。起初只是窗玻璃上一层薄雾，</text>
      <text x="90" y="180" font-family="${SERIF}" font-size="13" fill="${C.ink2}">后来连成线，把整条巷子洗成一片发亮的黑。</text>
      <text x="90" y="204" font-family="${SERIF}" font-size="13" fill="${C.ink2}">他放下伞，没有推门。</text>
      <rect x="74" y="216" width="1000" height="1" fill="${C.line}" opacity="0.6"/>
      <text x="90" y="242" font-family="${SANS}" font-size="10.5" fill="${C.mute}">已保存 · 1,284 字 · 手写模式 · 23:41</text>
      <text x="${w - 22}" y="242" text-anchor="end" font-family="${MONO}" font-size="10.5" fill="${C.mute}">Ctrl+K</text>
    </g>`;
  return mock(t, 660, 196, w, 256, '砚舟 · 创作台', body);
}

/* ------------------------------------------------------------------ */
/* 编辑器                                                               */
/* ------------------------------------------------------------------ */

function editorMock(t, x = 920) {
  const w = 760;
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <text x="30" y="100" font-family="${SERIF}" font-size="28" font-weight="600" letter-spacing="0.06em" fill="${C.ink}">第一章 夜雨</text>
      <text x="30" y="126" font-family="${SANS}" font-size="11.5" fill="${C.mute}"><tspan fill="${C.ink2}" font-weight="600">1,284</tspan> 字 · 已保存 · 本章 D1</text>
    </g>
    <g opacity="0">${fadeIn(t + 0.5, 0.5)}
      ${[
        '雨是入夜后开始的。起初只是窗玻璃上一层薄雾，',
        '后来连成线，把整条巷子洗成一片发亮的黑。',
        '他放下伞，没有推门。檐下的水一滴一滴砸在石阶上，',
      ]
        .map((l, i) => `<text x="30" y="${168 + i * 30}" font-family="${SERIF}" font-size="15" fill="${C.ink}">${l}</text>`)
        .join('')}
      <rect x="30" y="250" width="64" height="22" rx="11" fill="${C.teal}" opacity="0.10"/>
      <text x="62" y="265" text-anchor="middle" font-family="${SANS}" font-size="10" fill="${C.teal}">预判</text>
      <text x="104" y="266" font-family="${SERIF}" font-size="14" font-style="italic" fill="${C.teal2}">（他站了很久，才想起收伞。）</text>
      <line x1="102" y1="276" x2="470" y2="276" stroke="${C.teal2}" stroke-opacity="0.35" stroke-dasharray="3 5"/>
      <text x="${w - 30}" y="266" text-anchor="end" font-family="${SANS}" font-size="10.5" fill="${C.mute}">今日 +612 字</text>
    </g>`;
  return mock(t, x, 196, w, 296, '雨夜行舟 · 第一章 夜雨', body);
}

function pageMock(t, x = 920) {
  const w = 760;
  const page = (px) => `
    <rect x="${px}" y="78" width="300" height="176" rx="4" fill="#FFFFFF" stroke="${C.line}"/>
    ${Array.from({ length: 10 }, (_, i) => `<rect x="${px + 26}" y="${104 + i * 13}" width="${i % 3 === 2 ? 150 : 238}" height="3" rx="1.5" fill="${C.soft2}"/>`).join('')}
    <text x="${px + 150}" y="244" text-anchor="middle" font-family="${MONO}" font-size="9" fill="${C.mute}">${px < 300 ? '1' : '2'}</text>`;
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      ${page(30)}${page(350)}
      <line x1="334" y1="78" x2="334" y2="254" stroke="${C.line}" stroke-dasharray="4 6"/>
      <text x="${w - 30}" y="70" text-anchor="end" font-family="${SANS}" font-size="10.5" fill="${C.mute}">A4 · 分页 · 页码</text>
      <text x="${w - 30}" y="240" text-anchor="end" font-family="${SERIF}" font-size="13" fill="${C.mute}">☾ 夜间</text>
    </g>`;
  return mock(t, x, 196, w, 296, '页面视图 · 分屏对照', body);
}

/* ------------------------------------------------------------------ */
/* 章节与大纲                                                           */
/* ------------------------------------------------------------------ */

function chapterOutlineMock(t) {
  const w = 1100;
  const chapters = ['第一章 夜雨', '第二章 归舟', '第三章 灯下', '第四章 远岸', '第五章 雪停'];
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <rect x="24" y="62" width="320" height="176" rx="12" fill="${C.paper}" stroke="${C.line}"/>
      <text x="40" y="86" font-family="${SANS}" font-size="11" fill="${C.mute}">章节</text>
      <text x="${320}" y="86" text-anchor="end" font-family="${SANS}" font-size="11" fill="${C.teal}">＋ 新建</text>
      ${chapters
        .map(
          (c, i) => `
        <rect x="36" y="${94 + i * 28}" width="296" height="24" rx="7" fill="${i === 0 ? C.soft2 : 'none'}"/>
        <text x="50" y="${111 + i * 28}" font-family="${SANS}" font-size="11.5" fill="${i === 0 ? C.ink : C.ink2}">${c}</text>
        <text x="318" y="${111 + i * 28}" text-anchor="end" font-family="${MONO}" font-size="9" fill="${C.mute}">${String(i + 1).padStart(2, '0')}</text>`,
        )
        .join('')}
    </g>

    <g opacity="0">${fadeIn(t + 0.5, 0.5)}
      <rect x="364" y="62" width="712" height="176" rx="12" fill="${C.paper}" stroke="${C.line}"/>
      <text x="386" y="92" font-family="${SERIF}" font-size="18" fill="${C.ink}">雨夜归舟</text>
      <rect x="386" y="108" width="150" height="22" rx="11" fill="${C.teal}" opacity="0.10"/>
      <text x="398" y="123" font-family="${SANS}" font-size="10.5" fill="${C.teal}">故事时间：第三日 · 雨夜</text>
      <text x="386" y="156" font-family="${SANS}" font-size="11" fill="${C.mute}">这一章，他要在雨里决定是否回头。</text>
      <rect x="386" y="172" width="620" height="1" fill="${C.line}" opacity="0.7"/>
      <rect x="386" y="188" width="560" height="1" fill="${C.line}" opacity="0.45"/>
      <rect x="386" y="204" width="600" height="1" fill="${C.line}" opacity="0.35"/>
      <text x="1054" y="92" text-anchor="end" font-family="${SANS}" font-size="11" fill="${C.mute}">大纲 · 分栏编辑</text>
    </g>`;
  return mock(t, 660, 196, w, 256, '章节与大纲', body);
}

/* ------------------------------------------------------------------ */
/* AI                                                                   */
/* ------------------------------------------------------------------ */

function chatMock(t, x = 920) {
  const w = 760;
  const lines = ['雨声先落在瓦上，', '再一滴一滴，落进石阶的缝里。', '他站了很久，才想起收伞。'];
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <text x="30" y="84" font-family="${SANS}" font-size="13" font-weight="600" fill="${C.ink}">✦ AI 对话</text>
      <circle cx="${w - 60}" cy="80" r="3.5" fill="${C.teal}"/>
      <text x="${w - 48}" y="84" font-family="${SANS}" font-size="10" fill="${C.mute}">已就绪</text>
      <line x1="0" y1="102" x2="${w}" y2="102" stroke="${C.line}" opacity="0.7"/>
      <rect x="${w - 310}" y="120" width="280" height="48" rx="14" fill="${C.teal}"/>
      <text x="${w - 296}" y="149" font-family="${SANS}" font-size="13" fill="#F7F5EF">把这段雨夜写得更克制</text>
    </g>
    <g opacity="0">${fadeIn(t + 0.55, 0.5)}
      <rect x="30" y="184" width="560" height="86" rx="14" fill="${C.soft}"/>
      ${lines.map((l, i) => `<text x="48" y="${210 + i * 24}" font-family="${SERIF}" font-size="13" fill="${C.ink}">${l}</text>`).join('')}
    </g>
    <g opacity="0">${fadeIn(t + 0.7, 0.5)}
      <rect x="30" y="286" width="700" height="42" rx="12" fill="${C.paper}" stroke="${C.line}"/>
      <text x="46" y="312" font-family="${SANS}" font-size="11.5" fill="${C.mute}">和 AI 一起推敲这一章…</text>
      <circle cx="${w - 52}" cy="307" r="15" fill="${C.teal}"/>
      <path d="M${w - 59} 307 H${w - 45} M${w - 51} 301 L${w - 44} 307 L${w - 51} 313" fill="none" stroke="#F7F5EF" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>
    </g>`;
  return mock(t, x, 196, w, 356, 'AI 对话', body);
}

/* ------------------------------------------------------------------ */
/* 工具与桌面                                                           */
/* ------------------------------------------------------------------ */

function toolsMock(t) {
  const w = 1100;
  const sources = ['晋江', '番茄', '七猫', '起点'];
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <text x="30" y="82" font-family="${SANS}" font-size="11" letter-spacing="0.14em" fill="${C.mute}">扫榜书源</text>
      ${sources
        .map(
          (s, i) => `
        <rect x="${30 + i * 132}" y="94" width="116" height="34" rx="17" fill="${i === 0 ? C.soft2 : C.paper}" stroke="${C.line}"/>
        <text x="${88 + i * 132}" y="116" text-anchor="middle" font-family="${SANS}" font-size="12" fill="${C.ink2}">${s}</text>`,
        )
        .join('')}
      <rect x="30" y="146" width="640" height="38" rx="12" fill="${C.paper}" stroke="${C.line}"/>
      <text x="48" y="170" font-family="${SANS}" font-size="12" fill="${C.mute}">搜一搜：雨夜 开场 群像</text>
      <text x="650" y="170" text-anchor="end" font-family="${SANS}" font-size="11" fill="${C.teal}">联网搜索</text>
    </g>
    <g opacity="0">${fadeIn(t + 0.5, 0.5)}
      <g transform="translate(790 58)">
        <path d="M0 38 H178 V148 Q178 160 164 160 H14 Q0 160 0 148 Z" fill="${C.soft2}" stroke="#CBC7BB"/>
        <path d="M0 38 H72 L86 52 H0 Z" fill="#DCD8CC" stroke="#CBC7BB"/>
        ${['第一章.md', '第十二章.md', '第三十二章.md']
          .map(
            (f, i) => `
          <rect x="20" y="${58 + i * 32}" width="140" height="26" rx="7" fill="#FFFFFF" stroke="${C.teal2}" stroke-opacity="0.6"/>
          <text x="30" y="${76 + i * 32}" font-family="${MONO}" font-size="9" fill="${C.ink2}">${f}</text>`,
          )
          .join('')}
      </g>
      <text x="790" y="236" font-family="${SANS}" font-size="11" fill="${C.mute}">整书按章导出</text>
    </g>`;
  return mock(t, 660, 196, w, 248, '扫榜 · 搜索 · 导出', body);
}

function desktopMock(t) {
  const w = 1100;
  const body = `
    <g opacity="0">${fadeIn(t + 0.3, 0.5)}
      <text x="30" y="104" font-family="${BRUSH}" font-size="44" letter-spacing="0.06em" fill="${C.ink}">砚舟</text>
      <text x="30" y="134" font-family="${SERIF}" font-size="15" letter-spacing="0.24em" fill="${C.mute}">伴写小说工具 · 桌面版</text>
      ${['本地数据', '无需登录', '离线可用']
        .map(
          (s, i) => `
        <rect x="${30 + i * 104}" y="154" width="94" height="26" rx="13" fill="${C.soft}"/>
        <text x="${77 + i * 104}" y="171" text-anchor="middle" font-family="${SANS}" font-size="10.5" fill="${C.ink2}">${s}</text>`,
        )
        .join('')}
    </g>
    <g opacity="0">${fadeIn(t + 0.5, 0.5)}
      <rect x="${w - 258}" y="70" width="228" height="92" rx="16" fill="${C.paper}" stroke="${C.line}"/>
      <text x="${w - 144}" y="112" text-anchor="middle" font-family="${SERIF}" font-size="30" fill="${C.teal}">62 MB</text>
      <text x="${w - 144}" y="136" text-anchor="middle" font-family="${SANS}" font-size="10.5" fill="${C.mute}">Tauri 安装包 · 免管理员</text>
      <text x="${w - 144}" y="152" text-anchor="middle" font-family="${MONO}" font-size="9" fill="${C.mute}">v1.4.1 · Windows x64</text>
    </g>`;
  return mock(t, 660, 196, w, 220, '砚舟 · Tauri 桌面版', body);
}

/* ------------------------------------------------------------------ */
/* 场景内容                                                             */
/* ------------------------------------------------------------------ */

const SHELF_ITEMS = [
  { glyph: '文', name: '全库概览', desc: '作品 / 总字数 / 章节数' },
  { glyph: '标', name: '今日目标', desc: '环形进度与每日字数' },
  { glyph: '柱', name: '近 7 天', desc: '写作节奏柱状图' },
  { glyph: '搜', name: '搜索与排序', desc: '更新 / 创建 / 字数' },
  { glyph: '库', name: '双书库', desc: '手写台 / AI 自动写作' },
  { glyph: '新', name: '新建与引导', desc: '三步上手的空态' },
];

const SHELL_ITEMS = [
  { glyph: '顶', name: '顶部工具栏', desc: '返回 / 面包屑 / 重写 / 夜间' },
  { glyph: '栏', name: '活动栏', desc: '写作 / 资料 / 工具分组' },
  { glyph: '签', name: '标签与分屏', desc: '拖拽、堆叠、布局持久化' },
  { glyph: '板', name: '底部面板', desc: '常用面板一键唤出' },
  { glyph: '态', name: '状态栏', desc: '保存态 / 字数 / 模式 / 时钟' },
  { glyph: '令', name: '命令面板', desc: 'Ctrl+K 搜索一切' },
];

const EDITOR_ITEMS = [
  { glyph: '文', name: '富文本正文', desc: '标题 / 引用 / 列表 / 代码' },
  { glyph: '存', name: '自动保存', desc: '输入即存，无需手动' },
  { glyph: '数', name: '实时字数', desc: '本章 / 全书 / 今日' },
  { glyph: '判', name: 'ghost 预判', desc: '内联灰字，Tab 采纳' },
  { glyph: '续', name: '内联续写', desc: '选中即续，可撤回' },
  { glyph: '专', name: '专注模式', desc: '收起侧栏，只剩正文' },
];

const VIEW_ITEMS = [
  { glyph: '页', name: '页面视图', desc: 'A4 分页与页码' },
  { glyph: '分', name: '分屏对照', desc: '前后章 / 资料并排' },
  { glyph: '夜', name: '夜间模式', desc: '低亮度纸色' },
  { glyph: '字', name: '字体与排版', desc: '字体 / 行距 / 页边距' },
  { glyph: '短', name: '快捷短语', desc: '自定义片段一键插入' },
  { glyph: '时', name: '写作时长', desc: '本次时长与字/分' },
];

const OUTLINE_ITEMS = [
  { glyph: '章', name: '章节列表', desc: '新建 / 重命名 / 删除' },
  { glyph: '序', name: '拖拽排序', desc: '卷与章自由调整' },
  { glyph: '跳', name: '点击跳转', desc: '直接打开对应正文' },
  { glyph: '纲', name: '大纲分栏', desc: '左列表、右字段' },
  { glyph: '时', name: '故事时间', desc: '每条大纲独立时间' },
  { glyph: '同', name: '共享数据', desc: '章节变动全局同步' },
];

const MATERIAL_ITEMS_1 = [
  { glyph: '角', name: '角色', desc: '档案、关系与出场' },
  { glyph: '地', name: '地点', desc: '场景与世界地图' },
  { glyph: '物', name: '物品', desc: '道具、归属与价格' },
  { glyph: '事', name: '事件', desc: '时间线节点' },
  { glyph: '伏', name: '伏笔', desc: '状态、阈值、逾期提醒' },
  { glyph: '线', name: '时间线', desc: '全书事件排序' },
];

const MATERIAL_ITEMS_2 = [
  { glyph: '参', name: '参考书', desc: '扫榜收藏与拆书' },
  { glyph: '记', name: '笔记', desc: '便签式灵感' },
  { glyph: '照', name: '快照', desc: '自动快照与恢复' },
  { glyph: '注', name: '批注', desc: '划词标注实体 / 伏笔' },
  { glyph: '计', name: '统计', desc: '字数、习惯、成就' },
  { glyph: '分', name: '积分', desc: '项目内激励' },
];

const AI_ITEMS_1 = [
  { glyph: '聊', name: 'AI 对话', desc: '流式、多轮、拆书' },
  { glyph: '拆', name: '拆书', desc: '参考书逐章拆解' },
  { glyph: '续', name: '续写', desc: '选中文本继续写' },
  { glyph: '判', name: 'ghost 预判', desc: '光标处建议' },
  { glyph: '灵', name: '灵感', desc: '书名 / 爽点 / 开篇' },
  { glyph: '简', name: '简介', desc: '一句话到一段简介' },
];

const AI_ITEMS_2 = [
  { glyph: '抽', name: '抽卡', desc: 'N 路候选随机展开' },
  { glyph: '风', name: '风格蒸馏', desc: '从样章提取文风' },
  { glyph: '扫', name: '扫描', desc: '实体 / 事件批量提取' },
  { glyph: '一', name: '一致性', desc: '设定冲突提示' },
  { glyph: '线', name: '时间线分析', desc: '事件顺序校验' },
  { glyph: '纲', name: '大纲检查', desc: '结构问题诊断' },
  { glyph: '生', name: '角色 / 情节', desc: '按设定生成' },
  { glyph: '技', name: '技能库', desc: '上传 / 导出 / 市场' },
  { glyph: '型', name: '模型配置', desc: 'OpenAI / Ollama / 自定义' },
];

const TOOL_ITEMS = [
  { glyph: '榜', name: '扫榜', desc: '晋江 / 番茄 / 七猫 / 起点' },
  { glyph: '搜', name: '联网搜索', desc: '找资料、找灵感' },
  { glyph: '件', name: '插件系统', desc: '26 个插件按模式拆分' },
  { glyph: '管', name: '插件管理', desc: '开关与依赖检查' },
  { glyph: '发', name: '发布中心', desc: '四平台、预检与记录' },
  { glyph: '出', name: '整书导出', desc: '文件夹 + 章节' },
];

const DESKTOP_ITEMS = [
  { glyph: '桌', name: 'Tauri 桌面版', desc: '62 MB 安装包' },
  { glyph: '本', name: '本地优先', desc: '数据在你自己机器' },
  { glyph: '登', name: '无需登录', desc: '打开即写' },
  { glyph: '引', name: '新手引导', desc: '首页 / 书架 / 创作台' },
  { glyph: '设', name: '设置', desc: '通用 / 外观 / AI / 安全' },
  { glyph: '次', name: '不限次', desc: 'AI / 搜索 / 续写，仅分钟限流' },
  { glyph: '壁', name: '壁纸与提示音', desc: '自己的写作氛围' },
  { glyph: '新', name: '更新器', desc: '应用与插件更新' },
];

function featureScene({ inT, outT, index, title, lines, mock: mockSvg, items, cols = 3, gridY, watermark }) {
  const mark = watermark
    ? `<text x="120" y="960" font-family="${BRUSH}" font-size="440" fill="${C.ink}" opacity="0.045">${watermark}<animate attributeName="opacity" values="0.028;0.065;0.028" dur="11s" repeatCount="indefinite"/></text>`
    : '';
  return scene(
    inT,
    outT,
    `<g>
      <animateTransform attributeName="transform" type="translate" values="0 1.5;0 -4.5;0 1.5" dur="13s" begin="-3s" repeatCount="indefinite"/>
      ${mark}
      ${indexLabel(index, inT + 0.02)}
      ${captionTitle(title, inT + 0.02, 430)}
      ${captionLines(lines, inT + 0.1, 506)}
      ${mockSvg || ''}
      ${featureGrid(items, { x: 660, y: gridY ?? (mockSvg ? 508 : 430), cols, t: inT + 0.45 })}
    </g>`,
  );
}

/* ------------------------------------------------------------------ */
/* 片尾                                                                 */
/* ------------------------------------------------------------------ */

function sceneEnd() {
  const titleMask = revealMask(770, 430, 380, 190, 98.95, 1.0);
  return `
  <g opacity="0">${fadeIn(98.65, 0.7)}
    <circle cx="960" cy="480" r="200" fill="${C.teal}" opacity="0.03">
      <animate attributeName="r" values="190;230;190" dur="9s" repeatCount="indefinite"/>
      <animate attributeName="opacity" values="0.018;0.05;0.018" dur="9s" repeatCount="indefinite"/>
    </circle>
    <g transform="translate(960 372)" opacity="0">${fadeIn(98.8, 0.35)}
      <g transform="rotate(-5)">
        <rect x="-38" y="-38" width="76" height="76" rx="8" fill="none" stroke="${C.red}" stroke-width="2.6"/>
        <text x="0" y="16" text-anchor="middle" font-family="${BRUSH}" font-size="46" fill="${C.red}">砚</text>
      </g>
    </g>
    <g mask="${titleMask}">
      <text x="960" y="600" text-anchor="middle" font-family="${BRUSH}" font-size="156" letter-spacing="0.06em" fill="${C.ink}">砚舟</text>
    </g>
    <g transform="translate(960 664)">
      <g opacity="0">${enter(99.35, 0.8, 14)}
        <text text-anchor="middle" font-family="${SERIF}" font-size="26" letter-spacing="0.62em" fill="${C.ink2}">伴写小说工具</text>
      </g>
    </g>
    <rect x="750" y="712" width="0" height="2" rx="1" fill="${C.teal}" opacity="0.8">
      ${anim('width', '0;420', 99.6, 0.9)}
    </rect>
    <g transform="translate(960 766)" opacity="0">${fadeIn(99.75, 0.7)}
      <text text-anchor="middle" font-family="${SANS}" font-size="19" letter-spacing="0.16em" fill="${C.ink2}">本地优先 · 无需登录 · 数据在你自己机器上</text>
    </g>
    <g transform="translate(960 828)" opacity="0">${fadeIn(99.9, 0.6)}
      <text text-anchor="middle" font-family="${MONO}" font-size="16" letter-spacing="0.04em" fill="${C.teal}">github.com/hemppp/yanzhou</text>
    </g>
    <g transform="translate(960 862)" opacity="0">${fadeIn(100.0, 0.6)}
      <text text-anchor="middle" font-family="${SANS}" font-size="13" letter-spacing="0.18em" fill="${C.mute}">Tauri 桌面版 · 62 MB · 2026</text>
    </g>

    <g transform="translate(960 920)">
      <g opacity="0">${enter(101.2, 0.8, 14)}
        <g>
          <animate attributeName="opacity" values="1;0.9;1" dur="3.6s" repeatCount="indefinite"/>
          <rect x="-204" y="-28" width="408" height="56" rx="28" fill="${C.teal}"/>
          <g transform="translate(-164 1)">
            <path d="M0 -13 L3.8 -4.4 L13 -4 L5.9 2 L8.1 10.5 L0 5.6 L-8.1 10.5 L-5.9 2 L-13 -4 L-3.8 -4.4 Z" fill="#F7F5EF"/>
          </g>
          <text x="16" y="7" text-anchor="middle" font-family="${SANS}" font-size="20" letter-spacing="0.08em" fill="#F7F5EF">去 GitHub 点个 Star</text>
        </g>
      </g>
    </g>
  </g>`;
}

/* ------------------------------------------------------------------ */
/* 组装                                                                 */
/* ------------------------------------------------------------------ */

function buildSvg() {
  const scenes = [
    sceneHero(),
    featureScene({
      inT: 4.6, outT: 12.6, index: '01 — 书架', title: '书架',
      lines: ['所有作品、字数与目标，一眼看清。', '从空空如也到长篇连载，都从这里开始。'],
      mock: bookshelfMock(4.8), items: SHELF_ITEMS,
    }),
    featureScene({
      inT: 12.6, outT: 20.6, index: '02 — 创作台', title: '创作台',
      lines: ['写作、资料与工具，各归其位。', '标签与分屏，按你的习惯摆。'],
      mock: shellMock(12.8), items: SHELL_ITEMS,
    }),
    featureScene({
      inT: 20.6, outT: 29.6, index: '03 — 编辑器', title: '编辑器',
      lines: ['正文是唯一的主角。', '自动保存、实时字数，ghost 在光标处等你。'],
      mock: editorMock(20.8), items: EDITOR_ITEMS, gridY: 512,
    }),
    featureScene({
      inT: 29.6, outT: 38.6, index: '03 — 编辑器 · 视图', title: '换个姿势写',
      lines: ['纸张、分屏与夜色。', '换个姿势，继续写。'],
      mock: pageMock(29.8), items: VIEW_ITEMS, gridY: 512,
    }),
    featureScene({
      inT: 38.6, outT: 46.6, index: '04 — 章节与大纲', title: '章节与大纲',
      lines: ['章节是骨架，大纲是地图。', '故事时间，落在每一条大纲上。'],
      mock: chapterOutlineMock(38.8), items: OUTLINE_ITEMS,
    }),
    featureScene({
      inT: 46.6, outT: 55.6, index: '05 — 资料库 · 其一', title: '资料与设定',
      lines: ['人物、地点、物品与事件。', '设定不再散落在文档里。'],
      items: MATERIAL_ITEMS_1, gridY: 430, watermark: '设',
    }),
    featureScene({
      inT: 55.6, outT: 64.6, index: '05 — 资料库 · 其二', title: '都找得回来',
      lines: ['参考、笔记、快照与批注。', '写过的每一版，都找得回来。'],
      items: MATERIAL_ITEMS_2, gridY: 430, watermark: '档',
    }),
    featureScene({
      inT: 64.6, outT: 73.6, index: '06 — AI · 其一', title: 'AI 陪写',
      lines: ['不替你写。', '对话、拆书、续写与灵感。'],
      mock: chatMock(64.8), items: AI_ITEMS_1, gridY: 584,
    }),
    featureScene({
      inT: 73.6, outT: 82.6, index: '06 — AI · 其二', title: '从抽卡到风格',
      lines: ['扫描、检查、生成与技能库。', '每一步都可以接管。'],
      items: AI_ITEMS_2, gridY: 420, watermark: '智',
    }),
    featureScene({
      inT: 82.6, outT: 90.6, index: '07 — 工具与扩展', title: '工具与扩展',
      lines: ['扫榜、搜索、插件与发布。', '从灵感到上架，一条链路。'],
      mock: toolsMock(82.8), items: TOOL_ITEMS,
    }),
    featureScene({
      inT: 90.6, outT: 98.6, index: '08 — 桌面与本地', title: '桌面与本地',
      lines: ['Tauri 桌面版，62 MB。', '数据在你自己机器上，打开即写。'],
      mock: desktopMock(90.8), items: DESKTOP_ITEMS, cols: 3, gridY: 456,
    }),
    sceneEnd(),
  ].join('');

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" style="max-width:100vw;height:auto;display:block" role="img" aria-labelledby="promoTitle promoDesc">
  <title id="promoTitle">砚舟 · 全功能宣传片</title>
  <desc id="promoDesc">砚舟小说写作台的全功能导览：书架、创作台、编辑器、章节与大纲、资料库、AI、工具与桌面版，约 109 秒。</desc>
  ${defs()}
  ${background(DUR)}
  ${scenes}
  <g>
    <rect x="160" y="1058" width="1600" height="2" rx="1" fill="${C.ink}" opacity="0.06"/>
    <rect x="160" y="1058" width="0" height="2" rx="1" fill="${C.teal}" opacity="0.45">
      ${anim('width', '0;1600', 0, DUR, { linear: true })}
    </rect>
  </g>
  <g transform="translate(1848 1044)" opacity="0.55">
    <text text-anchor="end" font-family="${SANS}" font-size="11" letter-spacing="0.42em" fill="${C.mute}">YANZHOU · 2026</text>
  </g>
</svg>`;
}

function main() {
  fs.mkdirSync(OUT_DIR, { recursive: true });
  const svg = buildSvg();
  const html = htmlPlayer(svg, '砚舟 · 全功能宣传片', '109s · 1920×1080 · SVG · 全功能版');
  const svgPath = path.join(OUT_DIR, 'yanzhou-promo-detailed.svg');
  const htmlPath = path.join(OUT_DIR, 'yanzhou-promo-detailed.html');
  fs.writeFileSync(svgPath, svg, 'utf8');
  fs.writeFileSync(htmlPath, html, 'utf8');
  const kb = (s) => (Buffer.byteLength(s, 'utf8') / 1024).toFixed(1);
  console.log(`[promo-detailed] svg  → ${path.relative(ROOT, svgPath)} (${kb(svg)} KB)`);
  console.log(`[promo-detailed] html → ${path.relative(ROOT, htmlPath)} (${kb(html)} KB)`);
}

main();

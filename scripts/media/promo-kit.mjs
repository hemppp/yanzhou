/**
 * 宣传片公共绘图工具（SMIL 动画 + 版式）。
 * 供 generate-promo-svg.mjs（27s 预告）与 generate-promo-detailed.mjs（全功能版）复用。
 */

export const W = 1920;
export const H = 1080;

export const C = {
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

export const BRUSH = "STXingkai, '华文行楷', KaiTi, '楷体', 'Songti SC', serif";
export const SERIF = "'Songti SC', 'SimSun', 'Noto Serif SC', serif";
export const SANS = "'Microsoft YaHei', 'PingFang SC', 'Noto Sans SC', sans-serif";
export const MONO = "'Cascadia Mono', 'JetBrains Mono', Consolas, monospace";
export const EASE = '0.22 0.8 0.25 1';

export function keyTimes(n) {
  if (n === 2) return '0;1';
  if (n === 3) return '0;.5;1';
  if (n === 4) return '0;.33;.67;1';
  return Array.from({ length: n }, (_, i) => (i / (n - 1)).toFixed(3)).join(';');
}

export function anim(attr, values, begin, dur, opts = {}) {
  const n = values.split(';').length;
  const splines = Array.from({ length: n - 1 }, () => opts.ease || EASE).join(';');
  return `<animate attributeName="${attr}" values="${values}" keyTimes="${keyTimes(n)}" begin="${begin}s" dur="${dur}s" fill="freeze" calcMode="${
    opts.linear ? 'linear' : 'spline'
  }"${opts.linear ? '' : ` keySplines="${splines}"`}${opts.repeat ? ` repeatCount="${opts.repeat}"` : ''}/>`;
}

export const fadeIn = (begin, dur = 0.7, to = '1') => anim('opacity', `0;${to}`, begin, dur);
export const fadeOut = (begin, dur = 0.5) => anim('opacity', '1;0', begin, dur);

export const moveY = (begin, dur = 0.8, dy = 22) =>
  `<animateTransform attributeName="transform" type="translate" values="0 ${dy};0 0" keyTimes="0;1" begin="${begin}s" dur="${dur}s" fill="freeze" calcMode="spline" keySplines="${EASE}"/>`;

export const moveX = (begin, dur = 0.8, dx = 28) =>
  `<animateTransform attributeName="transform" type="translate" values="${dx} 0;0 0" keyTimes="0;1" begin="${begin}s" dur="${dur}s" fill="freeze" calcMode="spline" keySplines="${EASE}"/>`;

export const enter = (begin, dur = 0.8, dy = 22) => fadeIn(begin, dur) + moveY(begin, dur, dy);

export const scene = (inT, outT, body) =>
  `<g opacity="0">${fadeIn(inT, 0.7)}${fadeOut(outT, 0.55)}${body}</g>`;

let maskSeq = 0;
export const maskDefs = [];

export function revealMask(x, y, w, h, begin, dur, blurId = 'edgeBlur') {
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

export function textWidth(text, size, spacingEm = 0.06) {
  return text.length * size + (text.length - 1) * size * spacingEm + 32;
}

export function background(dur = 120) {
  const particles = Array.from({ length: 18 }, (_, i) => {
    const x = 120 + ((i * 223) % 1660);
    const y = 180 + ((i * 157) % 760);
    const r = 1.1 + (i % 3) * 0.5;
    const dx = i % 2 ? 7 : -7;
    const dy = -9 - (i % 4) * 3;
    return `<circle cx="${x}" cy="${y}" r="${r}" fill="${C.ink}" opacity="0.08">
      <animate attributeName="opacity" values="0.03;0.14;0.03" dur="${8 + (i % 5)}s" begin="-${(i * 0.6).toFixed(1)}s" repeatCount="indefinite"/>
      <animateTransform attributeName="transform" type="translate" values="0 0;${dx} ${dy};0 0" dur="${11 + (i % 6)}s" begin="-${(i * 0.45).toFixed(1)}s" repeatCount="indefinite"/>
    </circle>`;
  }).join('');
  return `
  <rect width="${W}" height="${H}" fill="url(#paperGrad)"/>
  ${particles}
  <g fill="${C.ink}" opacity="0.09">
    <path d="M0 1004 C 210 918 352 952 520 892 C 690 832 806 918 968 876 C 1150 828 1272 902 1436 862 C 1614 818 1762 878 1920 840 L1920 1080 L0 1080 Z">
      <animateTransform attributeName="transform" type="translate" values="0 0;26 0;0 0" dur="${dur}s" repeatCount="indefinite"/>
    </path>
  </g>
  <g fill="${C.ink}" opacity="0.055">
    <path d="M0 1042 C 240 982 400 1016 610 968 C 800 924 940 990 1120 952 C 1320 910 1480 976 1640 940 C 1780 908 1860 928 1920 916 L1920 1080 L0 1080 Z">
      <animateTransform attributeName="transform" type="translate" values="0 0;-18 0;0 0" dur="${dur}s" repeatCount="indefinite"/>
    </path>
  </g>
  <g fill="#FFFFFF" opacity="0.5">
    <ellipse cx="520" cy="1012" rx="360" ry="26">
      <animateTransform attributeName="transform" type="translate" values="0 0;60 0;0 0" dur="${dur}s" repeatCount="indefinite"/>
    </ellipse>
    <ellipse cx="1360" cy="1040" rx="420" ry="22" opacity="0.7">
      <animateTransform attributeName="transform" type="translate" values="0 0;-48 0;0 0" dur="${dur}s" repeatCount="indefinite"/>
    </ellipse>
  </g>
  <rect width="${W}" height="${H}" filter="url(#grain)" opacity="0.32"/>
  <rect width="${W}" height="${H}" fill="url(#vignette)"/>`;
}

export function indexLabel(text, t) {
  return `
  <g transform="translate(160 292)">
    <g opacity="0">${enter(t, 0.65, 14)}
      <rect x="0" y="-9" width="34" height="2" rx="1" fill="${C.teal}" opacity="0.9"/>
      <text x="52" y="0" font-family="${SANS}" font-size="14" letter-spacing="0.34em" fill="${C.teal}">${text}</text>
    </g>
  </g>`;
}

export function captionTitle(title, t, y = 430) {
  const w = textWidth(title, 58, 0.08);
  const mask = revealMask(160, y - 74, w, 98, t + 0.1, 0.95);
  return `
  <g mask="${mask}">
    <text x="160" y="${y}" font-family="${SERIF}" font-size="58" font-weight="600" letter-spacing="0.08em" fill="${C.ink}">${title}</text>
  </g>`;
}

export function captionLines(lines, t, y = 506) {
  return lines
    .map(
      (line, i) => `
    <g transform="translate(160 ${y + i * 42})">
      <g opacity="0">${enter(t + 0.28 + i * 0.1, 0.7, 12)}
        <text x="0" y="0" font-family="${SANS}" font-size="21" letter-spacing="0.02em" fill="${C.ink2}">${line}</text>
      </g>
    </g>`,
    )
    .join('');
}

export function glyph(g, size = 46) {
  return `
    <rect width="${size}" height="${size}" rx="12" fill="${C.soft}"/>
    <text x="${size / 2}" y="${size * 0.66}" text-anchor="middle" font-family="${SERIF}" font-size="${size * 0.46}" fill="${C.teal}">${g}</text>`;
}

/**
 * 功能卡片网格。
 * items: [{ glyph, name, desc }]
 */
export function featureGrid(items, opts) {
  const {
    x = 660,
    y = 470,
    cols = 3,
    t = 0,
    itemW = 360,
    itemH = 120,
    gapX = 24,
    gapY = 22,
  } = opts || {};
  return items
    .map((item, i) => {
      const cx = x + (i % cols) * (itemW + gapX);
      const cy = y + Math.floor(i / cols) * (itemH + gapY);
      return `
    <g transform="translate(${cx} ${cy})">
      <g opacity="0">${fadeIn(t + i * 0.07, 0.5)}${moveY(t + i * 0.07, 0.55, 12)}
        <g>
          <animateTransform attributeName="transform" type="translate" values="0 0;0 -2.4;0 0" dur="${(6.4 + (i % 5) * 0.8).toFixed(1)}s" begin="-${(i * 0.7).toFixed(1)}s" repeatCount="indefinite"/>
          <rect width="${itemW}" height="${itemH}" rx="18" fill="${C.paper2}" stroke="${C.line}"/>
          <g transform="translate(24 24)">
            <animate attributeName="opacity" values="0.82;1;0.82" dur="${(5 + (i % 4) * 0.9).toFixed(1)}s" begin="-${(i * 0.5).toFixed(1)}s" repeatCount="indefinite"/>
            ${glyph(item.glyph)}
          </g>
          <text x="86" y="46" font-family="${SERIF}" font-size="21" font-weight="600" letter-spacing="0.04em" fill="${C.ink}">${item.name}</text>
          <text x="86" y="76" font-family="${SANS}" font-size="13.5" letter-spacing="0.01em" fill="${C.mute}">${item.desc}</text>
          <text x="${itemW - 22}" y="36" text-anchor="end" font-family="${MONO}" font-size="11" fill="${C.mute}" opacity="0.6">${String(i + 1).padStart(2, '0')}</text>
        </g>
      </g>
    </g>`;
    })
    .join('');
}

/** 窗口外壳：圆角卡片 + 顶栏。 */
export function mockWindow(w, h, title, t, opts = {}) {
  const bar = opts.bar ?? 46;
  return `
  <g opacity="0">${enter(t, 0.8, 26)}
    <rect width="${w}" height="${h}" rx="20" fill="${C.paper2}" stroke="${C.line}" filter="url(#cardShadow)"/>
    <path d="M0 20 Q0 0 20 0 H${w - 20} Q${w} 0 ${w} 20 V${bar} H0 Z" fill="${C.soft}"/>
    <circle cx="26" cy="${bar / 2}" r="4.5" fill="${C.line}"/>
    <circle cx="44" cy="${bar / 2}" r="4.5" fill="${C.line}"/>
    <circle cx="62" cy="${bar / 2}" r="4.5" fill="${C.line}"/>
    <text x="88" y="${bar / 2 + 5}" font-family="${SANS}" font-size="13" letter-spacing="0.06em" fill="${C.mute}">${title}</text>
  </g>`;
}

/** 通用 SVG defs。 */
export function defs(extra = '') {
  return `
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
      <feDropShadow dx="0" dy="20" stdDeviation="30" flood-color="${C.ink}" flood-opacity="0.10"/>
    </filter>
    <filter id="cardShadowSoft" x="-15%" y="-15%" width="130%" height="150%">
      <feDropShadow dx="0" dy="10" stdDeviation="18" flood-color="${C.ink}" flood-opacity="0.07"/>
    </filter>
    ${maskDefs.join('')}
    ${extra}
  </defs>`;
}

/** 带控制条的 HTML 播放器。 */
export function htmlPlayer(svg, title, durationLabel) {
  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>${title}</title>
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
    <span>${durationLabel}</span>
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

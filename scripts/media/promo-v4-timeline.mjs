/**
 * 砚舟宣传片 v4 时间轴（约 89.2 秒 · 系统文台账篇）。
 * 画面脚本 generate-promo-v4.mjs、配乐 generate-promo-music-v4.mjs、
 * 混音 build-promo-v4-audio.mjs 共用此模块。
 *
 * 所有时间单位为秒。VOICE 为各段旁白起点（Edge TTS · 云扬，+16% 语速，按实测时长排布）。
 */

export const DURATION = 89.2;

export const T = {
  hook: [0.0, 7.8],
  brand: [7.8, 12.4],
  overview: [12.4, 18.0],
  credits: [18.0, 37.5],
  acquire: [37.5, 52.2],
  transfer: [52.2, 71.3],
  desktop: [71.3, 76.9],
  outro: [76.9, DURATION],
};

export const chapters = [
  { n: '01', name: '台账', t: T.overview[0], t1: T.credits[0] },
  { n: '02', name: '积分', t: T.credits[0], t1: T.acquire[0] },
  { n: '03', name: '物品', t: T.acquire[0], t1: T.transfer[0] },
  { n: '04', name: '流转', t: T.transfer[0], t1: T.desktop[0] },
  { n: '05', name: '桌面', t: T.desktop[0], t1: T.outro[0] },
];

/** 旁白起点（与 .tmp/tts/v4/segments-v4.json 的 id 对应） */
export const VOICE = {
  hook: 0.55,       // 6.94s → 7.49
  brand: 8.05,      // 3.74s → 11.79
  overview: 12.70,  // 4.94s → 17.64
  credits1: 18.30,  // 5.45s → 23.75
  credits2: 24.10,  // 4.78s → 28.88
  credits3: 29.20,  // 5.14s → 34.34
  acquire1: 37.80,  // 6.36s → 44.16
  acquire2: 44.50,  // 5.62s → 50.12
  transfer1: 52.50, // 7.27s → 59.77
  transfer2: 60.10, // 8.93s → 69.03
  desktop: 71.60,   // 4.70s → 76.30
  outro1: 77.20,    // 3.55s → 80.75
  outro2: 81.10,    // 7.75s → 88.85
};

/** 片尾 GitHub 卡片与系统提示（与 outro2 旁白对齐） */
export const OUTRO = {
  title: 77.10,
  chips: 77.45,
  card: 82.35,
  btn: 84.55,
  toast: 86.35,
  foot: 78.15,
  credit: 83.25,
};

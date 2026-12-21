/**
 * 砚舟宣传片 v3 时间轴（约 88.6 秒）。
 * 画面脚本 generate-promo-v3.mjs、配乐 generate-promo-music-v3.mjs、
 * 混音 build-promo-v3-audio.mjs 共用此模块，保证场景、旁白、配乐对齐。
 *
 * 所有时间单位为秒。VOICE 为各段旁白起点（曼波音色，1.2x 语速，按实测时长排布）。
 */

export const DURATION = 88.6;

export const T = {
  hook: [0.0, 6.6],
  brand: [6.6, 12.0],
  split: [12.0, 17.5],
  skills: [17.5, 31.8],
  proposal: [31.8, 45.8],
  diff: [45.8, 54.0],
  write: [54.0, 68.6],
  focus: [68.6, 72.9],
  desktop: [72.9, 79.0],
  outro: [79.0, DURATION],
};

export const chapters = [
  { n: '01', name: '分屏', t: T.split[0], t1: T.skills[0] },
  { n: '02', name: '技能', t: T.skills[0], t1: T.proposal[0] },
  { n: '03', name: '提案', t: T.proposal[0], t1: T.diff[0] },
  { n: '04', name: '对比', t: T.diff[0], t1: T.write[0] },
  { n: '05', name: '写作', t: T.write[0], t1: T.focus[0] },
  { n: '06', name: '专注', t: T.focus[0], t1: T.desktop[0] },
  { n: '07', name: '桌面', t: T.desktop[0], t1: T.outro[0] },
];

/** 旁白起点（与 .tmp/tts/v3/script.json 的 id 对应；各段实测时长见 .tmp/tts/v3/segments-v3.json） */
export const VOICE = {
  hook1: 0.55,     // 4.405s → 4.96
  brand: 6.85,     // 4.450s → 11.30
  split: 12.3,     // 4.254s → 16.55
  skills_a: 17.8,  // 6.896s → 24.70
  skills_b: 25.1,  // 2.255s → 27.36
  skill2: 27.85,   // 3.351s → 31.20
  proposal: 32.15, // 8.276s → 40.43
  confirm: 40.95,  // 4.162s → 45.11
  diff: 46.15,     // 6.746s → 52.90
  writing: 54.35,  // 7.656s → 62.01
  status: 62.5,    // 5.637s → 68.14
  focus: 68.95,    // 3.288s → 72.24
  desktop: 73.2,   // 4.987s → 78.19
  outro1: 79.35,   // 2.548s → 81.90
  outro2: 82.35,   // 2.884s → 85.23
};

/** 片尾 GitHub 卡片与按钮出现时间（与 outro2 旁白对齐） */
export const OUTRO = {
  title: 79.30,
  seal: 80.10,
  slogan: 79.85,
  card: 82.50,
  btn: 83.25,
  foot: 80.15,
  stat: 83.70,
  credit: 84.10,
};

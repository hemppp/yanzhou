#!/usr/bin/env node
/**
 * 砚舟宣传片 v4 原创配乐（全部代码合成，无版权素材）· 赛博 HUD / 电子脉冲风，96 BPM。
 *
 * 与 v3「水墨 + 毡琴」完全不同：冷色合成器铺底 + 八分音符贝斯 + 软四拍底鼓 +
 * 数字噪声踩镲 + 锯齿波琶音 + 章节切换「系统提示」电子音。
 *
 * 结构（对齐 promo-v4-timeline.mjs）：
 *   - 0–7.8s     钩子：A 小调暗涌低音 + 故障电子滴答 + 稀疏脉冲
 *   - 7.8–12.4   品牌：Am(add9) 铺底亮起，一记系统提示音
 *   - 12.4–18.0  总览：Fmaj7，八分贝斯与琶音进入
 *   - 18.0–76.9  章节：Am–F–C–G 循环，四拍底鼓 + 锯齿琶音 + 踩镲
 *                （积分 18.0 / 物品 37.5 / 流转 52.2 各有提示音与铙钹扫频；
 *                  桌面 71.3 起抽掉鼓组，只剩宽铺底）
 *   - 76.9–89.2  片尾：C–F–C 暖色解决 + 明亮琶音 + CTA 提示音 + 渐弱
 *
 * 用法：node scripts/media/generate-promo-music-v4.mjs
 * 产物：release/promo/v4/yanzhou-promo-music-v4.wav（48kHz / 16-bit / stereo）
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DURATION, T, OUTRO } from './promo-v4-timeline.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'release', 'promo', 'v4');
const OUT = path.join(OUT_DIR, 'yanzhou-promo-music-v4.wav');

const SR = 48000;
const DUR = DURATION;
const N = Math.floor(SR * DUR);
const L = new Float32Array(N);
const R = new Float32Array(N);
const smooth = (x) => { const t = Math.min(1, Math.max(0, x)); return t * t * (3 - 2 * t); };

const BPM = 96;
const BEAT = 60 / BPM;         // 0.625s
const EIGHTH = BEAT / 2;       // 0.3125s
const SIXTEENTH = BEAT / 4;    // 0.15625s

const HZ = {
  A1: 55.0, F1: 43.654, G1: 48.999, C2: 65.406,
  A2: 110.0, F2: 87.307, G2: 97.999, Bb2: 116.541, C3: 130.813,
  D3: 146.832, E3: 164.814, F3: 174.614, G3: 195.998, A3: 220.0, B3: 246.942,
  C4: 261.626, D4: 293.665, E4: 329.628, F4: 349.228, G4: 391.995, A4: 440.0,
  B4: 493.883, C5: 523.251, D5: 587.33, E5: 659.255, F5: 698.456, G5: 783.991,
  A5: 880.0, B5: 987.767, C6: 1046.502, D6: 1174.659, E6: 1318.51, G6: 1567.98,
};

const BRAND = T.brand[0];     // 7.8
const CH = T.overview[0];     // 12.4
const OUT_START = T.outro[0]; // 76.9
const DESK = T.desktop[0];    // 71.3

/* ---------------- 和声铺底 ---------------- */
const CHORDS = [
  // 钩子：暗涌 A 小调
  { start: 0.0, end: BRAND + 0.4, notes: [HZ.A2, HZ.E3, HZ.A3, HZ.C4], bass: HZ.A1, kind: 'intro' },
  // 品牌
  { start: BRAND, end: CH + 0.3, notes: [HZ.A2, HZ.E3, HZ.B3, HZ.C4, HZ.E4], bass: HZ.A1, kind: 'brand' },
  // 总览
  { start: CH, end: T.credits[0] + 0.2, notes: [HZ.F2, HZ.C3, HZ.E3, HZ.A3, HZ.C4], bass: HZ.F1, kind: 'main' },
  // 积分 18.0–37.5：Am F C G
  { start: 18.0, end: 23.0, notes: [HZ.A2, HZ.E3, HZ.A3, HZ.C4, HZ.E4], bass: HZ.A1, kind: 'main' },
  { start: 23.0, end: 28.0, notes: [HZ.F2, HZ.C3, HZ.F3, HZ.A3, HZ.E4], bass: HZ.F1, kind: 'main' },
  { start: 28.0, end: 33.0, notes: [HZ.C2, HZ.G3, HZ.C4, HZ.E4, HZ.G4], bass: HZ.C2, kind: 'main' },
  { start: 33.0, end: 37.5, notes: [HZ.G1, HZ.D3, HZ.G3, HZ.B3, HZ.D4], bass: HZ.G1, kind: 'main' },
  // 物品 37.5–52.2：Am F C
  { start: 37.5, end: 42.5, notes: [HZ.A2, HZ.E3, HZ.A3, HZ.C4, HZ.E4], bass: HZ.A1, kind: 'main' },
  { start: 42.5, end: 47.5, notes: [HZ.F2, HZ.C3, HZ.F3, HZ.A3, HZ.C4], bass: HZ.F1, kind: 'main' },
  { start: 47.5, end: 52.2, notes: [HZ.C2, HZ.G3, HZ.C4, HZ.E4, HZ.G4], bass: HZ.C2, kind: 'main' },
  // 流转 52.2–71.3：Am G F Am（略紧张）
  { start: 52.2, end: 57.2, notes: [HZ.A2, HZ.E3, HZ.A3, HZ.C4, HZ.E4], bass: HZ.A1, kind: 'drive' },
  { start: 57.2, end: 62.2, notes: [HZ.G1, HZ.D3, HZ.G3, HZ.B3, HZ.D4], bass: HZ.G1, kind: 'drive' },
  { start: 62.2, end: 67.2, notes: [HZ.F2, HZ.C3, HZ.F3, HZ.A3, HZ.C4], bass: HZ.F1, kind: 'drive' },
  { start: 67.2, end: DESK + 0.3, notes: [HZ.A2, HZ.E3, HZ.A3, HZ.B3, HZ.E4], bass: HZ.A1, kind: 'drive' },
  // 桌面 71.3–76.9：抽掉鼓组，宽铺底
  { start: DESK, end: OUT_START + 0.4, notes: [HZ.F2, HZ.C3, HZ.E3, HZ.G3, HZ.A3, HZ.C4], bass: HZ.F1, kind: 'break' },
  // 片尾：C – F – C
  { start: OUT_START, end: OUT_START + 4.8, notes: [HZ.C3, HZ.G3, HZ.C4, HZ.E4, HZ.G4], bass: HZ.C2, kind: 'outro' },
  { start: OUT_START + 4.8, end: OUT_START + 8.6, notes: [HZ.F2, HZ.C3, HZ.A3, HZ.C4, HZ.E4], bass: HZ.F1, kind: 'outro' },
  { start: OUT_START + 8.6, end: DUR, notes: [HZ.C2, HZ.G3, HZ.C4, HZ.E4, HZ.G4, HZ.C5], bass: HZ.C2, kind: 'outro' },
];

for (let i = 0; i < N; i += 1) {
  const t = i / SR;
  const master = smooth(t / 1.8) * smooth((DUR - t) / 1.8);
  let padL = 0;
  let padR = 0;
  for (const c of CHORDS) {
    if (t < c.start - 2.0 || t > c.end + 2.2) continue;
    const env = smooth((t - (c.start - 2.0)) / 2.8) * (1 - smooth((t - (c.end - 1.0)) / 3.0));
    if (env <= 0.0001) continue;
    const intensity = c.kind === 'outro' ? 1.15 : c.kind === 'break' ? 1.2 : c.kind === 'intro' ? 0.85 : c.kind === 'drive' ? 1.05 : 1.0;
    for (let k = 0; k < c.notes.length; k += 1) {
      const f = c.notes[k];
      const detL = 1 + (k % 2 === 0 ? 0.0026 : -0.0020);
      const detR = 1 + (k % 2 === 0 ? -0.0022 : 0.0024);
      const ph = k * 1.3 + c.start * 0.31;
      const lfo = 0.78 + 0.22 * Math.sin(2 * Math.PI * 0.13 * t + k * 0.7);
      const a = 0.0125 * env * intensity * lfo;
      const saw = (ph0) => Math.sin(ph0) + 0.34 * Math.sin(2 * ph0) + 0.16 * Math.sin(3 * ph0) + 0.07 * Math.sin(4 * ph0);
      padL += saw(2 * Math.PI * f * detL * t + ph) * a;
      padR += saw(2 * Math.PI * f * detR * t + ph + 0.6) * a;
    }
  }
  L[i] += padL * 0.62 * master;
  R[i] += padR * 0.62 * master;
}

/* ---------------- 合成贝斯（八分音符） ---------------- */
function addBassNote(time, freq, amp, dur, bright = 0.0) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(dur * SR);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const tt = j / SR;
    const env = Math.min(1, tt / 0.008) * Math.exp(-tt / (dur * 0.62)) * (1 - smooth((tt - (dur - 0.03)) / 0.03));
    const ph = 2 * Math.PI * freq * tt;
    const v = (Math.sin(ph) + 0.42 * Math.sin(2 * ph) + (0.16 + bright * 0.2) * Math.sin(3 * ph) + 0.08 * Math.sin(4 * ph)) * amp * env;
    L[start + j] += v * 0.92;
    R[start + j] += v * 0.92;
  }
}
const BASS_PAT = {
  intro: [1, 0, 0, 1, 0, 0, 1, 0],
  main: [1, 0, 1, 1, 0, 1, 1, 0],
  drive: [1, 1, 0, 1, 1, 0, 1, 1],
};
function renderBass(rangeStart, rangeEnd, pattern, level, octaveJump = 0) {
  let b = 0;
  for (let t = rangeStart; t < rangeEnd - 0.02; t += EIGHTH, b += 1) {
    const ch = CHORDS.find((c) => t >= c.start && t < c.end);
    const step = pattern[b % pattern.length];
    if (!step) continue;
    if (ch.kind === 'break') continue;
    const accent = b % 4 === 0 ? 1.0 : 0.78;
    addBassNote(t, ch.bass * (b % 8 === 6 ? 2 : 1), level * accent, EIGHTH * 0.92);
  }
}
// 简化：直接按段落渲染
renderBass(0.0, BRAND, BASS_PAT.intro, 0.055);
renderBass(BRAND, CH, [1, 0, 0, 0, 1, 0, 0, 0], 0.05);
renderBass(CH, T.credits[0], BASS_PAT.main, 0.06);
renderBass(T.credits[0], T.acquire[0], BASS_PAT.main, 0.066);
renderBass(T.acquire[0], T.transfer[0], BASS_PAT.main, 0.068);
renderBass(T.transfer[0], DESK, BASS_PAT.drive, 0.072);
renderBass(OUT_START, DUR - 1.8, [1, 0, 0, 1, 0, 0, 1, 0], 0.058);

/* ---------------- 软四拍底鼓 + 踩镲 ---------------- */
function addKick(time, amp) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(0.42 * SR);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const tt = j / SR;
    const env = Math.min(1, tt / 0.003) * Math.exp(-tt / 0.11);
    const f = 46 + 95 * Math.exp(-tt / 0.028);
    // 相位积分为扫频正弦
    const ph = 2 * Math.PI * (46 * tt + 95 * 0.028 * (1 - Math.exp(-tt / 0.028)));
    const v = Math.sin(ph) * amp * env;
    L[start + j] += v;
    R[start + j] += v;
  }
}
function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6D2B79F5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const rnd = mulberry32(0x5A17C0DE);
function addHat(time, amp, decay = 0.028, pan = 0.12) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(decay * 6 * SR);
  const gl = Math.cos(((pan + 1) * Math.PI) / 4);
  const gr = Math.sin(((pan + 1) * Math.PI) / 4);
  let prev = 0;
  for (let j = 0; j < len && start + j < N; j += 1) {
    const tt = j / SR;
    const white = rnd() * 2 - 1;
    const hp = white - prev; // 近似高通
    prev = white;
    const env = Math.min(1, tt / 0.001) * Math.exp(-tt / decay);
    const v = hp * amp * env;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}

// 底鼓：7.8–18 轻脉冲，18–71.3 四拍，片尾 76.9–84 轻四拍后收住
for (let t = BRAND, b = 0; t < CH - 0.02; t += BEAT, b += 1) addKick(t, b % 2 === 0 ? 0.050 : 0.034);
for (let t = T.credits[0], b = 0; t < DESK - 0.02; t += BEAT, b += 1) {
  const inDrive = t >= T.transfer[0];
  const lvl = inDrive ? 0.105 : 0.092;
  addKick(t, b % 4 === 0 ? lvl : lvl * 0.86);
}
for (let t = OUT_START, b = 0; t < OUT_START + 7.5; t += BEAT, b += 1) addKick(t, 0.062 * (1 - b / 22));

// 踩镲：章节段反拍八分 + 十六分装饰；钩子段稀疏故障滴答
for (let t = T.credits[0], b = 0; t < DESK - 0.02; t += EIGHTH, b += 1) {
  if (b % 2 === 1) addHat(t, 0.020, 0.030, b % 4 === 3 ? -0.25 : 0.2);
  else if (t >= T.acquire[0] && b % 8 === 2) addHat(t, 0.010, 0.02, 0.32);
  if (t >= T.transfer[0] && b % 4 === 2) addHat(t + SIXTEENTH, 0.011, 0.016, -0.3);
}
for (let t = 1.25, b = 0; t < BRAND - 0.2; t += EIGHTH, b += 1) {
  if (b % 4 === 1 || b % 7 === 3) addHat(t, 0.012, 0.022, (b % 3 - 1) * 0.3);
}
for (let t = OUT_START, b = 0; t < OUT_START + 8.0; t += EIGHTH, b += 1) {
  if (b % 2 === 1) addHat(t, 0.014 * (1 - b / 30), 0.03, 0.18);
}

/* ---------------- 锯齿波琶音（主旋律脉冲） ---------------- */
function addPluck(time, freq, amp, pan, decay = 0.26, bright = 1.0) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(Math.min(1.6, decay * 5) * SR);
  const gl = Math.cos(((pan + 1) * Math.PI) / 4);
  const gr = Math.sin(((pan + 1) * Math.PI) / 4);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const tt = j / SR;
    const attack = Math.min(1, tt / 0.004);
    const d = Math.exp(-tt / decay);
    const ph = 2 * Math.PI * freq * tt;
    const s =
      Math.sin(ph) * 1.0 +
      Math.sin(2 * ph) * 0.46 * bright * Math.exp(-tt / (decay * 0.9)) +
      Math.sin(3 * ph) * 0.26 * bright * Math.exp(-tt / (decay * 0.65)) +
      Math.sin(4 * ph) * 0.14 * bright * Math.exp(-tt / (decay * 0.45)) +
      Math.sin(5 * ph) * 0.08 * bright * Math.exp(-tt / (decay * 0.32));
    const v = s * amp * attack * d;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}
function addBell(time, freq, amp, pan = 0, decay = 1.4) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(decay * 4 * SR);
  const gl = Math.cos(((pan + 1) * Math.PI) / 4);
  const gr = Math.sin(((pan + 1) * Math.PI) / 4);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const tt = j / SR;
    const attack = Math.min(1, tt / 0.003);
    const d = Math.exp(-tt / decay);
    const trem = 0.86 + 0.14 * Math.sin(2 * Math.PI * 5.2 * tt);
    const s =
      Math.sin(2 * Math.PI * freq * tt) +
      Math.sin(2 * Math.PI * freq * 2.01 * tt) * 0.34 * Math.exp(-tt / (decay * 0.5)) +
      Math.sin(2 * Math.PI * freq * 3.02 * tt) * 0.14 * Math.exp(-tt / (decay * 0.25));
    const v = s * amp * attack * d * trem;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}

const ARPS = {
  Am: [HZ.A4, HZ.E4, HZ.C5, HZ.E4, HZ.A4, HZ.B4, HZ.E5, HZ.C5],
  F: [HZ.F4, HZ.C5, HZ.A4, HZ.C5, HZ.F4, HZ.G4, HZ.C5, HZ.A4],
  C: [HZ.C5, HZ.G4, HZ.E5, HZ.G4, HZ.C5, HZ.D5, HZ.G5, HZ.E5],
  G: [HZ.G4, HZ.D5, HZ.B4, HZ.D5, HZ.G4, HZ.A4, HZ.D5, HZ.B4],
};
const keyOf = (ch) => {
  if (Math.abs(ch.bass - HZ.A1) < 1) return 'Am';
  if (Math.abs(ch.bass - HZ.F1) < 1) return 'F';
  if (Math.abs(ch.bass - HZ.C2) < 1) return 'C';
  return 'G';
};
function renderArp(rangeStart, rangeEnd, level, step = EIGHTH, bright = 1.0, octave = 1) {
  let k = 0;
  for (let t = rangeStart; t < rangeEnd - 0.02; t += step, k += 1) {
    const ch = CHORDS.find((c) => t >= c.start && t < c.end);
    if (!ch || ch.kind === 'break' || ch.kind === 'intro') continue;
    const pat = ARPS[keyOf(ch)];
    const f = pat[k % pat.length] * octave;
    const accent = k % 4 === 0 ? 1.0 : k % 4 === 2 ? 0.84 : 0.68;
    const wob = Math.sin(k * 1.9) * 0.004;
    addPluck(t + wob, f, level * accent, k % 2 ? 0.34 : -0.3, 0.24, bright);
    if (k % 8 === 5) addPluck(t + step * 0.5, f * 2, level * 0.3, k % 2 ? -0.42 : 0.42, 0.16, bright * 0.8);
  }
}
renderArp(CH, T.credits[0], 0.024, EIGHTH, 0.8);
renderArp(T.credits[0], T.acquire[0], 0.030, EIGHTH, 1.0);
renderArp(T.acquire[0], T.transfer[0], 0.032, EIGHTH, 1.1);
renderArp(T.transfer[0], DESK, 0.034, SIXTEENTH * 2, 1.0);
// 流转段再叠一层十六分高音琶音，制造「流转」推进感
for (let t = T.transfer[0] + EIGHTH, k = 0; t < DESK - 0.02; t += EIGHTH, k += 1) {
  const ch = CHORDS.find((c) => t >= c.start && t < c.end);
  const pat = ARPS[keyOf(ch)];
  addPluck(t, pat[(k * 3 + 2) % pat.length] * 2, 0.011 * (k % 2 ? 0.7 : 1.0), k % 2 ? -0.5 : 0.5, 0.12, 0.7);
}
// 片尾明亮琶音
{
  const outroNotes = [HZ.C5, HZ.E5, HZ.G5, HZ.C6, HZ.G5, HZ.E5, HZ.G5, HZ.E5];
  let k = 0;
  for (let t = OUT_START + 0.05; t < DUR - 1.6; t += EIGHTH, k += 1) {
    const fade = 1 - 0.45 * smooth((t - (DUR - 4.5)) / 3.0);
    addPluck(t, outroNotes[k % outroNotes.length], 0.034 * fade, k % 2 ? 0.3 : -0.28, 0.34, 1.0);
    if (k % 4 === 2) addBell(t + 0.01, outroNotes[k % outroNotes.length] * 1.5, 0.010 * fade, k % 2 ? -0.3 : 0.3, 1.1);
  }
}

/* ---------------- 系统提示音 / 转场音 / 故障滴答 ---------------- */
function addBlip(time, f0, f1, dur, amp, pan = 0) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(dur * SR);
  const gl = Math.cos(((pan + 1) * Math.PI) / 4);
  const gr = Math.sin(((pan + 1) * Math.PI) / 4);
  let ph = 0;
  for (let j = 0; j < len && start + j < N; j += 1) {
    const tt = j / SR;
    const u = tt / dur;
    const f = f0 + (f1 - f0) * u;
    ph += (2 * Math.PI * f) / SR;
    const env = Math.min(1, tt / 0.004) * Math.exp(-tt / (dur * 0.42));
    const v = (Math.sin(ph) + 0.25 * Math.sin(2 * ph)) * amp * env;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}
// 章节转场：上滑双音 + 铃
const cues = [
  [BRAND - 0.04, 1],
  [CH - 0.04, 1],
  [T.credits[0] - 0.04, 1],
  [T.acquire[0] - 0.04, 1],
  [T.transfer[0] - 0.04, 1],
  [DESK - 0.04, 0],
];
for (const [tt, on] of cues) {
  if (on) {
    addBlip(tt, 660, 1320, 0.16, 0.030, -0.25);
    addBlip(tt + 0.085, 990, 1980, 0.16, 0.022, 0.25);
    addBell(tt + 0.04, HZ.A5, 0.020, 0.1, 0.9);
  } else {
    // 桌面段：下沉提示音
    addBlip(tt, 1320, 440, 0.32, 0.030, 0);
    addBell(tt, HZ.E5, 0.022, 0, 1.2);
  }
}
// 钩子段：故障滴答（与画面闪烁呼应）
for (let t = 0.45; t < BRAND - 0.3; t += 0.9) {
  addBlip(t, 180 + (Math.floor(t * 7) % 3) * 90, 90, 0.07, 0.028, (Math.floor(t * 5) % 3 - 1) * 0.35);
  addBlip(t + 0.16, 1600, 620, 0.05, 0.014, 0.3);
}
// 积分段：流水入账「叮」声（对应七笔结余步进）
for (const off of [6.25, 6.75, 7.25, 7.75, 8.25, 8.75, 9.25]) {
  addBell(T.credits[0] + off, HZ.E6, 0.010, (Math.floor(off * 10) % 2 ? 0.25 : -0.25), 0.5);
}
// 流转段：六条流转 + 推导完成提示
for (let i = 0; i < 6; i += 1) addBlip(T.transfer[0] + 2.0 + i * 0.75, 880 + i * 90, 1320 + i * 90, 0.07, 0.012, i % 2 ? 0.3 : -0.3);
addBell(T.transfer[0] + 14.4, HZ.C6, 0.018, 0.15, 0.9);

// 片尾
addBell(OUT_START, HZ.C6, 0.034, 0, 1.6);
addBell(OUT_START + 0.07, HZ.G5, 0.024, 0.3, 1.4);
addBell(OUT_START + 0.14, HZ.E5, 0.020, -0.3, 1.3);
addBell(OUTRO.card - 0.05, HZ.G5, 0.024, -0.2, 1.0);
addBell(OUTRO.btn, HZ.C6, 0.034, -0.25, 1.2);
addBell(OUTRO.btn + 0.07, HZ.E6, 0.026, 0.25, 1.1);
addBlip(OUTRO.toast - 0.03, 990, 1480, 0.12, 0.024, 0.1);
addBlip(OUTRO.toast + 0.11, 1320, 1980, 0.14, 0.020, -0.1);

/* ---------------- 延迟 + 轻混响 ---------------- */
function reverb(buf, delaySec, feedback, wet) {
  const d = Math.floor(delaySec * SR);
  const line = new Float32Array(d);
  let idx = 0;
  for (let i = 0; i < N; i += 1) {
    const read = line[idx];
    line[idx] = buf[i] + read * feedback;
    buf[i] += read * wet;
    idx = (idx + 1) % d;
  }
}
reverb(L, 0.156, 0.30, 0.16); // 附点十六分回声（96 BPM）
reverb(R, 0.234, 0.28, 0.15);
reverb(L, 0.3125, 0.22, 0.10);
reverb(R, 0.391, 0.2, 0.10);

/* ---------------- 归一化并写 WAV ---------------- */
let peak = 0;
for (let i = 0; i < N; i += 1) peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
const gain = peak > 0 ? 0.62 / peak : 1;
const data = Buffer.alloc(44 + N * 4);
data.write('RIFF', 0);
data.writeUInt32LE(36 + N * 4, 4);
data.write('WAVE', 8);
data.write('fmt ', 12);
data.writeUInt32LE(16, 16);
data.writeUInt16LE(1, 20);
data.writeUInt16LE(2, 22);
data.writeUInt32LE(SR, 24);
data.writeUInt32LE(SR * 4, 28);
data.writeUInt16LE(4, 32);
data.writeUInt16LE(16, 34);
data.write('data', 36);
data.writeUInt32LE(N * 4, 40);
for (let i = 0; i < N; i += 1) {
  const l = Math.max(-1, Math.min(1, L[i] * gain));
  const r = Math.max(-1, Math.min(1, R[i] * gain));
  data.writeInt16LE(Math.round(l * 32767), 44 + i * 4);
  data.writeInt16LE(Math.round(r * 32767), 46 + i * 4);
}
fs.mkdirSync(OUT_DIR, { recursive: true });
fs.writeFileSync(OUT, data);
console.log(`[music-v4] ${path.relative(ROOT, OUT)} · ${(N / SR).toFixed(1)}s · peak_scale ${gain.toFixed(2)} · ${(data.length / 1024 / 1024).toFixed(1)} MB`);

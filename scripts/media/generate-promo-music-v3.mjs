#!/usr/bin/env node
/**
 * 砚舟宣传片 v3 原创配乐（无版权素材，全部代码合成，72 BPM，与 v3 时间轴对齐）。
 *
 * 结构：
 *   - 0–7.6s    冷开场：D 持续低音 + 极疏铺底
 *   - 7.6–11.6  品牌：Dm9 铺底渐暖，泛音铃一声
 *   - 11.6–81.8 章节：Dm9–B♭maj7–Fmaj7–Cadd9 / Gm9 / C 循环，
 *               柔和心跳低音 + 毡琴质感琶音（每个场景切换处给铃音）
 *   - 81.8–92.6 片尾：F 大调暖色解决 + 高音铃 + 渐弱
 *
 * 用法：node scripts/media/generate-promo-music-v3.mjs
 * 产物：release/promo/v3/yanzhou-promo-music-v3.wav（48kHz / 16-bit / stereo）
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DURATION, T, OUTRO } from './promo-v3-timeline.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'release', 'promo', 'v3');
const OUT = path.join(OUT_DIR, 'yanzhou-promo-music-v3.wav');

const SR = 48000;
const DUR = DURATION;
const N = Math.floor(SR * DUR);

const HZ = {
  D2: 73.416, F2: 87.307, G2: 97.999, A2: 110.0, Bb2: 116.541, C3: 130.813,
  D3: 146.832, E3: 164.814, F3: 174.614, G3: 195.998, A3: 220.0, Bb3: 233.082,
  C4: 261.626, D4: 293.665, E4: 329.628, F4: 349.228, G4: 391.995, A4: 440.0,
  Bb4: 466.164, C5: 523.251, D5: 587.33, E5: 659.255, F5: 698.456, G5: 783.991,
  A5: 880.0, C6: 1046.502, D6: 1174.659, F6: 1396.913,
};

const L = new Float32Array(N);
const R = new Float32Array(N);
const smooth = (x) => { const t = Math.min(1, Math.max(0, x)); return t * t * (3 - 2 * t); };

const CH_START = T.split[0]; // 11.6
const OUT_START = T.outro[0]; // 81.8
const BRAND_START = T.brand[0]; // 7.6

/* ---------------- 和弦铺底 ---------------- */
const BBM = [HZ.Bb2, HZ.D3, HZ.F3, HZ.A3];
const FM = [HZ.F3, HZ.A3, HZ.C4, HZ.E4];
const CM = [HZ.C3, HZ.E3, HZ.G3, HZ.D4];
const GMM = [HZ.G2, HZ.Bb2, HZ.D3, HZ.F3, HZ.A3];

// 章节段：每 6.5s 一换和弦（与场景起点 12.0 / 17.5 / 31.8 / 45.8 / 54.0 / 68.6 / 72.9 / 79.0 对齐）
const MAIN = [
  { start: CH_START, end: 13.9, notes: [HZ.D3, HZ.F3, HZ.A3, HZ.D4], bass: HZ.D2, arp: 'Dm', amp: 0.036 },
  { start: 13.9, end: 20.4, notes: BBM, bass: HZ.Bb2, arp: 'Bb', amp: 0.038 },
  { start: 20.4, end: 26.9, notes: FM, bass: HZ.F2, arp: 'F', amp: 0.040 },
  { start: 26.9, end: 33.4, notes: CM, bass: HZ.C3, arp: 'C', amp: 0.038 },
  { start: 33.4, end: 39.9, notes: [HZ.D3, HZ.F3, HZ.A3, HZ.C4, HZ.E4], bass: HZ.D2, arp: 'Dm', amp: 0.040 },
  { start: 39.9, end: 46.4, notes: BBM, bass: HZ.Bb2, arp: 'Bb', amp: 0.039 },
  { start: 46.4, end: 52.9, notes: FM, bass: HZ.F2, arp: 'F', amp: 0.042 },
  { start: 52.9, end: 59.4, notes: CM, bass: HZ.C3, arp: 'C', amp: 0.039 },
  { start: 59.4, end: 65.9, notes: GMM, bass: HZ.G2, arp: 'Gm', amp: 0.041 },
  { start: 65.9, end: 72.4, notes: CM, bass: HZ.C3, arp: 'C', amp: 0.042 },
  { start: 72.4, end: 75.0, notes: FM, bass: HZ.F2, arp: 'F', amp: 0.030 },
  { start: 74.6, end: OUT_START + 0.6, notes: BBM, bass: HZ.Bb2, arp: 'Bb', amp: 0.040 },
];

const CHORDS = [
  { start: 0.0, end: BRAND_START + 1.0, notes: [HZ.D3, HZ.F3, HZ.A3, HZ.D4], bass: HZ.D2, kind: 'intro' },
  { start: BRAND_START, end: 13.9, notes: [HZ.D3, HZ.F3, HZ.A3, HZ.C4], bass: HZ.D2, kind: 'main' },
  ...MAIN.slice(1).map((m) => ({ start: m.start, end: m.end, notes: m.notes, bass: m.bass, kind: 'main' })),
  // 片尾：F → Bb → F（暖色解决）
  { start: OUT_START, end: OUT_START + 4.6, notes: [HZ.F3, HZ.A3, HZ.C4, HZ.G4], bass: HZ.F2, kind: 'outro' },
  { start: OUT_START + 4.2, end: OUT_START + 6.9, notes: [HZ.Bb3, HZ.D4, HZ.F4, HZ.A4], bass: HZ.Bb2, kind: 'outro' },
  { start: OUT_START + 6.5, end: DUR, notes: [HZ.F3, HZ.A3, HZ.C4, HZ.F4], bass: HZ.F2, kind: 'outro' },
];

for (let i = 0; i < N; i += 1) {
  const t = i / SR;
  const master = smooth(t / 2.2) * smooth((DUR - t) / 1.6);
  let padL = 0;
  let padR = 0;
  for (const c of CHORDS) {
    if (t < c.start - 2.5 || t > c.end + 2.5) continue;
    const env = smooth((t - (c.start - 2.5)) / 3.2) * (1 - smooth((t - (c.end - 1.2)) / 3.2));
    if (env <= 0.0001) continue;
    const intensity = c.kind === 'outro' ? 1.25 : c.kind === 'main' ? 1.0 : 0.72;
    for (let k = 0; k < c.notes.length; k += 1) {
      const f = c.notes[k];
      const det = 1 + (k % 2 === 0 ? 0.0018 : -0.0014);
      const phase = k * 0.9 + (c.start * 0.7);
      const lfo = 0.8 + 0.2 * Math.sin(2 * Math.PI * 0.07 * t + k);
      const a = 0.0135 * env * intensity * lfo;
      padL += Math.sin(2 * Math.PI * f * t + phase) * a;
      padR += Math.sin(2 * Math.PI * f * det * t + phase + 0.7) * a * 0.92;
      padL += Math.sin(2 * Math.PI * f * 2 * t + phase) * a * 0.10;
      padR += Math.sin(2 * Math.PI * f * 2 * det * t + phase + 0.4) * a * 0.10;
    }
  }
  let bass = 0;
  for (const c of CHORDS) {
    if (t < c.start - 2.0 || t > c.end + 2.0) continue;
    const env = smooth((t - (c.start - 2.0)) / 2.6) * (1 - smooth((t - (c.end - 1.0)) / 2.6));
    if (env <= 0.0001) continue;
    const lvl = c.kind === 'main' ? 0.030 : c.kind === 'outro' ? 0.038 : 0.022;
    bass += Math.sin(2 * Math.PI * c.bass * t) * lvl * env * (0.85 + 0.15 * Math.sin(2 * Math.PI * 0.11 * t));
  }
  L[i] += (padL * 0.72 + bass) * master;
  R[i] += (padR * 0.72 + bass) * master;
}

/* ---------------- 毡琴琶音 ---------------- */
function addPluck(time, freq, amp, pan, decay = 1.25) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(Math.min(4.2, decay * 3.2) * SR);
  const gl = Math.cos(((pan + 1) * Math.PI) / 4);
  const gr = Math.sin(((pan + 1) * Math.PI) / 4);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const t = j / SR;
    const attack = Math.min(1, t / 0.016);
    const d = Math.exp(-t / decay);
    const hammer = Math.exp(-t / 0.05) * 0.10;
    const s =
      Math.sin(2 * Math.PI * freq * t) * 1.0 +
      Math.sin(2 * Math.PI * freq * 2 * t) * 0.30 * Math.exp(-t / (decay * 0.55)) +
      Math.sin(2 * Math.PI * freq * 3 * t) * 0.10 * Math.exp(-t / (decay * 0.34)) +
      Math.sin(2 * Math.PI * freq * 4.02 * t) * hammer;
    const v = s * amp * attack * d;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}
function addBell(time, freq, amp, pan = 0) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(4.5 * SR);
  const gl = Math.cos(((pan + 1) * Math.PI) / 4);
  const gr = Math.sin(((pan + 1) * Math.PI) / 4);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const t = j / SR;
    const attack = Math.min(1, t / 0.008);
    const d = Math.exp(-t / 1.9);
    const trem = 0.85 + 0.15 * Math.sin(2 * Math.PI * 4.2 * t);
    const s =
      Math.sin(2 * Math.PI * freq * t) * 1.0 +
      Math.sin(2 * Math.PI * freq * 2.76 * t) * 0.25 * Math.exp(-t / 0.7) +
      Math.sin(2 * Math.PI * freq * 5.4 * t) * 0.08 * Math.exp(-t / 0.3);
    const v = s * amp * attack * d * trem;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}

const Dm = [HZ.D4, HZ.A4, HZ.F4, HZ.C5, HZ.E5, HZ.C5, HZ.A4, HZ.F4];
const Bb = [HZ.Bb3, HZ.F4, HZ.D4, HZ.A4, HZ.F4, HZ.D4, HZ.Bb3, HZ.A4];
const F = [HZ.F4, HZ.C5, HZ.A4, HZ.E5, HZ.C5, HZ.A4, HZ.F4, HZ.C5];
const C = [HZ.C4, HZ.G4, HZ.E4, HZ.D5, HZ.G4, HZ.E4, HZ.C4, HZ.G4];
const Gm = [HZ.G4, HZ.D5, HZ.Bb4, HZ.F5, HZ.D5, HZ.Bb4, HZ.A4, HZ.F4];
const Fout = [HZ.F4, HZ.C5, HZ.A4, HZ.F5, HZ.C5, HZ.A4, HZ.G4, HZ.C5];

// 章节段琶音（八分音符，0.4167s/个），与和弦切换对齐
const ARPS = { Dm, Bb, F, C, Gm };
const ARP_SECTIONS = [
  ...MAIN.map((m) => ({ start: m.start, end: m.end, notes: ARPS[m.arp], amp: m.amp })),
  // 片尾：更明亮上行的琶音
  { start: OUT_START, end: OUT_START + 4.4, notes: Fout, amp: 0.050, bright: true },
  { start: OUT_START + 4.4, end: OUT_START + 6.9, notes: [HZ.Bb4, HZ.F5, HZ.D5, HZ.A4, HZ.F4, HZ.D4], amp: 0.048 },
  { start: OUT_START + 6.9, end: OUT_START + 9.3, notes: [HZ.F4, HZ.C5, HZ.A4, HZ.F5], amp: 0.052, bright: true },
];
const EIGHTH = 60 / 72 / 2; // 0.41667s
let u = 0;
for (const sec of ARP_SECTIONS) {
  let t = sec.start;
  let k = 0;
  while (t < sec.end - 0.05) {
    const f = sec.notes[k % sec.notes.length];
    const accent = k % 4 === 0 ? 1.0 : k % 4 === 2 ? 0.82 : 0.68;
    addPluck(t + (Math.sin(u * 1.7) * 0.006), f, sec.amp * accent, k % 2 ? 0.26 : -0.2, 1.25);
    if (sec.bright && k % 4 === 2) addBell(t + 0.02, f * 2, 0.018, k % 2 ? 0.35 : -0.3);
    if (k % 8 === 3) addPluck(t + EIGHTH * 0.5, f * 2, sec.amp * 0.34, -0.38, 0.9);
    t += EIGHTH;
    k += 1;
    u += 1;
  }
}

// 转场铃音
addBell(BRAND_START - 0.05, HZ.D5, 0.028, -0.1);
addBell(T.split[0] - 0.05, HZ.A4, 0.030, 0.15);
addBell(T.skills[0] - 0.05, HZ.D5, 0.022, 0.2);
addBell(T.proposal[0] - 0.05, HZ.F5, 0.026, -0.15);
addBell(T.diff[0] - 0.05, HZ.C5, 0.028, 0.1);
addBell(T.write[0] - 0.05, HZ.A4, 0.026, -0.2);
addBell(T.focus[0] - 0.05, HZ.C5, 0.022, 0.2);
addBell(T.desktop[0] - 0.05, HZ.D5, 0.024, -0.1);
addBell(OUT_START, HZ.F5, 0.040, 0);
addBell(OUT_START + 0.06, HZ.C6, 0.020, 0.3);
// 片尾 CTA 提示音（对应“去 GitHub 点个 Star”按钮点亮）
addBell(OUTRO.btn, HZ.A5, 0.036, -0.25);
addBell(OUTRO.btn + 0.06, HZ.C6, 0.028, 0.25);
addBell(OUTRO.btn + 1.53, HZ.F5, 0.036, 0.2);
addBell(OUTRO.btn + 2.05, HZ.A5, 0.030, -0.2);
addBell(OUTRO.btn + 2.6, HZ.C6, 0.024, 0.1);

/* ---------------- 柔和心跳低音（章节段） ---------------- */
function addPulse(time, freq, amp) {
  const start = Math.floor(time * SR);
  if (start < 0 || start >= N) return;
  const len = Math.floor(0.55 * SR);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const t = j / SR;
    const env = Math.min(1, t / 0.006) * Math.exp(-t / 0.16);
    const f = freq * (1 + 0.6 * Math.exp(-t / 0.03));
    const v = Math.sin(2 * Math.PI * f * t) * amp * env;
    L[start + j] += v;
    R[start + j] += v;
  }
}
const BEAT = 60 / 72;
for (let t = CH_START, b = 0; t < OUT_START; t += BEAT / 2, b += 1) {
  if (b % 2 === 0) {
    const c = CHORDS.find((x) => t >= x.start && t < x.end) || CHORDS[1];
    const lvl = t < 13.4 ? 0.030 : 0.040;
    addPulse(t, c.bass, lvl * (b % 4 === 0 ? 1.0 : 0.72));
  }
}

/* ---------------- 延迟混响 ---------------- */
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
reverb(L, 0.21, 0.34, 0.20);
reverb(R, 0.27, 0.32, 0.19);
reverb(L, 0.37, 0.28, 0.14);
reverb(R, 0.43, 0.26, 0.14);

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
console.log(`[music-v3] ${path.relative(ROOT, OUT)} · ${(N / SR).toFixed(1)}s · peak_scale ${gain.toFixed(2)} · ${(data.length / 1024 / 1024).toFixed(1)} MB`);

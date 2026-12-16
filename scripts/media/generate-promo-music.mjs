#!/usr/bin/env node
/**
 * 为宣传片合成一段水墨氛围背景音乐（原创、无版权素材）。
 *
 * 构成：
 *   - D/A 低音持续音（drone）+ 缓慢的四和弦铺底（Dm–B♭–F–C）
 *   - 稀疏的拨弦（五声音阶，带泛音与指数衰减）
 *   - 极低的空气噪声与两道延迟混响
 *
 * 用法：node scripts/media/generate-promo-music.mjs [durationSec]
 * 产物：release/promo/yanzhou-promo-music.wav（48kHz / 16-bit / stereo）
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const OUT_DIR = path.join(ROOT, 'release', 'promo');
const OUT = path.join(OUT_DIR, 'yanzhou-promo-music.wav');

const SR = 48000;
const DUR = Number(process.argv[2] || 104.8);
const N = Math.floor(SR * DUR);

const HZ = {
  D2: 73.416, A2: 110.0, Bb2: 116.541, C3: 130.813, D3: 146.832,
  E3: 164.814, F3: 174.614, G3: 195.998, A3: 220.0, C4: 261.626,
  D4: 293.665, F4: 349.228, G4: 391.995, A4: 440.0,
};

const CHORDS = [
  { start: 0, end: 16, notes: [HZ.D3, HZ.F3, HZ.A3] },      // Dm
  { start: 16, end: 32, notes: [HZ.Bb2, HZ.D3, HZ.F3] },    // B♭
  { start: 32, end: 48, notes: [HZ.F3, HZ.A3, HZ.C4] },     // F
  { start: 48, end: 64, notes: [HZ.C3, HZ.E3, HZ.G3] },     // C
  { start: 64, end: 80, notes: [HZ.D3, HZ.F3, HZ.A3] },     // Dm
  { start: 80, end: 96, notes: [HZ.Bb2, HZ.D3, HZ.F3] },    // B♭
  { start: 96, end: DUR, notes: [HZ.F3, HZ.A3, HZ.C4] },    // F
];

const PLUCK_TIMES = [
  5.6, 9.4, 13.1, 17.0, 21.2, 24.8, 28.6, 32.4, 36.8, 40.2, 44.6, 48.2,
  52.6, 56.1, 60.4, 64.2, 68.6, 72.2, 76.8, 80.1, 84.4, 88.0, 92.6, 96.2,
];
const PLUCK_NOTES = [
  HZ.D4, HZ.A3, HZ.F4, HZ.C4, HZ.G4, HZ.D4, HZ.F4, HZ.A4,
  HZ.G4, HZ.D4, HZ.C4, HZ.A3, HZ.F4, HZ.D4, HZ.G4, HZ.C4,
  HZ.A4, HZ.F4, HZ.D4, HZ.G4, HZ.A3, HZ.C4, HZ.F4, HZ.D4,
];

const L = new Float32Array(N);
const R = new Float32Array(N);

const smooth = (x) => {
  const t = Math.min(1, Math.max(0, x));
  return t * t * (3 - 2 * t);
};

// ---- 低音 drone 与和弦铺底 ------------------------------------------------
const droneNotes = [
  { f: HZ.D2, a: 0.030, phase: 0.0 },
  { f: HZ.A2, a: 0.020, phase: 1.7 },
  { f: HZ.D3, a: 0.012, phase: 3.1 },
];
let lpL = 0;
let lpR = 0;
for (let i = 0; i < N; i += 1) {
  const t = i / SR;
  const master = smooth(t / 2.5) * smooth((DUR - t) / 2.5);
  let pad = 0;
  for (const d of droneNotes) {
    const lfo = 0.75 + 0.25 * Math.sin(2 * Math.PI * 0.035 * t + d.phase);
    pad += Math.sin(2 * Math.PI * d.f * t + d.phase) * d.a * lfo;
    pad += Math.sin(2 * Math.PI * (d.f + 0.13) * t) * d.a * 0.35 * lfo;
  }
  for (const c of CHORDS) {
    if (t < c.start - 3 || t > c.end + 3) continue;
    const env =
      smooth((t - (c.start - 3)) / 4) * (1 - smooth((t - (c.end - 1)) / 4));
    if (env <= 0) continue;
    for (const f of c.notes) {
      pad += Math.sin(2 * Math.PI * f * t) * 0.013 * env;
      pad += Math.sin(2 * Math.PI * (f * 1.003) * t + 0.8) * 0.006 * env;
    }
  }
  // 一阶低通，去掉高频毛刺
  lpL += 0.16 * (pad - lpL);
  lpR += 0.16 * (pad - lpR);
  const width = 0.0025 * Math.sin(2 * Math.PI * 0.05 * t);
  L[i] += lpL * master + width;
  R[i] += lpR * master - width;
}

// ---- 拨弦 ----------------------------------------------------------------
function addPluck(time, freq, amp, pan) {
  const start = Math.floor(time * SR);
  const len = Math.floor(3.6 * SR);
  const gl = Math.cos((pan + 1) * Math.PI / 4);
  const gr = Math.sin((pan + 1) * Math.PI / 4);
  for (let j = 0; j < len && start + j < N; j += 1) {
    const t = j / SR;
    if (t < 0) continue;
    const attack = Math.min(1, t / 0.012);
    const decay = Math.exp(-t / 1.05);
    const s =
      Math.sin(2 * Math.PI * freq * t) * 1.0 +
      Math.sin(2 * Math.PI * freq * 2 * t) * 0.32 * Math.exp(-t / 0.7) +
      Math.sin(2 * Math.PI * freq * 3 * t) * 0.12 * Math.exp(-t / 0.45);
    const v = s * amp * attack * decay;
    L[start + j] += v * gl;
    R[start + j] += v * gr;
  }
}

PLUCK_TIMES.forEach((time, i) => {
  const amp = 0.045 + (i % 4) * 0.006;
  const pan = i % 2 ? 0.22 : -0.18;
  addPluck(time, PLUCK_NOTES[i % PLUCK_NOTES.length], amp, pan);
  if (i % 6 === 2) addPluck(time + 0.23, PLUCK_NOTES[(i + 4) % PLUCK_NOTES.length] * 0.5, amp * 0.55, -pan);
});

// 去掉「空气噪声」层：白噪声经低通后带出颗粒感，是「杂音」的主要来源。
// 音乐只用纯正弦 / 泛音，背景安静即无声。

// ---- 两道延迟混响 --------------------------------------------------------
function reverb(buf, delaySec, feedback, wet) {
  const d = Math.floor(delaySec * SR);
  const line = new Float32Array(d);
  let idx = 0;
  for (let i = 0; i < N; i += 1) {
    const read = line[idx];
    line[idx] = buf[i] + read * feedback;
    buf[i] = buf[i] + read * wet;
    idx = (idx + 1) % d;
  }
}
reverb(L, 0.19, 0.34, 0.22);
reverb(R, 0.23, 0.32, 0.20);
reverb(L, 0.31, 0.28, 0.16);
reverb(R, 0.37, 0.26, 0.15);

// ---- 归一化 + 写 WAV -----------------------------------------------------
let peak = 0;
for (let i = 0; i < N; i += 1) peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
const gain = peak > 0 ? 0.55 / peak : 1;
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
console.log(`[music] ${path.relative(ROOT, OUT)} · ${(N / SR).toFixed(1)}s · peak ${(0.55).toFixed(2)} · ${(data.length / 1024 / 1024).toFixed(1)} MB`);

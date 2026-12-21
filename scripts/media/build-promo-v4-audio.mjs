#!/usr/bin/env node
/**
 * 生成 v4 宣传片的字幕（SRT）与「云扬旁白（Edge TTS）+ 电子配乐」混音。
 *
 * 输入：
 *   .tmp/tts/v4/seg/*.mp3 + .tmp/tts/v4/segments-v4.json   Edge TTS zh-CN-YunyangNeural（+16%）
 *   release/promo/v4/yanzhou-promo-music-v4.wav            原创配乐
 * 产物：
 *   release/promo/v4/yanzhou-promo-v4.srt
 *   release/promo/v4/audio/voice-mix.wav（纯旁白，供检查）
 *   release/promo/v4/audio/mix.wav（旁白 + 配乐，侧链闪避）
 *   release/promo/v4/audio/cues.json
 *
 * 环境变量：VOICE_GAIN（默认 1.08） MUSIC_GAIN（默认 0.52） SC_THRESHOLD（默认 0.05）
 *          SC_RATIO（默认 6） SC_ATTACK（默认 10） SC_RELEASE（默认 450） SC_LEVEL（默认 2.0）
 */
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { DURATION, VOICE } from './promo-v4-timeline.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const V4 = path.join(ROOT, 'release', 'promo', 'v4');
const AUDIO = path.join(V4, 'audio');
const SEG = path.join(ROOT, '.tmp', 'tts', 'v4', 'seg');
const META = path.join(ROOT, '.tmp', 'tts', 'v4', 'segments-v4.json');
const FFMPEG = process.env.FFMPEG || 'F:/ruanjian/ffmpeg/ffmpeg-9.1-essentials_build/bin/ffmpeg.exe';

const VOICE_GAIN = Number(process.env.VOICE_GAIN || 1.08);
const MUSIC_GAIN = Number(process.env.MUSIC_GAIN || 0.52);
const SC_THRESHOLD = Number(process.env.SC_THRESHOLD || 0.05);
const SC_RATIO = Number(process.env.SC_RATIO || 6);
const SC_ATTACK = Number(process.env.SC_ATTACK || 10);
const SC_RELEASE = Number(process.env.SC_RELEASE || 450);
const SC_LEVEL = Number(process.env.SC_LEVEL || 2.0);

fs.mkdirSync(AUDIO, { recursive: true });
const meta = JSON.parse(fs.readFileSync(META, 'utf8'));
const byId = Object.fromEntries(meta.map((m) => [m.id, m]));
const ids = Object.keys(VOICE);

/* ---------------- SRT ---------------- */
const fmt = (sec) => {
  const ms = Math.max(0, Math.round(sec * 1000));
  const h = Math.floor(ms / 3600000);
  const m = Math.floor((ms % 3600000) / 60000);
  const s = Math.floor((ms % 60000) / 1000);
  const r = ms % 1000;
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')},${String(r).padStart(3, '0')}`;
};
let srt = '';
const srtEntries = [];
let cueIndex = 0;
let overflow = false;
for (const id of ids) {
  const m = byId[id];
  if (!m) { console.error(`[audio-v4] 缺少旁白段 ${id}`); process.exit(1); }
  const t0 = VOICE[id];
  const t1 = Math.min(DURATION, t0 + m.duration);
  if (t0 + m.duration > DURATION - 0.05) overflow = true;
  cueIndex += 1;
  srt += `${cueIndex}\n${fmt(t0)} --> ${fmt(t1)}\n${m.text}\n\n`;
  srtEntries.push({ index: cueIndex, id, t0: +t0.toFixed(2), t1: +t1.toFixed(2), dur: +m.duration.toFixed(2), text: m.text });
}
fs.writeFileSync(path.join(V4, 'yanzhou-promo-v4.srt'), srt, 'utf8');
fs.writeFileSync(path.join(AUDIO, 'cues.json'), JSON.stringify(srtEntries, null, 2));
const lastEnd = Math.max(...srtEntries.map((e) => e.t0 + e.dur));
console.log(`[audio-v4] SRT ${cueIndex} 条，旁白总时长 ${srtEntries.reduce((a, e) => a + e.dur, 0).toFixed(1)}s，最晚结束 ${lastEnd.toFixed(2)}s / ${DURATION}s${overflow ? '  ⚠ 超出片长' : ''}`);

/* ---------------- FFmpeg 混音 ---------------- */
const music = path.join(V4, 'yanzhou-promo-music-v4.wav');
const voiceOut = path.join(AUDIO, 'voice-mix.wav');
const mixOut = path.join(AUDIO, 'mix.wav');

// 每段旁白：高通 → FFT 降噪（加强：nf=-32 / nr=16）→ 响度归一 → 低通 → 48k 立体声 → 延迟到起点
const segChain = (id, i) => {
  const delay = Math.round(VOICE[id] * 1000);
  return `[${i}:a]highpass=f=80,afftdn=nf=-32:nr=16:tn=1,loudnorm=I=-17:TP=-2.5:LRA=7,lowpass=f=11000,aresample=48000,aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,volume=${VOICE_GAIN},adelay=${delay}:all=1[a${i}]`;
};
const voiceSum = `${ids.map((_, i) => `[a${i}]`).join('')}amix=inputs=${ids.length}:normalize=0:dropout_transition=0,acompressor=threshold=0.3:ratio=2.0:attack=8:release=150:makeup=1.0,apad=whole_dur=${DURATION},atrim=0:${DURATION}`;

const inputs = [];
for (const id of ids) inputs.push('-i', path.join(SEG, `${id}.mp3`));
inputs.push('-i', music);
const musicIdx = ids.length;

const filter = [];
ids.forEach((id, i) => filter.push(segChain(id, i)));
filter.push(`${voiceSum},asplit=2[voice][sc]`);
filter.push(`[${musicIdx}:a]volume=${MUSIC_GAIN}[m0]`);
filter.push(`[m0][sc]sidechaincompress=threshold=${SC_THRESHOLD}:ratio=${SC_RATIO}:attack=${SC_ATTACK}:release=${SC_RELEASE}:makeup=1:level_sc=${SC_LEVEL}[mduck]`);
filter.push(`[voice][mduck]amix=inputs=2:normalize=0:duration=longest,alimiter=limit=0.9:level=false,atrim=0:${DURATION}[aout]`);

console.log('[audio-v4] 混音中…');
const res = spawnSync(FFMPEG, ['-y', ...inputs, '-filter_complex', filter.join(';'), '-map', '[aout]', '-ar', '48000', '-ac', '2', '-c:a', 'pcm_s16le', mixOut], { encoding: 'utf8' });
if (res.status !== 0) {
  console.error(res.stderr.slice(-2500));
  process.exit(res.status || 1);
}
console.log('[audio-v4] mix.wav 完成:', (fs.statSync(mixOut).size / 1024 / 1024).toFixed(1), 'MB');

// 纯旁白（降噪后）供检查
const vfilter = [];
ids.forEach((id, i) => vfilter.push(segChain(id, i)));
vfilter.push(`${voiceSum},alimiter=limit=0.9:level=false[aout]`);
const vres = spawnSync(FFMPEG, ['-y', ...inputs.slice(0, ids.length * 2), '-filter_complex', vfilter.join(';'), '-map', '[aout]', '-ar', '48000', '-ac', '2', '-c:a', 'pcm_s16le', voiceOut], { encoding: 'utf8' });
if (vres.status !== 0) console.error(vres.stderr.slice(-1200));
else console.log('[audio-v4] voice-mix.wav 完成');

// 仅配乐（按混音增益）供检查
const mOut = path.join(AUDIO, 'music-only.wav');
const mres = spawnSync(FFMPEG, ['-y', '-i', music, '-filter_complex', `[0:a]volume=${MUSIC_GAIN},atrim=0:${DURATION}[aout]`, '-map', '[aout]', '-ar', '48000', '-ac', '2', '-c:a', 'pcm_s16le', mOut], { encoding: 'utf8' });
if (mres.status !== 0) console.error(mres.stderr.slice(-600));

function loudness(file) {
  const r = spawnSync(FFMPEG, ['-hide_banner', '-i', file, '-filter_complex', 'ebur128=peak=true', '-f', 'null', '-'], { encoding: 'utf8' });
  const out = r.stderr || '';
  const m = out.match(/Integrated loudness:\s*\n\s*I:\s*([-\d.]+)\s*LUFS/);
  const tp = out.match(/True peak:\s*\n\s*Peak:\s*([-\d.]+)\s*dBFS/);
  const lra = out.match(/Loudness range:\s*\n\s*LRA:\s*([\d.]+)\s*LU/);
  return { I: m ? Number(m[1]) : null, TP: tp ? Number(tp[1]) : null, LRA: lra ? Number(lra[1]) : null };
}
console.log('[audio-v4] mix 响度:', JSON.stringify(loudness(mixOut)));
console.log('[audio-v4] voice 响度:', JSON.stringify(loudness(voiceOut)));
console.log('[audio-v4] music-only 响度:', JSON.stringify(loudness(mOut)));

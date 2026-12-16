#!/usr/bin/env node
/**
 * 生成 v2 宣传片的字幕（SRT）与人声 + 配乐混音。
 *
 * 输入：
 *   release/promo/v2/audio/seg/*.mp3      Edge TTS 旁白分句
 *   release/promo/v2/audio/segments-v2.json（各句时长）
 *   release/promo/v2/yanzhou-promo-music-v2.wav（原创配乐）
 * 产物：
 *   release/promo/v2/yanzhou-promo-v2.srt
 *   release/promo/v2/audio/voice-mix.wav（纯旁白，供检查）
 *   release/promo/v2/audio/mix.wav（旁白 + 配乐，侧链闪避）
 */
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const V2 = path.join(ROOT, 'release', 'promo', 'v2');
const AUDIO = path.join(V2, 'audio');
const SEG = path.join(AUDIO, 'seg');
const FFMPEG = process.env.FFMPEG || 'F:/ruanjian/ffmpeg/ffmpeg-9.1-essentials_build/bin/ffmpeg.exe';
const DURATION = 91.6;

const STARTS = {
  h1: 0.55,
  h2: 4.74,
  brand: 11.25,
  shelf: 16.55,
  editor1: 24.75,
  editor2: 30.85,
  pose: 37.35,
  lib: 43.55,
  ai: 55.95,
  tools: 66.75,
  desktop: 74.15,
  outro1: 82.35,
  outro2: 87.30,
};

const CUES = {
  h1: ['写长篇，最怕的不是写不出来。'],
  h2: ['是写到一半，人物、伏笔、时间线，全走丢了。'],
  brand: ['砚舟，一张本地优先的小说写作台。'],
  shelf: ['书架一眼看清每本书的进度、字数和目标；', '手写与自动写作，分成两个书库。'],
  editor1: ['正文是唯一的主角。', '输入即保存，字数自己会走。'],
  editor2: ['停笔时，ghost 把下一句递到光标旁，', '按 Tab 才落笔。'],
  pose: ['纸张、夜色、专注模式，换一个姿势，继续写。'],
  lib: ['章节与大纲记着故事时间；', '人物关系、世界地图、伏笔、时间线，各自成图。', '写过的每一版，都找得回来。'],
  ai: ['AI 陪写，不替你写。', '对话、拆书、续写、灵感、抽卡、风格蒸馏——', '落不落笔，你说了算。'],
  tools: ['扫榜、搜索、插件按需挂载；', '写完，整书按章导出。'],
  desktop: ['Tauri 桌面版，六十二兆。', '数据在你自己机器上，', '不用登录，也不限次。'],
  outro1: ['砚舟。以笔为舟，写完你的故事。'],
  outro2: ['如果顺手，去 GitHub 点个 Star。'],
};

const meta = JSON.parse(fs.readFileSync(path.join(AUDIO, 'segments-v2.json'), 'utf8'));
const byId = Object.fromEntries(meta.map((m) => [m.id, m]));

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
let cueIndex = 0;
const srtEntries = [];
for (const [id, start] of Object.entries(STARTS)) {
  const dur = byId[id].duration;
  const pieces = CUES[id];
  const totalChars = pieces.reduce((a, p) => a + Array.from(p).length, 0);
  let cursor = start;
  for (const piece of pieces) {
    const share = (Array.from(piece).length / totalChars) * dur;
    const t0 = cursor;
    const t1 = cursor + share;
    cursor = t1;
    cueIndex += 1;
    srt += `${cueIndex}\n${fmt(t0)} --> ${fmt(t1)}\n${piece}\n\n`;
    srtEntries.push({ index: cueIndex, t0: +t0.toFixed(2), t1: +t1.toFixed(2), text: piece });
  }
}
fs.writeFileSync(path.join(V2, 'yanzhou-promo-v2.srt'), srt, 'utf8');
console.log(`[audio] SRT ${cueIndex} 条`);

/* ---------------- FFmpeg 混音 ---------------- */
const ids = Object.keys(STARTS);
const music = path.join(V2, 'yanzhou-promo-music-v2.wav');
const voiceOut = path.join(AUDIO, 'voice-mix.wav');
const mixOut = path.join(AUDIO, 'mix.wav');

const inputs = [];
for (const id of ids) inputs.push('-i', path.join(SEG, `${id}.mp3`));
inputs.push('-i', music);
const musicIdx = ids.length;

const filter = [];
ids.forEach((id, i) => {
  const delay = Math.round(STARTS[id] * 1000);
  filter.push(`[${i}:a]highpass=f=65,lowpass=f=11500,aresample=48000,aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,adelay=${delay}:all=1[a${i}]`);
});
filter.push(`${ids.map((_, i) => `[a${i}]`).join('')}amix=inputs=${ids.length}:normalize=0:dropout_transition=0,volume=3.1,acompressor=threshold=0.28:ratio=2.0:attack=8:release=150:makeup=1.0,apad=whole_dur=${DURATION},atrim=0:${DURATION},asplit=2[voice][sc]`);
filter.push(`[${musicIdx}:a]volume=0.78[m0]`);
filter.push(`[m0][sc]sidechaincompress=threshold=0.08:ratio=5:attack=25:release=480:makeup=1[mduck]`);
filter.push(`[voice][mduck]amix=inputs=2:normalize=0:duration=longest,alimiter=limit=0.89:level=false,atrim=0:${DURATION}[aout]`);

const args = ['-y', ...inputs, '-filter_complex', filter.join(';'), '-map', '[aout]', '-ar', '48000', '-ac', '2', '-c:a', 'pcm_s16le', mixOut];
console.log('[audio] 混音中…');
const res = spawnSync(FFMPEG, args, { encoding: 'utf8' });
if (res.status !== 0) {
  console.error(res.stderr.slice(-2500));
  process.exit(res.status || 1);
}
console.log('[audio] mix.wav 完成:', (fs.statSync(mixOut).size / 1024 / 1024).toFixed(1), 'MB');

// 额外输出纯旁白供检查
const vargs = ['-y', ...inputs.slice(0, ids.length * 2), '-filter_complex', `${ids.map((_, i) => `[${i}:a]highpass=f=65,lowpass=f=11500,aresample=48000,aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,adelay=${Math.round(STARTS[ids[i]] * 1000)}:all=1[a${i}]`).join(';')};${ids.map((_, i) => `[a${i}]`).join('')}amix=inputs=${ids.length}:normalize=0:dropout_transition=0,volume=3.1,acompressor=threshold=0.28:ratio=2.0:attack=8:release=150:makeup=1.0,apad=whole_dur=${DURATION},atrim=0:${DURATION},alimiter=limit=0.89:level=false[aout]`, '-map', '[aout]', '-ar', '48000', '-ac', '2', '-c:a', 'pcm_s16le', voiceOut];
const vres = spawnSync(FFMPEG, vargs, { encoding: 'utf8' });
if (vres.status !== 0) console.error(vres.stderr.slice(-1200));
else console.log('[audio] voice-mix.wav 完成');

// 响度检查（ebur128）
function loudness(file) {
  const r = spawnSync(FFMPEG, ['-hide_banner', '-i', file, '-filter_complex', 'ebur128=peak=true', '-f', 'null', '-'], { encoding: 'utf8' });
  const out = r.stderr || '';
  const m = out.match(/Integrated loudness:\s*\n\s*I:\s*([-\d.]+)\s*LUFS/);
  const tp = out.match(/True peak:\s*\n\s*Peak:\s*([-\d.]+)\s*dBFS/);
  const lra = out.match(/Loudness range:\s*\n\s*LRA:\s*([\d.]+)\s*LU/);
  return { I: m ? Number(m[1]) : null, TP: tp ? Number(tp[1]) : null, LRA: lra ? Number(lra[1]) : null };
}
console.log('[audio] mix 响度:', JSON.stringify(loudness(mixOut)));
console.log('[audio] voice 响度:', JSON.stringify(loudness(voiceOut)));
fs.writeFileSync(path.join(AUDIO, 'cues.json'), JSON.stringify(srtEntries, null, 2));

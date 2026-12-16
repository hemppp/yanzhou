#!/usr/bin/env node
/**
 * 把 record-promo-cdp.mjs 录下的 JPEG 帧编码成 MP4（H.264 / yuv420p / 30fps）。
 *
 * 用法：node scripts/media/encode-promo-mp4.mjs
 * 产物：release/promo/yanzhou-promo-detailed.mp4
 */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const RECORD = path.join(ROOT, '.tmp', 'promo-record');
const FRAMES = path.join(RECORD, 'frames');
const OUT_DIR = path.join(ROOT, 'release', 'promo');
const OUT = path.join(OUT_DIR, 'yanzhou-promo-detailed.mp4');

function findFfmpeg() {
  if (process.env.FFMPEG && fs.existsSync(process.env.FFMPEG)) return process.env.FFMPEG;
  const base = 'F:/ruanjian/ffmpeg';
  if (!fs.existsSync(base)) return 'ffmpeg';
  for (const dir of fs.readdirSync(base)) {
    const exe = path.join(base, dir, 'bin', 'ffmpeg.exe');
    if (fs.existsSync(exe)) return exe;
  }
  return 'ffmpeg';
}

const metaPath = path.join(RECORD, 'frames.json');
if (!fs.existsSync(metaPath)) {
  console.error('[encode] 缺少 frames.json，请先运行 record-promo-cdp.mjs');
  process.exit(1);
}
const { frames } = JSON.parse(fs.readFileSync(metaPath, 'utf8'));
if (!Array.isArray(frames) || frames.length < 30) {
  console.error('[encode] 帧数不足');
  process.exit(1);
}

let concat = 'ffconcat version 1.0\n';
for (let i = 0; i < frames.length; i += 1) {
  const f = frames[i];
  const next = frames[i + 1];
  const dur = next ? Math.min(0.25, Math.max(0.001, next.t - f.t)) : 1 / 30;
  concat += `file '${path.join(FRAMES, f.file).replace(/\\/g, '/')}'\n`;
  concat += `duration ${dur.toFixed(5)}\n`;
}
concat += `file '${path.join(FRAMES, frames[frames.length - 1].file).replace(/\\/g, '/')}'\n`;
concat += 'duration 0.03333\n';
const concatPath = path.join(RECORD, 'concat.txt');
fs.writeFileSync(concatPath, concat, 'utf8');

fs.mkdirSync(OUT_DIR, { recursive: true });
const ffmpeg = findFfmpeg();
console.log(`[encode] ffmpeg=${ffmpeg}`);
console.log(`[encode] 帧数=${frames.length}，预计时长=${frames[frames.length - 1].t.toFixed(2)}s`);

const args = [
  '-y',
  '-f', 'concat',
  '-safe', '0',
  '-i', concatPath,
  '-vf', 'fps=30,scale=1920:1080:flags=lanczos,format=yuv420p',
  '-c:v', 'libx264',
  '-preset', 'medium',
  '-crf', '18',
  '-pix_fmt', 'yuv420p',
  '-color_range', 'tv',
  '-movflags', '+faststart',
  '-an',
  OUT,
];
const res = spawnSync(ffmpeg, args, { stdio: 'inherit' });
if (res.status !== 0) {
  console.error(`[encode] ffmpeg 失败（code=${res.status}）`);
  process.exit(res.status || 1);
}

const stat = fs.statSync(OUT);
console.log(`[encode] 完成：${path.relative(ROOT, OUT)}（${(stat.size / 1024 / 1024).toFixed(1)} MB）`);
const probe = spawnSync(ffmpeg.replace(/ffmpeg\.exe$/i, 'ffprobe.exe'), [
  '-v', 'error',
  '-show_entries', 'format=duration,size',
  '-show_entries', 'stream=codec_name,width,height,r_frame_rate',
  '-of', 'default=noprint_wrappers=1',
  OUT,
], { encoding: 'utf8' });
if (probe.stdout) console.log(probe.stdout.trim());

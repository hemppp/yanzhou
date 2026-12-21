#!/usr/bin/env node
/**
 * v4 宣传片编码与封装：
 *   1. 逐帧 JPEG → H.264 MP4（1920×1080 / 30fps / yuv420p）→ release/promo/v4/yanzhou-promo-v4.mp4
 *   2. 合入旁白 + 配乐混音（响度归一）与中文软字幕 → release/promo/yanzhou-promo-v4-final.mp4
 *
 * 用法：node scripts/media/encode-promo-v4.mjs [--mux-only]
 */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..', '..');
const V4 = path.join(ROOT, 'release', 'promo', 'v4');
const FRAMES = path.join(ROOT, '.tmp', 'promo-v4', 'frames');
const OUT_SILENT = path.join(V4, 'yanzhou-promo-v4.mp4');
const OUT_FINAL = path.join(ROOT, 'release', 'promo', 'yanzhou-promo-v4-final.mp4');
const MIX = path.join(V4, 'audio', 'mix.wav');
const SRT = path.join(V4, 'yanzhou-promo-v4.srt');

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
const FFMPEG = findFfmpeg();
const FFPROBE = FFMPEG.replace(/ffmpeg\.exe$/i, 'ffprobe.exe');
const muxOnly = process.argv.includes('--mux-only');

if (!muxOnly) {
  const count = fs.existsSync(FRAMES) ? fs.readdirSync(FRAMES).filter((f) => /^f_\d{6}\.jpg$/.test(f)).length : 0;
  if (count < 100) {
    console.error(`[encode-v4] 帧数不足（${count}），请先运行 record-promo-v4.mjs`);
    process.exit(1);
  }
  console.log(`[encode-v4] 编码 ${count} 帧 → ${path.relative(ROOT, OUT_SILENT)}`);
  const args = [
    '-y',
    '-framerate', '30',
    '-i', path.join(FRAMES, 'f_%06d.jpg'),
    '-vf', 'scale=1920:1080:flags=lanczos,format=yuv420p',
    '-c:v', 'libx264',
    '-preset', 'medium',
    '-crf', '17',
    '-pix_fmt', 'yuv420p',
    '-color_range', 'tv',
    '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709',
    '-r', '30',
    '-movflags', '+faststart',
    '-an',
    OUT_SILENT,
  ];
  const res = spawnSync(FFMPEG, args, { stdio: 'inherit' });
  if (res.status !== 0) {
    console.error(`[encode-v4] 视频编码失败（code=${res.status}）`);
    process.exit(res.status || 1);
  }
  console.log(`[encode-v4] 视频完成：${(fs.statSync(OUT_SILENT).size / 1024 / 1024).toFixed(1)} MB`);
}

if (!fs.existsSync(MIX) || !fs.existsSync(SRT)) {
  console.error('[encode-v4] 缺少 mix.wav 或 srt，请先运行 build-promo-v4-audio.mjs');
  process.exit(1);
}
console.log('[encode-v4] 封装音频与软字幕…');
const muxArgs = [
  '-y',
  '-i', OUT_SILENT,
  '-i', MIX,
  '-i', SRT,
  '-map', '0:v', '-map', '1:a', '-map', '2:s?',
  '-c:v', 'copy',
  '-af', 'loudnorm=I=-15:TP=-1.3:LRA=8',
  '-c:a', 'aac', '-b:a', '192k', '-ar', '48000', '-ac', '2',
  '-c:s', 'mov_text',
  '-metadata:s:s:0', 'language=chi',
  '-metadata:s:s:0', 'title=中文字幕',
  '-movflags', '+faststart',
  OUT_FINAL,
];
const mres = spawnSync(FFMPEG, muxArgs, { stdio: 'inherit' });
if (mres.status !== 0) {
  console.error(`[encode-v4] 封装失败（code=${mres.status}）`);
  process.exit(mres.status || 1);
}
console.log(`[encode-v4] 成片：${path.relative(ROOT, OUT_FINAL)}（${(fs.statSync(OUT_FINAL).size / 1024 / 1024).toFixed(1)} MB）`);
const probe = spawnSync(FFPROBE, [
  '-v', 'error',
  '-show_entries', 'format=duration,size,bit_rate',
  '-show_entries', 'stream=index,codec_type,codec_name,width,height,r_frame_rate,channels,sample_rate:stream_tags=language,title',
  '-of', 'default=noprint_wrappers=1',
  OUT_FINAL,
], { encoding: 'utf8' });
if (probe.stdout) console.log(probe.stdout.trim());

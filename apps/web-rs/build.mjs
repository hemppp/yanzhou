#!/usr/bin/env node
// Rust/WASM 前端构建：cargo → wasm-bindgen → 静态资源。
//
// 用法（先 source C:/Users/1/.poc-tools/rust-env.sh）：
//   node apps/web-rs/build.mjs
//
// 产物：apps/web-rs/dist（由 Rust server 的 WEB_DIST_PATH 托管）。
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const here = import.meta.dirname;
const repoRoot = path.resolve(here, '..', '..');
const dist = path.join(here, 'dist');
// 默认生产态（minify、无 inline sourcemap）；需要可读堆栈时显式
// NODE_ENV=development。这样 `node apps/web-rs/build.mjs` 产出的 dist
// 可以直接用于体积验收/发布，避免误把 5 MB 开发包带上线。
const production = process.env.NODE_ENV !== 'development';
const isWin = process.platform === 'win32';
const wasmPath = path.join(
  here,
  'target',
  'wasm32-unknown-unknown',
  'release',
  'novel_web_rs.wasm',
);

function run(cmd, args, options = {}) {
  console.log(`[web-rs] ${cmd} ${args.join(' ')}`);
  execFileSync(cmd, args, { stdio: 'inherit', cwd: here, ...options });
}

// 1. 编译 WASM
run('cargo', ['build', '--target', 'wasm32-unknown-unknown', '--release']);

// 2. wasm-bindgen 生成 JS 胶水
fs.rmSync(dist, { recursive: true, force: true });
fs.mkdirSync(path.join(dist, 'pkg'), { recursive: true });
// name / producers 两个自定义段只服务调试与遥测：name 段一项就占 16.7 MB
//（24.8 MB → 7.3 MB）。产物不带这些段不影响运行，任何打包链路都该去掉。
run('wasm-bindgen', [
  '--target', 'web',
  '--out-dir',
  path.join(dist, 'pkg'),
  '--no-typescript',
  '--remove-name-section',
  '--remove-producers-section',
  wasmPath,
]);

// 3. JS 引擎（TipTap / dockview 桥接）
run(process.execPath, [path.join(here, 'build-engine.mjs')], {
  env: { ...process.env, NODE_ENV: production ? 'production' : 'development' },
});

// 4. 静态资源
fs.copyFileSync(path.join(here, 'index.html'), path.join(dist, 'index.html'));

// 旧构建的 CSS 文件名带内容哈希：按前缀匹配，避免每次重建 apps/web 都要手改这里。
const assets = [
  ['index-', 'app.css'],
  ['vendor-react-', 'vendor.css'],
  ['LandingPage-', 'landing.css'],
  ['ProjectLayout-', 'project.css'],
];
const oldAssets = path.join(repoRoot, 'apps', 'web', 'dist', 'assets');
fs.mkdirSync(path.join(dist, 'assets'), { recursive: true });
const oldFiles = fs.existsSync(oldAssets) ? fs.readdirSync(oldAssets) : [];
for (const [prefix, to] of assets) {
  const from = oldFiles.find((name) => name.startsWith(prefix) && name.endsWith('.css'));
  if (!from) {
    console.warn(`[web-rs] 缺少旧构建样式 ${prefix}*.css（先构建 apps/web），跳过 ${to}`);
    continue;
  }
  fs.copyFileSync(path.join(oldAssets, from), path.join(dist, 'assets', to));
}

// favicon / fonts（如果旧产物存在）
for (const name of ['favicon.svg']) {
  const src = path.join(repoRoot, 'apps', 'web', 'dist', name);
  if (fs.existsSync(src)) fs.copyFileSync(src, path.join(dist, name));
}
const fontsSrc = path.join(repoRoot, 'apps', 'web', 'dist', 'fonts');
if (fs.existsSync(fontsSrc)) {
  fs.cpSync(fontsSrc, path.join(dist, 'fonts'), { recursive: true });
}
// web-rs 自有字体（毛笔标题字体等）：后复制，可覆盖同名旧产物。
const ownFonts = path.join(here, 'fonts');
if (fs.existsSync(ownFonts)) {
  fs.cpSync(ownFonts, path.join(dist, 'fonts'), { recursive: true });
}
fs.copyFileSync(path.join(here, 'styles', 'web-rs.css'), path.join(dist, 'assets', 'web-rs.css'));

// 5. Tailwind：按 web-rs 的 Rust 模板重新生成工具类。
//    旧 app.css 只包含 React 源码用过的 class；Rust 模板里的新组合（如 z-[9998]）
//    必须从 web-rs 自己的 content 重新扫描，否则会出现「有结构无样式」。
try {
  const tailwind = path.join(repoRoot, 'node_modules', '.bin', isWin ? 'tailwindcss.cmd' : 'tailwindcss');
  run(tailwind, [
    '-c', path.join(here, 'tailwind.config.js'),
    '-i', path.join(here, 'styles', 'tailwind-entry.css'),
    '-o', path.join(dist, 'assets', 'web-rs-tailwind.css'),
    '--minify',
  ], { cwd: repoRoot, shell: isWin });
} catch (error) {
  console.warn('[web-rs] Tailwind 生成失败（继续使用旧 app.css）:', error.message);
}

const wasmBytes = fs.statSync(path.join(dist, 'pkg', 'novel_web_rs_bg.wasm')).size;
const engineBytes = fs.statSync(path.join(dist, 'assets', 'nm-engine.js')).size;
const distBytes = fs
  .readdirSync(dist, { recursive: true })
  .map((name) => path.join(dist, name.toString()))
  .filter((file) => fs.statSync(file).isFile())
  .reduce((sum, file) => sum + fs.statSync(file).size, 0);
console.log(
  `[web-rs] 体积：wasm ${(wasmBytes / 1024).toFixed(1)} KiB · ` +
    `engine ${(engineBytes / 1024).toFixed(1)} KiB · dist ${(distBytes / 1024).toFixed(1)} KiB ` +
    `(${production ? 'production' : 'development'})`,
);
console.log('[web-rs] 构建完成 →', dist);

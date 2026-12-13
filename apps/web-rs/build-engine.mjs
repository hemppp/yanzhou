#!/usr/bin/env node
// 正文编辑器 JS 引擎构建（esbuild）。
//
// 用法：
//   node apps/web-rs/build-engine.mjs
//   NODE_ENV=production node apps/web-rs/build-engine.mjs
//
// 产物：
//   apps/web-rs/dist/assets/nm-engine.js      IIFE，加载即挂 window.__nmEngine
//   apps/web-rs/dist/assets/nm-engine.meta.json
//
// 依赖解析：entry 位于 apps/web-rs/js，esbuild 会向上找到仓库根 node_modules
//（已安装 @tiptap/*@2.27.2）。产物由 apps/server-rs 的 ServeDir（WEB_DIST_PATH）
// 直接托管为 /assets/nm-engine.js。
import * as esbuild from 'esbuild';
import fs from 'node:fs';
import path from 'node:path';

const here = import.meta.dirname;
const outDir = path.join(here, 'dist', 'assets');
const outfile = path.join(outDir, 'nm-engine.js');
const production = process.env.NODE_ENV === 'production';

fs.mkdirSync(outDir, { recursive: true });

const result = await esbuild.build({
  entryPoints: [path.join(here, 'js', 'editor.ts')],
  bundle: true,
  // IIFE + 内部显式挂 window.__nmEngine：无需 import map，也不要求 index.html 改 type=module。
  format: 'iife',
  platform: 'browser',
  target: ['es2020'],
  outfile,
  metafile: true,
  minify: production,
  sourcemap: production ? false : 'inline',
  legalComments: 'none',
  define: {
    'process.env.NODE_ENV': JSON.stringify(production ? 'production' : 'development'),
  },
  loader: { '.css': 'css' },
  // dockview 的样式随引擎一起出包（IIFE 下 esbuild 会注入 <style>），
  // 这样 dist 不需要单独维护一份 dockview.css。
  logLevel: 'info',
});

fs.writeFileSync(
  path.join(outDir, 'nm-engine.meta.json'),
  JSON.stringify(result.metafile, null, 2),
);

const bytes = fs.statSync(outfile).size;
console.log(
  `[web-rs] nm-engine.js → ${outfile} (${(bytes / 1024).toFixed(1)} KiB, ` +
    `${production ? 'production' : 'development'})`,
);

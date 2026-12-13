#!/usr/bin/env node
/**
 * Rust 引擎的 Bun 插件宿主（sidecar）载荷生成器。
 *
 * 背景
 * ----
 * `NOVELMUSE_SERVER_ENGINE=rust` 时，Rust server 会把 `/api/plugins/*` 反向代理到
 * 一个由 Bun 启动的 sidecar 进程（入口 `apps/server-rs/sidecar/plugin-host.ts`）。
 * 该 sidecar 复用 `apps/server/src/plugin/*`、`packages/db` 等 TypeScript 源码，
 * 因此安装包必须自带这些源码与运行期依赖，并把入口路径告诉 Rust。
 *
 * 产物
 * ----
 * 本脚本把「仓库形状」的运行时镜像写到 `payload/server-rs/plugin-host/`：
 *
 *     plugin-host/
 *       apps/server-rs/sidecar/plugin-host.ts   ← sidecar 入口（原样复制）
 *       apps/server/{src,package.json,tsconfig.json}
 *       packages/{core,db,shared}/**             ← 含 db/drizzle 迁移
 *       node_modules/@novel/{core,db,shared}     ← 工作区包实体副本（解引用 junction）
 *       node_modules/@novel-plugins/worldbuilding← builtin.ts 的动态 import 目标
 *       node_modules/<第三方依赖闭包>             ← 从仓库根 node_modules 计算，非整目录拷贝
 *       node_modules/{hono,@deepseek-ai/*,drizzle-orm,sql.js,...}
 *       pnpm-workspace.yaml                      ← env.ts / db 通过它定位「仓库根」
 *       package.json / tsconfig.json             ← 最小配置（Bun 原生跑 TS，无需 tsc）
 *
 * 为什么保留仓库形状：`plugin-host.ts` 使用 `../../server/src/...`、
 * `../../../packages/db/...` 等相对导入，改写导入会与 `apps/server-rs/**`
 * 产生漂移（该目录由另一批次维护）。镜像目录树可以让原文件零改动运行。
 *
 * Bun 策略
 * -------
 * Electron 安装包不保证目标机有 Bun。本脚本支持把构建机上的 Bun 一起投递：
 *   1. `--bun <path>` / `NOVELMUSE_BUN_BIN` / `BUN_BIN` 显式指定；
 *   2. `node_modules/.bin/bun`；
 *   3. PATH 中的 `bun`；
 *   4. `~/.bun/bin/bun[.exe]`。
 * 找到后复制到 `payload/server-rs/bun/bun[.exe]`，桌面端 rust 分支会把它注入为
 * `BUN_BIN`。找不到时不失败（Rust 核心业务不受影响，插件路由降级 503），
 * 只 WARN 并提示两种兜底：安装 Bun 后设置 `BUN_BIN` / `NOVELMUSE_BUN_BIN`。
 * `--no-bun` 可显式跳过复制（CI 或想用系统 Bun 时）。
 *
 * 许可/体积（详见 apps/desktop/README.md）：
 *   Bun 以 MIT 许可分发；Windows x64 单文件约 110 MB（1.4.5 实测 115,378,776 B）。
 *   本仓库不提交 Bun 二进制；`apps/desktop/payload/` 已在 .gitignore 中。
 *
 * 用法
 * ----
 *   node apps/desktop/scripts/build-plugin-host-payload.mjs
 *   node apps/desktop/scripts/build-plugin-host-payload.mjs --out D:/tmp/rust-payload
 *   NOVELMUSE_BUN_BIN=C:/tools/bun.exe node apps/desktop/scripts/build-plugin-host-payload.mjs
 *
 * 注意顺序：`build-server-payload.mjs` 会清空整个 payload/，本脚本必须在其后运行
 * （package.json 的 `rust:payload` / `dist:rust*` 已按此顺序编排）。
 */

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DESKTOP = path.resolve(__dirname, '..');
const REPO = path.resolve(DESKTOP, '..', '..');
const ROOT_NM = path.join(REPO, 'node_modules');

const log = (...a) => console.log('[plugin-host]', ...a);
const warn = (...a) => console.warn('[plugin-host] WARN', ...a);

// ---------------------------------------------------------------- 参数

function parseArgs(argv) {
  const opts = { outDir: null, bunPath: null, copyBun: true };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--out') {
      opts.outDir = argv[i + 1] ?? null;
      i += 1;
    } else if (arg.startsWith('--out=')) {
      opts.outDir = arg.slice('--out='.length);
    } else if (arg === '--bun') {
      opts.bunPath = argv[i + 1] ?? null;
      i += 1;
    } else if (arg.startsWith('--bun=')) {
      opts.bunPath = arg.slice('--bun='.length);
    } else if (arg === '--no-bun') {
      opts.copyBun = false;
    } else if (arg === '--help' || arg === '-h') {
      console.log(
        '用法：node apps/desktop/scripts/build-plugin-host-payload.mjs ' +
          '[--out <server-rs 根目录>] [--bun <bun 可执行文件>|--no-bun]',
      );
      process.exit(0);
    } else {
      warn(`忽略未知参数：${arg}`);
    }
  }
  return opts;
}

const args = parseArgs(process.argv.slice(2));
const OUT_ROOT = path.resolve(
  args.outDir || process.env.NOVELMUSE_PLUGIN_HOST_PAYLOAD_DIR || path.join(DESKTOP, 'payload', 'server-rs'),
);
const HOST_DIR = path.join(OUT_ROOT, 'plugin-host');
const BUN_DIR = path.join(OUT_ROOT, 'bun');
const BUN_NAME = process.platform === 'win32' ? 'bun.exe' : 'bun';

// ---------------------------------------------------------------- 裁剪口径

/**
 * Web-only 依赖 —— 不进 sidecar 载荷。
 *
 * 与 `build-server-payload.mjs` 的 WEB_ONLY 同源。插件包（worldbuilding 等）的
 * package.json 同时声明 web 面依赖，但 sidecar 只加载 server 面（`plugin-host.ts`
 * 只 import `src/server`），web 依赖由 vite 构建期收集，运行期从不读。
 */
const WEB_ONLY = new Set([
  'react',
  'react-dom',
  'react-is',
  'scheduler',
  'use-sync-external-store',
  'lucide-react',
  'three',
  '@xyflow/react',
  '@xyflow/system',
  'classcat',
  'leaflet',
  'd3-force',
  'd3-force-3d',
  'd3-dispatch',
  'd3-quadtree',
  'd3-timer',
  '@tiptap/core',
  '@tiptap/pm',
  '@tiptap/react',
  '@tiptap/starter-kit',
  '@tiptap/extension-character-count',
  '@tiptap/extension-highlight',
  '@tiptap/extension-placeholder',
  '@tiptap/extension-underline',
  '@remirror/core-constants',
  'prosemirror-model',
  'prosemirror-state',
  'prosemirror-transform',
  'prosemirror-view',
  'prosemirror-tables',
  'prosemirror-commands',
  'prosemirror-keymap',
  'prosemirror-schema-list',
  'prosemirror-schema-basic',
  'prosemirror-dropcursor',
  'prosemirror-gapcursor',
  'prosemirror-history',
  'prosemirror-inputrules',
  'prosemirror-collab',
  'markdown-it',
  'linkify-it',
  'mdurl',
  'uc.micro',
  'punycode.js',
  'argparse',
  'entities',
  'date-fns',
  'dompurify',
  'html-to-image',
  'tippy.js',
  '@popperjs/core',
  'zustand',
  'nanoid',
]);

/**
 * Bun 运行时不可用 / 不应投递的原生依赖。
 *
 * `better-sqlite3` 是 Node 专属：packages/db/src/native-engine.ts 在 Bun 下走
 * 内置 `bun:sqlite`，不会 import 它。排除后连同其 bindings / prebuild 依赖一起
 * 不展开，避免把 Electron ABI 的 .node 塞进 Bun 载荷。
 */
const EXCLUDE_FROM_SIDECAR = new Set(['better-sqlite3']);

// ---------------------------------------------------------------- 工具

function rmrf(p) {
  fs.rmSync(p, { recursive: true, force: true });
}

function exists(p) {
  return fs.existsSync(p);
}

function readJson(p) {
  return JSON.parse(fs.readFileSync(p, 'utf8'));
}

function copyDir(src, dest, filter) {
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.cpSync(src, dest, {
    recursive: true,
    dereference: true,
    force: true,
    errorOnExist: false,
    filter: filter ? (s) => filter(s) : undefined,
  });
}

/** 第三方包内非运行期文件：跳过。workspace 源码包不应用此过滤。 */
function stripFromThirdParty(src) {
  const base = path.basename(src);
  if (base.endsWith('.map') || base.endsWith('.d.ts')) return false;
  if (base.endsWith('.md') || base.endsWith('.markdown')) return false;
  if (base.endsWith('.txt') || base.endsWith('.flow')) return false;
  if (/^(LICENSE|LICENCE|CHANGELOG|CHANGES|AUTHORS|NOTICE)/i.test(base)) return false;
  if (base === '.github' || base === '.vscode' || base === '__tests__' || base === '.circleci') return false;
  if (base === '.nycrc' || base === '.editorconfig' || base === '.eslintrc' || base === '.eslintrc.json') return false;
  return true;
}

function stripNodeModules(src) {
  return !src.includes(`${path.sep}node_modules`);
}

function resolvePkgDir(name) {
  const p = path.join(ROOT_NM, name);
  return exists(path.join(p, 'package.json')) ? p : null;
}

/** 目录体积统计。 */
function statDir(dir) {
  let bytes = 0;
  let files = 0;
  if (!exists(dir)) return { bytes, files };
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const fp = path.join(d, e.name);
      if (e.isDirectory()) walk(fp);
      else if (e.isFile()) {
        bytes += fs.statSync(fp).size;
        files += 1;
      }
    }
  };
  walk(dir);
  return { bytes, files };
}

function human(bytes) {
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

// ---------------------------------------------------------------- 依赖闭包

/**
 * 根依赖：sidecar 运行期直接 / 间接用到的包。
 * 只读 package.json 的 dependencies / optionalDependencies，workspace:* 跳过
 * （工作区包由 packages/ 与 node_modules/@novel 实体副本单独投递）。
 */
function collectRootDeps() {
  const roots = new Set();
  const addFrom = (pkgJsonPath) => {
    if (!exists(pkgJsonPath)) return;
    const j = readJson(pkgJsonPath);
    for (const field of ['dependencies', 'optionalDependencies']) {
      for (const [name, range] of Object.entries(j[field] ?? {})) {
        if (typeof range === 'string' && range.startsWith('workspace:')) continue;
        roots.add(name);
      }
    }
  };

  addFrom(path.join(REPO, 'apps', 'server', 'package.json'));
  for (const p of ['core', 'db', 'shared']) {
    addFrom(path.join(REPO, 'packages', p, 'package.json'));
  }
  // builtin.ts 的 `import('@novel-plugins/worldbuilding')` 目标（只取 server 面依赖）
  addFrom(path.join(REPO, 'apps', 'plugins', 'manual', 'worldbuilding', 'package.json'));

  return roots;
}

function expandClosure(roots, deny) {
  const closure = new Map(); // name -> dir | null
  const queue = [...roots];
  const missing = new Set();
  const denied = new Set();

  while (queue.length) {
    const name = queue.shift();
    if (closure.has(name)) continue;
    if (deny.has(name) || name.startsWith('@types/')) {
      closure.set(name, null);
      denied.add(name);
      continue;
    }
    const dir = resolvePkgDir(name);
    if (!dir) {
      missing.add(name);
      closure.set(name, null);
      continue;
    }
    closure.set(name, dir);
    const j = readJson(path.join(dir, 'package.json'));
    for (const field of ['dependencies', 'optionalDependencies']) {
      for (const [dep, range] of Object.entries(j[field] ?? {})) {
        if (typeof range === 'string' && range.startsWith('workspace:')) continue;
        if (!closure.has(dep)) queue.push(dep);
      }
    }
  }
  return { closure, missing, denied };
}

/** 安全闸：保留包不得硬依赖被剔除的 web-only 包。 */
function assertNoRetainedDependsOnWebOnly(closure, deny) {
  const violations = [];
  for (const [name, dir] of closure) {
    if (!dir || deny.has(name)) continue;
    const j = readJson(path.join(dir, 'package.json'));
    for (const field of ['dependencies', 'optionalDependencies']) {
      for (const dep of Object.keys(j[field] ?? {})) {
        if (deny.has(dep)) violations.push(`${name} --${field}--> ${dep}`);
      }
    }
  }
  if (violations.length) {
    throw new Error('web-only 剔除名单不安全，以下保留包仍硬依赖被剔除项：\n  ' + violations.join('\n  '));
  }
}

// ---------------------------------------------------------------- Bun

function isRunnableFile(p) {
  if (!exists(p)) return false;
  const lower = p.toLowerCase();
  if (lower.endsWith('.cmd') || lower.endsWith('.ps1') || lower.endsWith('.bat')) return false;
  try {
    return fs.statSync(p).isFile();
  } catch {
    return false;
  }
}

function findOnPath(command) {
  const finder = process.platform === 'win32' ? 'where' : 'which';
  try {
    const out = execFileSync(finder, [command], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      windowsHide: true,
    });
    for (const line of out.split(/\r?\n/)) {
      const candidate = line.trim();
      if (candidate && isRunnableFile(candidate)) return candidate;
    }
  } catch {
    /* 未找到 */
  }
  return null;
}

function resolveBun() {
  const explicit = args.bunPath || process.env.NOVELMUSE_BUN_BIN || process.env.BUN_BIN;
  if (typeof explicit === 'string' && explicit.trim()) {
    const p = path.resolve(explicit.trim());
    if (isRunnableFile(p)) return { path: p, source: '显式指定' };
    warn(`指定的 Bun 不存在或不是可执行文件：${p}`);
  }

  const localCandidates = [
    path.join(ROOT_NM, '.bin', BUN_NAME),
    path.join(ROOT_NM, '.bin', 'bun'),
  ];
  for (const p of localCandidates) {
    if (isRunnableFile(p)) return { path: p, source: 'node_modules/.bin' };
  }

  const onPath = findOnPath('bun');
  if (onPath !== null) return { path: onPath, source: 'PATH' };

  const home = os.homedir();
  const homeCandidates = [
    path.join(home, '.bun', 'bin', BUN_NAME),
    path.join(home, '.bun', 'bin', 'bun'),
  ];
  for (const p of homeCandidates) {
    if (isRunnableFile(p)) return { path: p, source: '~/.bun/bin' };
  }

  return null;
}

function bunVersion(p) {
  try {
    return execFileSync(p, ['--version'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      windowsHide: true,
    }).trim();
  } catch {
    return 'unknown';
  }
}

function provisionBun() {
  rmrf(BUN_DIR);
  if (!args.copyBun) {
    log('已指定 --no-bun：不随包投递 Bun（运行环境需提供 BUN_BIN / NOVELMUSE_BUN_BIN 或 PATH 中的 bun）。');
    return null;
  }

  const found = resolveBun();
  if (found === null) {
    warn(
      '未找到 Bun，未随包投递 BUN_BIN。\n' +
        '  Rust 核心业务不受影响，但 /api/plugins/* 会降级为 503。\n' +
        '  三种兜底：\n' +
        '    1) 构建时设置 NOVELMUSE_BUN_BIN=<bun 可执行文件绝对路径> 后重新运行本脚本；\n' +
        '    2) 目标机安装 Bun 并设置 BUN_BIN=<绝对路径>；\n' +
        '    3) 把 bun 放进 PATH。\n' +
        '  详见 apps/desktop/README.md「插件 sidecar 载荷」。',
    );
    return null;
  }

  fs.mkdirSync(BUN_DIR, { recursive: true });
  const dest = path.join(BUN_DIR, BUN_NAME);
  fs.copyFileSync(found.path, dest);
  if (process.platform !== 'win32') fs.chmodSync(dest, 0o755);

  const version = bunVersion(dest);
  fs.writeFileSync(
    path.join(BUN_DIR, 'bun-version.txt'),
    `bun ${version}\nsource: ${found.source}\nplatform: ${process.platform}-${process.arch}\n`,
    'utf8',
  );
  fs.writeFileSync(
    path.join(BUN_DIR, 'BUN-LICENSE.txt'),
    'Bun is licensed under the MIT License.\n' +
      'License: https://github.com/oven-sh/bun/blob/main/LICENSE.md\n' +
      `Bundled version: ${version}\n`,
    'utf8',
  );

  const bytes = fs.statSync(dest).size;
  log(`已投递 Bun：${found.path}（来源=${found.source}，版本=${version}，大小=${bytes} B / ${human(bytes)}）`);
  return { version, bytes };
}

// ---------------------------------------------------------------- main

function main() {
  if (!exists(path.join(REPO, 'pnpm-workspace.yaml'))) {
    throw new Error('仓库根缺少 pnpm-workspace.yaml');
  }
  const entrySrc = path.join(REPO, 'apps', 'server-rs', 'sidecar', 'plugin-host.ts');
  if (!exists(entrySrc)) throw new Error(`sidecar 入口缺失：${entrySrc}`);

  log(`输出目录：${OUT_ROOT}`);
  rmrf(HOST_DIR);
  fs.mkdirSync(HOST_DIR, { recursive: true });

  // ---- 1) sidecar 入口（复制后只做一处模块身份修正）----
  const entryDest = path.join(HOST_DIR, 'apps', 'server-rs', 'sidecar', 'plugin-host.ts');
  fs.mkdirSync(path.dirname(entryDest), { recursive: true });
  fs.copyFileSync(entrySrc, entryDest);

  // ★ 模块身份修正：原入口用相对路径 `../../../packages/db/src/index.ts` 引入
  //   initDatabase/closeDatabase，而 apps/server/src/** 用裸说明符 `@novel/db`。
  //   开发态两者经 pnpm junction 指向同一实体文件；载荷里 `packages/db` 与
  //   `node_modules/@novel/db` 是两份物理副本，加载后会是两个独立模块实例 ——
  //   sidecar 在 A 实例上 initDatabase，业务代码却从 B 实例 getDb()，结果
  //   /api/health 报 database: unavailable。改为统一走 `@novel/db`（单实例），
  //   语义等价；源文件 apps/server-rs/** 不动。
  const RELATIVE_DB_IMPORT = "from '../../../packages/db/src/index.ts'";
  const entryText = fs.readFileSync(entryDest, 'utf8');
  if (!entryText.includes(RELATIVE_DB_IMPORT)) {
    throw new Error(
      `sidecar 入口的相对 db 导入与预期不符，拒绝生成可能产生双模块实例的载荷：` +
        `未找到 ${RELATIVE_DB_IMPORT}`,
    );
  }
  fs.writeFileSync(entryDest, entryText.replace(RELATIVE_DB_IMPORT, "from '@novel/db'"), 'utf8');
  log('apps/server-rs/sidecar/plugin-host.ts → plugin-host/apps/server-rs/sidecar/plugin-host.ts（db 导入统一为 @novel/db）');

  // ---- 2) apps/server/src + 包边界 ----
  const serverSrc = path.join(REPO, 'apps', 'server', 'src');
  copyDir(serverSrc, path.join(HOST_DIR, 'apps', 'server', 'src'));
  for (const name of ['package.json', 'tsconfig.json']) {
    const p = path.join(REPO, 'apps', 'server', name);
    if (exists(p)) fs.copyFileSync(p, path.join(HOST_DIR, 'apps', 'server', name));
  }
  log('apps/server/{src,package.json,tsconfig.json} → plugin-host/apps/server/');

  // ---- 3) packages/{core,db,shared} + node_modules/@novel 实体副本 ----
  const destNm = path.join(HOST_DIR, 'node_modules');
  fs.mkdirSync(path.join(destNm, '@novel'), { recursive: true });
  for (const p of ['core', 'db', 'shared']) {
    const from = path.join(REPO, 'packages', p);
    if (!exists(path.join(from, 'package.json'))) throw new Error(`packages/${p} 缺失`);
    copyDir(from, path.join(HOST_DIR, 'packages', p), stripNodeModules);
    copyDir(from, path.join(destNm, '@novel', p), stripNodeModules);
    log(`packages/${p} → plugin-host/packages/${p} + node_modules/@novel/${p}`);
  }
  const drizzle = path.join(HOST_DIR, 'packages', 'db', 'drizzle');
  if (!exists(drizzle)) throw new Error('packages/db/drizzle 未投递成功');

  // ---- 4) builtin 插件实体：@novel-plugins/worldbuilding ----
  const wbSrc = path.join(REPO, 'apps', 'plugins', 'manual', 'worldbuilding');
  if (!exists(path.join(wbSrc, 'package.json'))) throw new Error('worldbuilding 插件源缺失');
  copyDir(
    wbSrc,
    path.join(destNm, '@novel-plugins', 'worldbuilding'),
    (s) => !s.includes(`${path.sep}node_modules`),
  );
  log('apps/plugins/manual/worldbuilding → plugin-host/node_modules/@novel-plugins/worldbuilding');

  // ---- 5) 第三方依赖闭包 ----
  const roots = collectRootDeps();
  const deny = new Set([...WEB_ONLY, ...EXCLUDE_FROM_SIDECAR]);
  const { closure, missing, denied } = expandClosure(roots, deny);
  assertNoRetainedDependsOnWebOnly(closure, deny);
  if (denied.size) log(`剔除 ${denied.size} 个包（web-only/@types/原生不适用）：${[...denied].sort().join(', ')}`);

  const copied = [];
  for (const [name, dir] of closure) {
    if (!dir) continue;
    copyDir(dir, path.join(destNm, name), stripFromThirdParty);
    copied.push(name);
  }
  const unresolved = [...missing].filter((m) => !deny.has(m));
  if (unresolved.length) {
    warn(`未在根 node_modules 解析到的依赖（${unresolved.length}）：${unresolved.sort().join(', ')}`);
  }

  // ---- 6) 必需配置 / 仓库根标记 ----
  fs.copyFileSync(path.join(REPO, 'pnpm-workspace.yaml'), path.join(HOST_DIR, 'pnpm-workspace.yaml'));
  fs.writeFileSync(
    path.join(HOST_DIR, 'package.json'),
    `${JSON.stringify(
      {
        name: 'novel-plugin-host-runtime',
        private: true,
        type: 'module',
        description: '砚舟 Rust 引擎的 Bun 插件宿主运行时（由 scripts/build-plugin-host-payload.mjs 生成）',
      },
      null,
      2,
    )}\n`,
    'utf8',
  );
  fs.writeFileSync(
    path.join(HOST_DIR, 'tsconfig.json'),
    `${JSON.stringify(
      {
        compilerOptions: {
          target: 'ES2022',
          module: 'ESNext',
          moduleResolution: 'bundler',
          strict: true,
          noEmit: true,
          esModuleInterop: true,
          skipLibCheck: true,
          resolveJsonModule: true,
          types: ['node'],
        },
        include: ['apps/server-rs/sidecar/**/*.ts', 'apps/server/src/**/*.ts', 'packages/**/*.ts'],
      },
      null,
      2,
    )}\n`,
    'utf8',
  );
  log('pnpm-workspace.yaml + package.json + tsconfig.json 已就位');

  // ---- 7) Bun 随包投递（可选）----
  const bun = provisionBun();

  // ---- 8) 自检 ----
  const checks = [
    ['sidecar 入口', path.join(HOST_DIR, 'apps', 'server-rs', 'sidecar', 'plugin-host.ts')],
    ['server env', path.join(HOST_DIR, 'apps', 'server', 'src', 'env.ts')],
    ['plugin host', path.join(HOST_DIR, 'apps', 'server', 'src', 'plugin', 'host.ts')],
    ['@novel/core 实体', path.join(destNm, '@novel', 'core', 'src', 'index.ts')],
    ['@novel/db 实体', path.join(destNm, '@novel', 'db', 'src', 'index.ts')],
    ['@novel/shared 实体', path.join(destNm, '@novel', 'shared', 'package.json')],
    ['drizzle 迁移', path.join(drizzle, '0000_common_lester.sql')],
    ['worldbuilding 实体', path.join(destNm, '@novel-plugins', 'worldbuilding', 'src', 'server', 'index.ts')],
    ['hono', path.join(destNm, 'hono', 'package.json')],
    ['@deepseek-ai/cordis', path.join(destNm, '@deepseek-ai', 'cordis', 'package.json')],
    ['drizzle-orm', path.join(destNm, 'drizzle-orm', 'package.json')],
    ['sql.js wasm', path.join(destNm, 'sql.js', 'dist', 'sql-wasm.wasm')],
    ['pnpm-workspace.yaml', path.join(HOST_DIR, 'pnpm-workspace.yaml')],
  ];
  const failed = [];
  for (const [label, p] of checks) {
    const ok = exists(p);
    log(`自检 ${ok ? '✔' : '✘'} ${label}: ${path.relative(OUT_ROOT, p)}`);
    if (!ok) failed.push(label);
  }
  if (failed.length) throw new Error('sidecar 载荷自检失败: ' + failed.join(', '));

  // ---- 9) 体积统计 ----
  const hostStat = statDir(HOST_DIR);
  const bunStat = statDir(BUN_DIR);
  const totalBytes = hostStat.bytes + bunStat.bytes;
  log('---------------------------------------------');
  log(`第三方闭包投递包数: ${copied.length}`);
  log(`plugin-host：${human(hostStat.bytes)}（${hostStat.bytes} B）/ ${hostStat.files} 文件`);
  log(
    bun
      ? `bun：${human(bunStat.bytes)}（${bunStat.bytes} B）/ ${bunStat.files} 文件（版本 ${bun.version}）`
      : 'bun：未随包投递（运行环境需提供 BUN_BIN / NOVELMUSE_BUN_BIN 或 PATH 中的 bun）',
  );
  log(`server-rs 载荷合计：${human(totalBytes)}（${totalBytes} B）`);
  log('OK');
}

main();

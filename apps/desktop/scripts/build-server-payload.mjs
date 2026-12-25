#!/usr/bin/env node
/**
 * ADR-0008 D4.2 冻结的 server 负载生成器（Mode B：tsx + 真实 TS 文件）。
 *
 * 用法（在仓库根执行）：
 *     node apps/desktop/scripts/build-server-payload.mjs
 *
 * 产出（确定性、幂等）：
 *     apps/desktop/payload/app-server/             → extraResources → resources/app-server/
 *     apps/desktop/payload/seed-plugins/{auto,manual,shared}/  → extraResources → resources/seed-plugins/
 *     apps/desktop/payload/app-server/build-stamp.json         → 载荷指纹（ADR D7.5）
 *
 * 负载内容（D4.2 冻结清单，2026-10-06 方案 A 修订后）：
 *   app-server/apps/server/src/**                  server 全部 TS 源码
 *   app-server/packages/{core,db,shared}/**        workspace 包 src + package.json（+ db 的 drizzle/）
 *   app-server/packages/db/drizzle/**              迁移 SQL 与 meta
 *   app-server/node_modules/@novel/{core,db,shared} 实体副本（解引用 junction，排除其 node_modules）
 *   app-server/node_modules/@novel-plugins/worldbuilding  实体副本（builtin.ts:55-65 的动态 import 目标）
 *   app-server/node_modules/<第三方闭包>           运行期依赖闭包（确定性闭包计算，非整目录拷贝）
 *   app-server/node_modules/tsx                     Mode B 的 TS 加载器
 *   app-server/pnpm-workspace.yaml                  仓库根同名文件逐字副本（4 处路径解析依赖该标记）
 *   seed-plugins/{auto,manual,shared}/**            6 个磁盘插件（不含 node_modules；
 *                                                   番茄藏书已迁入 Rust 内置模块）
 *
 * 明确排除（D4.2，2026-10-06 方案 A 修订）：
 *   - apps/plugins/**\/node_modules/**
 *   - workspace 包自带的 node_modules（`stripNodeModules`）——它们只是 pnpm 的
 *     依赖链接，`dereference:true` 会把 web 依赖实体拖进负载
 *   - web-only 依赖整包（`WEB_ONLY`）——插件 web 面由 vite 构建期收集，server 运行期不读
 *   - 第三方包内的 .map / .d.ts / .md / LICENSE / 测试目录（`stripFromThirdParty`）
 *   - better-sqlite3 实体（由主进程在运行期建 junction 指向 resources/app.asar.unpacked，
 *     见 D8.2；此处只保留其在 package.json 里的声明，不投递可能 ABI 错误的副本）
 */

import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(__dirname, '..', '..', '..');           // 仓库根
const DESKTOP = path.resolve(REPO, 'apps', 'desktop');
const PAYLOAD = path.join(DESKTOP, 'payload');
const APP_SERVER = path.join(PAYLOAD, 'app-server');
const SEED = path.join(PAYLOAD, 'seed-plugins');
const ROOT_NM = path.join(REPO, 'node_modules');

const log = (...a) => console.log('[payload]', ...a);

// ---------------------------------------------------------------- 裁剪口径
// D4.2 修订（2026-10-06，方案 A：启动图 + 裁剪负载）。
//
// 便携版（NSIS 自解压）的启动耗时与负载文件数近似线性，裁剪直接缩短首次启动。
// 两项裁剪互不重叠：①web-only 依赖整包剔除；②第三方包内的文档/源码映射剔除。

/**
 * Web-only 依赖名单 —— 整包不投递。
 *
 * 为什么可以剔除：插件包（`apps/plugins/**`）的 package.json 同时声明 web 面与
 * server 面依赖，但 **web 面由 vite 在构建 `apps/web` 时收集**
 * （`apps/web/src/plugin/moduleEntries.ts:71-72` 硬编码 `web/index.tsx` 路径；
 * `apps/server/src/plugin/local-scanner.ts:18` 注明 web 面是「构建期由 vite glob 收集」），
 * server 运行期**从不读 webEntry** ⇒ 这些纯前端库进了 server 负载就是死重。
 *
 * 判定依据（可复算，见 D:\t6work\analyze-payload.mjs / analyze2.mjs）：
 *   1. 扫 server 侧全部源码（apps/server/src、packages/{core,db,shared}/src、
 *      apps/plugins 下各插件的 server 面），本名单中的包 **0 处真实 import**；
 *   2. `apps/plugins/{auto,manual}/workbench/server/index.ts` 是刻意的**纯 no-op**
 *      （仅 `import type { ServerPluginContext }`，唯一目的是过 G1 结构门），
 *      其 12 个面板与编辑器全在 `web/` 目录下；
 *   3. `apps/server/src/ai/tools/plugin-tools.ts:123-124` 的 `react` / `lucide-react`
 *      只出现在 `webTemplate()` 返回的**模板字符串内部**（生成给新插件的代码文本），
 *      不是运行期 import；
 *   4. `apps/plugins/manual/workbench/stores/index.ts:12` 的 `zustand` 只被 web 面引用。
 *
 * ★ 安全前提（由下面 assertNoRetainedDependsOnWebOnly 强制）：
 *   闭包内**没有任何保留包**把本名单中的包声明为 dependencies/optionalDependencies。
 *   违反则直接抛错，而不是静默产出坏负载。
 */
const WEB_ONLY = new Set([
  // React 运行时
  'react',
  'react-dom',
  'react-is',
  'scheduler',
  'use-sync-external-store',
  // 图标 / 图形 / 地图 / 力导向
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
  // 富文本编辑器（Tiptap / ProseMirror / 其 markdown 依赖链）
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
  // 其它纯前端工具
  'date-fns',
  'dompurify',
  'html-to-image',
  'tippy.js',
  '@popperjs/core',
  'zustand',
  'nanoid',
]);

/**
 * 第三方包内的非运行期文件 —— 复制时跳过。
 *
 * `.d.ts` 只服务 tsc、`.map` 只服务调试器源码映射、`.md`/`LICENSE`/`CHANGELOG`
 * 只服务人类，node/tsx 运行期一概不读。仅作用于**第三方闭包**；
 * workspace 包（`@novel/*`、`@novel-plugins/*`）是 TS 源码，原样投递。
 */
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

/** workspace 包实体副本：排除其自带的 node_modules（避免 dereference 把 web 依赖拖进来）。 */
function stripNodeModules(src) {
  return !src.includes(`${path.sep}node_modules`);
}

// ---------------------------------------------------------------- utils

function rmrf(p) {
  fs.rmSync(p, { recursive: true, force: true });
}

/** 复制目录，解引用符号链接/junction（Windows 上 workspace 包是 junction）。 */
function copyDir(src, dest, filter) {
  fs.cpSync(src, dest, {
    recursive: true,
    dereference: true,
    force: true,
    errorOnExist: false,
    filter: filter ? (s) => filter(s) : undefined,
  });
}

function readJson(p) {
  return JSON.parse(fs.readFileSync(p, 'utf8'));
}

function exists(p) {
  return fs.existsSync(p);
}

/** 解析一个包名到根 node_modules 下的实体目录；找不到返回 null。 */
function resolvePkgDir(name) {
  const p = path.join(ROOT_NM, name);
  return exists(path.join(p, 'package.json')) ? p : null;
}

// ---------------------------------------------------------------- 依赖闭包

/**
 * 需要投递的「根依赖集合」——server 运行期直接依赖 + 插件 server 侧依赖 + Mode B 加载器。
 * 全部从各 package.json 的 dependencies / optionalDependencies 读取，避免硬编码漂移。
 */
function collectRootDeps() {
  const roots = new Set();
  const addFrom = (pkgJsonPath) => {
    if (!exists(pkgJsonPath)) return;
    const j = readJson(pkgJsonPath);
    for (const field of ['dependencies', 'optionalDependencies']) {
      for (const [name, range] of Object.entries(j[field] ?? {})) {
        // workspace:* 由 packages/ 与 node_modules/@novel 的实体副本单独投递
        if (typeof range === 'string' && range.startsWith('workspace:')) continue;
        roots.add(name);
      }
    }
  };

  addFrom(path.join(REPO, 'apps', 'server', 'package.json'));
  for (const p of ['core', 'db', 'shared']) {
    addFrom(path.join(REPO, 'packages', p, 'package.json'));
  }
  // builtin.ts 的动态 import 目标（D4.3 #3–23 第 21 条）
  addFrom(path.join(REPO, 'apps', 'plugins', 'manual', 'worldbuilding', 'package.json'));
  // 6 个磁盘插件的 server 侧入口（F13：依赖 <PLUGINS_ROOT>/node_modules 才能解析 hono）
  for (const rel of [
    ['auto', 'novel.autowrite'],
    ['auto', 'workbench'],
    ['manual', 'novel.bookscan'],
    ['manual', 'publish'],
    ['manual', 'workbench'],
    ['shared', 'typography'],
  ]) {
    addFrom(path.join(REPO, 'apps', 'plugins', rel[0], rel[1], 'package.json'));
  }

  // Mode B 的 TS 加载器（D4.2 冻结：tsx 必须随负载投递）
  roots.add('tsx');

  return roots;
}

/** 广度优先展开传递依赖闭包（只走 dependencies / optionalDependencies）。
 *
 *  `deny` 命中的包**不投递**，且**不再向下展开**（其传递依赖也一并省掉）。
 */
function expandClosure(roots, deny) {
  const closure = new Map(); // name -> dir
  const queue = [...roots];
  const missing = new Set();
  const denied = new Set();

  while (queue.length) {
    const name = queue.shift();
    if (closure.has(name)) continue;
    if (deny && deny.has(name)) {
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

/**
 * 安全闸：闭包内任何**保留包**都不得把 web-only 包声明为运行期依赖。
 * 命中即抛错 —— 宁可打包失败，也不产出运行期会 MODULE_NOT_FOUND 的负载。
 */
function assertNoRetainedDependsOnWebOnly(closure, deny) {
  const violations = [];
  for (const [name, dir] of closure) {
    if (!dir) continue; // 已剔除或未解析
    if (deny.has(name)) continue;
    const j = readJson(path.join(dir, 'package.json'));
    for (const field of ['dependencies', 'optionalDependencies']) {
      for (const dep of Object.keys(j[field] ?? {})) {
        if (deny.has(dep)) violations.push(`${name} --${field}--> ${dep}`);
      }
    }
  }
  if (violations.length) {
    throw new Error(
      'web-only 剔除名单不安全，以下保留包仍硬依赖被剔除项：\n  ' + violations.join('\n  '),
    );
  }
}

// ---------------------------------------------------------------- main

function main() {
  if (!exists(path.join(REPO, 'pnpm-workspace.yaml'))) {
    throw new Error('仓库根缺少 pnpm-workspace.yaml');
  }

  log('清理旧负载 …');
  rmrf(PAYLOAD);
  fs.mkdirSync(APP_SERVER, { recursive: true });
  // 为可选的 Rust 后端二进制预留目录（由 scripts/build-rust-server.mjs 填充）。
  // rmrf 会清掉它；这里重建空目录，保证 electron-builder 的
  // extraResources({from:'payload/server-rs'}) 在纯 TS 构建时也有有效源目录。
  fs.mkdirSync(path.join(PAYLOAD, 'server-rs'), { recursive: true });

  // ---- 1) server TS 源码 ----
  const serverSrc = path.join(REPO, 'apps', 'server', 'src');
  const destServerSrc = path.join(APP_SERVER, 'apps', 'server', 'src');
  fs.mkdirSync(path.dirname(destServerSrc), { recursive: true });
  copyDir(serverSrc, destServerSrc);
  log('apps/server/src → app-server/apps/server/src');

  // server 的 package.json（tsx 需要按包边界解析 "type":"module"）
  copyDir(
    path.join(REPO, 'apps', 'server', 'package.json'),
    path.join(APP_SERVER, 'apps', 'server', 'package.json'),
  );

  // ---- 2) packages/{core,db,shared}（含 drizzle 迁移）----
  const destNm = path.join(APP_SERVER, 'node_modules');
  fs.mkdirSync(path.join(destNm, '@novel'), { recursive: true });

  for (const p of ['core', 'db', 'shared']) {
    const from = path.join(REPO, 'packages', p);
    copyDir(from, path.join(APP_SERVER, 'packages', p), stripNodeModules);
    copyDir(from, path.join(destNm, '@novel', p), stripNodeModules);
    log(`packages/${p} → app-server/packages/${p} + node_modules/@novel/${p}（已排除其 node_modules）`);
  }

  // packages/db/drizzle 必须存在（better-sqlite3-adapter.ts:488 / project-db.ts:172-173）
  const drizzle = path.join(APP_SERVER, 'packages', 'db', 'drizzle');
  if (!exists(drizzle)) throw new Error('packages/db/drizzle 未投递成功');
  const drizzleFiles = fs.readdirSync(drizzle, { recursive: true }).length;
  log(`packages/db/drizzle 就位（${drizzleFiles} 个条目）`);

  // ---- 3) builtin 插件的实体副本：@novel-plugins/worldbuilding ----
  const wbSrc = path.join(REPO, 'apps', 'plugins', 'manual', 'worldbuilding');
  if (!exists(path.join(wbSrc, 'package.json'))) throw new Error('worldbuilding 插件源缺失');
  fs.mkdirSync(path.join(destNm, '@novel-plugins'), { recursive: true });
  copyDir(
    wbSrc,
    path.join(destNm, '@novel-plugins', 'worldbuilding'),
    (s) => !s.includes(`${path.sep}node_modules`),
  );
  log('apps/plugins/manual/worldbuilding → app-server/node_modules/@novel-plugins/worldbuilding');

  // ---- 4) 第三方依赖闭包 ----
  const roots = collectRootDeps();
  const { closure, missing, denied } = expandClosure(roots, WEB_ONLY);
  assertNoRetainedDependsOnWebOnly(closure, WEB_ONLY);

  if (denied.size) {
    log(`web-only 剔除 ${denied.size} 个包（不进负载）：${[...denied].join(', ')}`);
  }

  // better-sqlite3 不投递实体：由主进程运行期建 junction → resources/app.asar.unpacked（D8.2）
  const EXCLUDE_FROM_PAYLOAD = new Set(['better-sqlite3']);

  const copied = [];
  let strippedBytes = 0;
  let strippedFiles = 0;
  for (const [name, dir] of closure) {
    if (!dir) continue;
    if (EXCLUDE_FROM_PAYLOAD.has(name)) {
      log(`跳过 ${name}（D8.2：由主进程运行期建 junction 指向 app.asar.unpacked）`);
      continue;
    }
    copyDir(dir, path.join(destNm, name), stripFromThirdParty);
    copied.push(name);
  }

  const unresolved = [...missing].filter((m) => !EXCLUDE_FROM_PAYLOAD.has(m));
  if (unresolved.length) {
    log(`⚠ 未在根 node_modules 解析到的依赖（${unresolved.length}）：${unresolved.join(', ')}`);
  }

  // ---- 5) pnpm-workspace.yaml 逐字副本（F11：4 处路径解析依赖该标记）----
  fs.copyFileSync(
    path.join(REPO, 'pnpm-workspace.yaml'),
    path.join(APP_SERVER, 'pnpm-workspace.yaml'),
  );
  log('pnpm-workspace.yaml → app-server/pnpm-workspace.yaml');

  // ---- 6) seed-plugins：6 个磁盘插件（排除 node_modules；番茄藏书已改为 Rust 内置）----
  for (const rel of [
    ['auto', 'novel.autowrite'],
    ['auto', 'workbench'],
    ['manual', 'novel.bookscan'],
    ['manual', 'publish'],
    ['manual', 'workbench'],
    ['shared', 'typography'],
  ]) {
    const from = path.join(REPO, 'apps', 'plugins', rel[0], rel[1]);
    const to = path.join(SEED, rel[0], rel[1]);
    copyDir(from, to, (s) => !s.includes(`${path.sep}node_modules`));
    log(`seed-plugins/${rel[0]}/${rel[1]}`);
  }

  // ---- 7) 自检 ----
  const checks = [
    ['server 入口', path.join(APP_SERVER, 'apps', 'server', 'src', 'index.ts')],
    ['@novel/db 实体', path.join(destNm, '@novel', 'db', 'src', 'index.ts')],
    ['drizzle 迁移', path.join(drizzle, '0000_common_lester.sql')],
    ['worldbuilding 实体', path.join(destNm, '@novel-plugins', 'worldbuilding', 'src', 'server', 'index.ts')],
    ['tsx 加载器', path.join(destNm, 'tsx', 'dist', 'cli.mjs')],
    ['sql.js wasm（D9 冻结 659730 B）', path.join(destNm, 'sql.js', 'dist', 'sql-wasm.wasm')],
    ['hono（插件依赖，F13）', path.join(destNm, 'hono', 'package.json')],
    ['drizzle-orm', path.join(destNm, 'drizzle-orm', 'package.json')],
    ['pnpm-workspace.yaml 标记', path.join(APP_SERVER, 'pnpm-workspace.yaml')],
    ['seed 插件 plugin.json（bookscan）', path.join(SEED, 'manual', 'novel.bookscan', 'plugin.json')],
    ['seed 插件 plugin.json（publish）', path.join(SEED, 'manual', 'publish', 'plugin.json')],
  ];
  const failed = [];
  for (const [label, p] of checks) {
    const ok = exists(p);
    log(`自检 ${ok ? '✔' : '✘'} ${label}: ${path.relative(REPO, p)}`);
    if (!ok) failed.push(label);
  }
  if (failed.length) throw new Error('负载自检失败: ' + failed.join(', '));

  // ---- 8) 体积统计 ----
  const stat = (dir) => {
    let bytes = 0;
    let files = 0;
    const walk = (d) => {
      for (const e of fs.readdirSync(d, { withFileTypes: true })) {
        const fp = path.join(d, e.name);
        if (e.isDirectory()) walk(fp);
        else if (e.isFile()) {
          bytes += fs.statSync(fp).size;
          files++;
        }
      }
    };
    walk(dir);
    return { bytes, files };
  };

  const pkgCount = fs.readdirSync(destNm, { withFileTypes: true }).filter((e) => e.isDirectory()).length;
  const scoped = fs
    .readdirSync(destNm, { withFileTypes: true })
    .filter((e) => e.isDirectory() && e.name.startsWith('@'))
    .reduce((n, e) => n + fs.readdirSync(path.join(destNm, e.name)).length, 0);
  const total = stat(APP_SERVER);
  const seedStat = stat(SEED);

  log('---------------------------------------------');
  log(`第三方闭包投递包数: ${copied.length}（顶层目录 ${pkgCount} + scoped 展开 ${scoped}）`);
  log(`app-server 体积: ${total.bytes} B / ${total.files} 文件`);
  log(`seed-plugins 体积: ${seedStat.bytes} B / ${seedStat.files} 文件`);

  // ---- 9) 载荷指纹 build-stamp.json（ADR D7.5）---------------------
  // 为什么需要：`version.json` 只记 `appVersion`，而主进程的播种闸门原来只判
  // 「version.json 在不在」。于是「版本号没变但重新打包」时闸门直接跳过播种，
  // 用户继续看到 app-runtime 里那份旧前端（本仓库实际踩过的坑）。
  //
  // 指纹口径：被播种的三处内容（app-server / seed-plugins / web-dist）的
  // 「相对路径 + 字节数」清单，排序后取 sha256。**不含时间戳**，故同一份源码
  // 重复构建得到同一指纹（保持本脚本「确定性、幂等」的既有承诺）；内容一变指纹就变。
  const WEB_DIST = path.join(REPO, 'apps', 'web', 'dist');
  const fingerprint = [];
  const collectForFingerprint = (root, label) => {
    if (!exists(root)) {
      log(`指纹：缺少 ${label}（${path.relative(REPO, root)}）⇒ 不计入`);
      return;
    }
    const walk = (d) => {
      const entries = fs
        .readdirSync(d, { withFileTypes: true })
        .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
      for (const e of entries) {
        const fp = path.join(d, e.name);
        if (e.isDirectory()) walk(fp);
        else if (e.isFile()) {
          const rel = path.relative(root, fp).split(path.sep).join('/');
          fingerprint.push(`${label}/${rel}|${fs.statSync(fp).size}`);
        }
      }
    };
    walk(root);
  };
  collectForFingerprint(APP_SERVER, 'app-server');
  collectForFingerprint(SEED, 'seed-plugins');
  collectForFingerprint(WEB_DIST, 'web-dist');
  fingerprint.sort();

  const appVersion = JSON.parse(
    fs.readFileSync(path.join(DESKTOP, 'package.json'), 'utf8'),
  ).version;
  const stamp = {
    version: appVersion,
    buildId: createHash('sha256').update(fingerprint.join('\n')).digest('hex').slice(0, 32),
    algorithm: 'sha256(sorted "<label>/<relpath>|<bytes>" of app-server + seed-plugins + web-dist)',
  };
  fs.writeFileSync(
    path.join(APP_SERVER, 'build-stamp.json'),
    `${JSON.stringify(stamp, null, 2)}\n`,
    'utf8',
  );
  log(`载荷指纹: version=${stamp.version} buildId=${stamp.buildId}（${fingerprint.length} 条）`);

  log('OK');
}

main();

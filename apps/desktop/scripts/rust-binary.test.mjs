#!/usr/bin/env node
/**
 * `src/rust-binary.ts` 的最小单元测试（Node 内置 test runner）。
 *
 * 为什么用 esbuild 先打包：desktop 的 TS 源码用 ESM 语法 + '.js' 说明符，
 * 直接交给 node --test 运行 .ts 会受 package.json 的 CommonJS 语义影响。
 * 这里用仓库已有的 esbuild 把被测模块打成临时 .mjs，再动态 import，
 * 避免引入 vitest/jest 等新依赖。
 *
 * 运行：
 *     node --test apps/desktop/scripts/rust-binary.test.mjs
 *     # 或 pnpm --filter @novel/desktop test:rust-binary
 */

import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { test } from 'node:test';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DESKTOP = path.resolve(__dirname, '..');
const REPO = path.resolve(DESKTOP, '..', '..');

const require = createRequire(path.join(REPO, 'package.json'));
let esbuild;
try {
  esbuild = require('esbuild');
} catch {
  esbuild = require(path.join(DESKTOP, 'node_modules', 'esbuild'));
}

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'novelmuse-rust-bin-'));
const bundled = path.join(tmpDir, 'rust-binary.mjs');
esbuild.buildSync({
  entryPoints: [path.join(DESKTOP, 'src', 'rust-binary.ts')],
  outfile: bundled,
  bundle: true,
  format: 'esm',
  platform: 'node',
  logLevel: 'silent',
});
const mod = await import(pathToFileURL(bundled).href);
const { resolveRustServerBinary, rustServerBinaryName, RUST_SERVER_BIN_ENV } = mod;

process.on('exit', () => {
  try {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  } catch {
    /* ignore */
  }
});

/** 构造一个按白名单命中的 exists。 */
function existsSet(paths) {
  const normalized = new Set(paths.map((p) => path.resolve(p)));
  return (p) => normalized.has(path.resolve(p));
}

const WIN = 'win32';
const LINUX = 'linux';
const REPO_ROOT = path.resolve('G:/fake/repo');
const RES = path.resolve('G:/fake/install/resources');

test('二进制文件名按平台带 .exe', () => {
  assert.equal(rustServerBinaryName(WIN), 'novel-server-rs.exe');
  assert.equal(rustServerBinaryName(LINUX), 'novel-server-rs');
});

test('显式环境变量优先命中', () => {
  const custom = path.resolve('G:/custom/novel-server-rs.exe');
  const result = resolveRustServerBinary({
    isPackaged: true,
    resourcesPath: RES,
    repoRoot: null,
    platform: WIN,
    env: { [RUST_SERVER_BIN_ENV]: custom },
    exists: existsSet([custom]),
  });
  assert.deepEqual(result, { ok: true, path: custom, source: 'env' });
});

test('显式环境变量不存在时直接失败（不回退）', () => {
  const custom = path.resolve('G:/custom/missing.exe');
  const result = resolveRustServerBinary({
    isPackaged: false,
    resourcesPath: null,
    repoRoot: REPO_ROOT,
    platform: WIN,
    // 即使 dev-debug 存在，也不应回退
    env: { [RUST_SERVER_BIN_ENV]: custom },
    exists: existsSet([path.join(REPO_ROOT, 'apps', 'server-rs', 'target', 'debug', 'novel-server-rs.exe')]),
  });
  assert.equal(result.ok, false);
  assert.equal(result.searched.length, 1);
  assert.equal(result.searched[0], custom);
});

test('开发态优先 target/debug', () => {
  const debug = path.join(REPO_ROOT, 'apps', 'server-rs', 'target', 'debug', 'novel-server-rs.exe');
  const release = path.join(REPO_ROOT, 'apps', 'server-rs', 'target', 'release', 'novel-server-rs.exe');
  const result = resolveRustServerBinary({
    isPackaged: false,
    resourcesPath: null,
    repoRoot: REPO_ROOT,
    platform: WIN,
    env: {},
    exists: existsSet([debug, release]),
  });
  assert.deepEqual(result, { ok: true, path: debug, source: 'dev-debug' });
});

test('开发态 debug 缺失时回退 target/release', () => {
  const debug = path.join(REPO_ROOT, 'apps', 'server-rs', 'target', 'debug', 'novel-server-rs.exe');
  const release = path.join(REPO_ROOT, 'apps', 'server-rs', 'target', 'release', 'novel-server-rs.exe');
  const result = resolveRustServerBinary({
    isPackaged: false,
    resourcesPath: null,
    repoRoot: REPO_ROOT,
    platform: WIN,
    env: {},
    exists: existsSet([release]),
  });
  assert.deepEqual(result, { ok: true, path: release, source: 'dev-release' });
  const searched = resolveRustServerBinary({
    isPackaged: false,
    resourcesPath: null,
    repoRoot: REPO_ROOT,
    platform: WIN,
    env: {},
    exists: () => false,
  }).searched;
  assert.deepEqual(searched, [debug, release]);
});

test('开发态无仓库根时失败', () => {
  const result = resolveRustServerBinary({
    isPackaged: false,
    resourcesPath: null,
    repoRoot: null,
    platform: WIN,
    env: {},
    exists: () => true,
  });
  assert.equal(result.ok, false);
});

test('打包态命中 resources/server-rs', () => {
  const expected = path.join(RES, 'server-rs', 'novel-server-rs.exe');
  const result = resolveRustServerBinary({
    isPackaged: true,
    resourcesPath: RES,
    repoRoot: null,
    platform: WIN,
    env: {},
    exists: existsSet([expected]),
  });
  assert.deepEqual(result, { ok: true, path: expected, source: 'packaged' });
});

test('打包态缺失时失败且报告搜索路径', () => {
  const expected = path.join(RES, 'server-rs', 'novel-server-rs.exe');
  const result = resolveRustServerBinary({
    isPackaged: true,
    resourcesPath: RES,
    repoRoot: null,
    platform: WIN,
    env: {},
    exists: () => false,
  });
  assert.equal(result.ok, false);
  assert.deepEqual(result.searched, [expected]);
});

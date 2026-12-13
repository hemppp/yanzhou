#!/usr/bin/env node
// ============================================================
// TS / Rust 后端接口一致性对拍（API parity）
// ------------------------------------------------------------
// 同时启动两个独立实例：
//   - TS   : node --import tsx apps/server/src/index.ts（独立 PORT/DB_PATH）
//   - Rust : apps/server-rs/target/debug/novel-server-rs(.exe)（独立 PORT/DB_PATH）
// 等 /api/health 就绪后，各自创建项目/章节/实体，比较状态码、响应外层结构、
// 关键字段类型与存在性。id、时间戳、数组顺序做归一化，只比较语义。
//
// 用法：
//   node scripts/verify/verify-api-parity.mjs
//   node scripts/verify/verify-api-parity.mjs --help
//
// 退出码：
//   0  全部 PASS（允许 SKIP，例如 TS 没有的 stats 详情接口）
//   1  存在 DIFF，或 Rust 无法启动 / 脚本内部错误
//   2  TS 后端不可用（无法对拍，整体 SKIP）
//
// 环境变量：
//   PARITY_TS_PORT       TS 端口（默认 39021）
//   PARITY_RUST_PORT     Rust 端口（默认 39022）
//   PARITY_TS_ENTRY      TS 入口（默认 apps/server/src/index.ts）
//   RUST_SERVER_BIN      Rust 二进制（默认 target/debug/novel-server-rs[.exe]）
//   PARITY_TIMEOUT_MS    启动等待上限（默认 90000）
//   PARITY_REQUEST_TIMEOUT_MS  单个 HTTP 请求超时（默认 15000）
//   PARITY_SSE_READ_TIMEOUT_MS SSE 首帧/错误帧读取上限（默认 8000）
//   PARITY_KEEP_DATA=1   保留临时数据目录（默认清理）
//   PARITY_WITH_PLUGINS=1 让 Rust 自动拉起 Bun 插件 sidecar，并把 5 个插件
//                        技能场景改为真实内容比较（找不到 Bun 时安全回退）
//   PARITY_PLUGIN_HOST_PORT  Rust sidecar 起始端口（默认 39023，占用时顺延）
//   PARITY_SKILL_READY_TIMEOUT_MS 等待 Rust 技能桥接返回非空的超时（默认 45000）
//
// AI 场景会强制清空 OPENAI_* 等 Key，并把 baseUrl 指向本机一个空闲端口，
// 出站请求以 ECONNREFUSED 结束，不访问任何真实 AI 服务商。
// ============================================================

import { spawn, execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.argv.includes('--help') || process.argv.includes('-h')) {
  console.log(`TS / Rust 后端接口一致性对拍

用法：
  node scripts/verify/verify-api-parity.mjs [--help]

环境变量：
  PARITY_TS_PORT              TS 端口（默认 39021）
  PARITY_RUST_PORT            Rust 端口（默认 39022）
  PARITY_TS_ENTRY             TS 入口（默认 apps/server/src/index.ts）
  RUST_SERVER_BIN             Rust 二进制（默认 apps/server-rs/target/debug/novel-server-rs[.exe]）
  PARITY_TIMEOUT_MS           启动等待上限（默认 90000）
  PARITY_REQUEST_TIMEOUT_MS   单个 HTTP 请求超时（默认 15000）
  PARITY_KEEP_DATA=1          保留临时数据目录
  PARITY_STRICT_PRESENCE=1    null 与缺失视为 DIFF（默认按语义等价）
  PARITY_SSE_READ_TIMEOUT_MS  SSE 场景读取首帧/错误帧的上限（默认 8000）
  PARITY_WITH_PLUGINS=1       让 Rust 自动拉起 Bun 插件 sidecar，并真实比较技能内容
  PARITY_PLUGIN_HOST_PORT     sidecar 起始端口（默认 39023，被占用时自动顺延）
  PARITY_SKILL_READY_TIMEOUT_MS 等待 Rust 技能桥接返回非空的超时（默认 45000）
  BUN_BIN                     Bun 可执行文件（否则查 PATH / ~/.poc-tools/bun）

说明：AI 场景会强制清空 OPENAI_* 等 Key，并把 baseUrl 指向本机一个空闲端口，
不访问任何真实 AI 服务商。启用 PARITY_WITH_PLUGINS=1 时，Rust 与 TS 都会加载
仓库内置/本地插件；找不到 Bun 时脚本回退到无插件模式并继续 SKIP 技能内容。

退出码：
  0 全部 PASS（允许 SKIP）
  1 存在 DIFF / Rust 无法启动 / 脚本异常
  2 TS 后端不可用（整体 SKIP）`);
  process.exit(0);
}

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..', '..');
const isWin = process.platform === 'win32';

const TS_PORT = Number(process.env.PARITY_TS_PORT ?? 39021);
const RUST_PORT = Number(process.env.PARITY_RUST_PORT ?? 39022);
const TS_ENTRY = path.resolve(repoRoot, process.env.PARITY_TS_ENTRY ?? path.join('apps', 'server', 'src', 'index.ts'));
const RUST_BIN = process.env.RUST_SERVER_BIN
  ?? path.join(repoRoot, 'apps', 'server-rs', 'target', 'debug', isWin ? 'novel-server-rs.exe' : 'novel-server-rs');
const MIGRATIONS_DIR = path.join(repoRoot, 'packages', 'db', 'drizzle');
const STARTUP_TIMEOUT_MS = Number(process.env.PARITY_TIMEOUT_MS ?? 90_000);
const REQUEST_TIMEOUT_MS = Number(process.env.PARITY_REQUEST_TIMEOUT_MS ?? 15_000);
const KEEP_DATA = process.env.PARITY_KEEP_DATA === '1';
const STRICT_PRESENCE = process.env.PARITY_STRICT_PRESENCE === '1';
// 插件模式默认关闭：显式 PARITY_WITH_PLUGINS=1 才让 Rust 拉起 Bun sidecar。
const WITH_PLUGINS_REQUESTED = process.env.PARITY_WITH_PLUGINS === '1';
const PLUGIN_HOST_PORT_START = (() => {
  const value = Number(process.env.PARITY_PLUGIN_HOST_PORT);
  return Number.isInteger(value) && value > 0 && value < 65_535 ? value : 39_023;
})();
const SKILL_READY_TIMEOUT_MS = (() => {
  const value = Number(process.env.PARITY_SKILL_READY_TIMEOUT_MS);
  return Number.isFinite(value) && value > 0 ? value : 45_000;
})();
const PLUGINS_ROOT = path.join(repoRoot, 'apps', 'plugins');
// AI SSE 场景只读取首帧/错误帧后主动断开，故单独设置较短的读取上限。
const SSE_READ_TIMEOUT_MS = Number(process.env.PARITY_SSE_READ_TIMEOUT_MS ?? 8_000);
// AI 场景使用的「空端口」：SSRF 允许回环，但该端口无人监听，
// 出站连接会立刻被拒（ECONNREFUSED），从而在不访问任何外部 AI 的前提下
// 走完「无 Key / 无外部依赖」路径。main() 里会挑一个真正空闲的端口。
let aiDummyPort = 39_199;
// 技能安装流程中使用的固定原始 id（两套后端各自使用独立 DB，互不残留）。
const AI_SKILL_RAW_ID = 'parity-skill';

// ---- 进程与清理状态 ----
const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'novelmuse-parity-'));
const tsDataDir = path.join(tempRoot, 'ts');
const rustDataDir = path.join(tempRoot, 'rust');
fs.mkdirSync(tsDataDir, { recursive: true });
fs.mkdirSync(rustDataDir, { recursive: true });

const tsProjectDbIds = new Set();
let tsServer = null;
let rustServer = null;
let cleanupDone = false;

// 插件模式运行时状态（main() 里在启动 Rust 前确定）。
let bunBin = null;
let pluginHostPort = null;
let pluginsEnabled = false;
// 技能桥接是否真的就绪：只有它为 true 时才比较 5 个插件技能场景。
let pluginSkillsActive = false;
let pluginSkillsInactiveDetail = '';

function log(message) {
  console.log(message);
}

function err(message) {
  console.error(message);
}

// ------------------------------------------------------------
// 进程组清理：Windows taskkill /T /F；POSIX 杀进程组
// ------------------------------------------------------------
function killTreeSync(child) {
  if (!child || child.exitCode !== null || !child.pid) return;
  try {
    if (isWin) {
      execFileSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
    } else {
      try {
        process.kill(-child.pid, 'SIGKILL');
      } catch {
        child.kill('SIGKILL');
      }
    }
  } catch {
    /* 进程可能已退出 */
  }
}

function removeTsProjectDbFiles() {
  if (tsProjectDbIds.size === 0) return;
  const projectsDir = path.join(repoRoot, 'data', 'projects');
  for (const id of tsProjectDbIds) {
    for (const suffix of ['', '-wal', '-shm', '-journal']) {
      try {
        fs.rmSync(path.join(projectsDir, `${id}.db${suffix}`), { force: true });
      } catch {
        /* ignore */
      }
    }
  }
}

function cleanupSync() {
  if (cleanupDone) return;
  cleanupDone = true;
  killTreeSync(tsServer?.child);
  killTreeSync(rustServer?.child);
  removeTsProjectDbFiles();
  if (!KEEP_DATA) {
    try {
      fs.rmSync(tempRoot, { recursive: true, force: true });
    } catch {
      /* ignore */
    }
  } else {
    log(`[parity] 临时数据保留在 ${tempRoot}`);
  }
}

process.on('exit', cleanupSync);
process.on('SIGINT', () => {
  err('\n[parity] 收到 SIGINT，清理中...');
  cleanupSync();
  process.exit(130);
});
process.on('SIGTERM', () => {
  err('\n[parity] 收到 SIGTERM，清理中...');
  cleanupSync();
  process.exit(143);
});

// ------------------------------------------------------------
// 启动与就绪
// ------------------------------------------------------------
function tail(text, max = 4000) {
  return text.length > max ? text.slice(-max) : text;
}

function isPortFree(port) {
  return new Promise((resolve) => {
    const tester = net.createServer();
    tester.once('error', () => resolve(false));
    tester.once('listening', () => tester.close(() => resolve(true)));
    tester.listen(port, '127.0.0.1');
  });
}

function spawnServer(label, command, args, env) {
  const child = spawn(command, args, {
    cwd: repoRoot,
    env,
    stdio: ['pipe', 'pipe', 'pipe'],
    windowsHide: true,
    detached: !isWin,
  });
  const server = {
    label,
    child,
    output: '',
    spawnError: null,
    exitPromise: null,
  };
  child.stdout.on('data', (chunk) => {
    server.output = tail(server.output + chunk.toString(), 20_000);
  });
  child.stderr.on('data', (chunk) => {
    server.output = tail(server.output + chunk.toString(), 20_000);
  });
  child.on('error', (error) => {
    server.spawnError = error;
  });
  server.exitPromise = new Promise((resolve) => {
    child.on('exit', (code, signal) => resolve({ code, signal }));
  });
  return server;
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// ------------------------------------------------------------
// 插件模式辅助：Bun 探测、sidecar 端口、技能桥接就绪等待
// ------------------------------------------------------------
function isFile(filePath) {
  try {
    return fs.statSync(filePath).isFile();
  } catch {
    return false;
  }
}

/** 在 PATH 里找可执行文件（Windows 下按 PATHEXT 补扩展名）。 */
function findOnPath(command) {
  const dirs = (process.env.PATH ?? '').split(path.delimiter).filter(Boolean);
  const exts = isWin
    ? (process.env.PATHEXT ?? '.EXE;.CMD;.BAT;.COM').split(';').filter(Boolean)
    : [''];
  const names = isWin
    ? [...new Set([command, ...exts.map((ext) => `${command}${ext}`)])]
    : [command];
  for (const dir of dirs) {
    for (const name of names) {
      const candidate = path.join(dir, name);
      if (isFile(candidate)) return candidate;
    }
  }
  return null;
}

/**
 * 解析 Bun：显式 BUN_BIN → PATH → 本机常用安装目录。
 * 找不到返回 null（调用方安全回退到无插件模式）。
 */
function resolveBunBin() {
  const explicit = process.env.BUN_BIN?.trim();
  if (explicit && isFile(explicit)) return explicit;
  const onPath = findOnPath('bun');
  if (onPath) return onPath;
  const fallback = path.join(os.homedir(), '.poc-tools', 'bun', isWin ? 'bun.exe' : 'bun');
  if (isFile(fallback)) return fallback;
  return null;
}

/** 从起始端口找一个空闲端口，避开 TS/Rust 端口。 */
async function pickFreePort(start, reserved) {
  for (let port = start; port < 65_535; port += 1) {
    if (reserved.has(port)) continue;
    if (await isPortFree(port)) return port;
  }
  throw new Error(`找不到空闲的插件 sidecar 端口（起始 ${start}）`);
}

/** 轮询 Rust `/api/ai/skills`，直到插件注册表非空或超时。 */
async function waitForSkillBridge(api, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  let lastDetail = '尚未收到响应';
  while (Date.now() < deadline) {
    try {
      const result = await api.request('GET', '/api/ai/skills');
      const list = isPlainObject(result.body) && Array.isArray(result.body.skills)
        ? result.body.skills
        : null;
      if (result.status === 200 && list && list.length > 0) {
        return { ok: true, count: list.length };
      }
      lastDetail = `HTTP ${result.status}，skills=${list ? list.length : '非数组'}`;
    } catch (error) {
      lastDetail = error?.message ?? String(error);
    }
    await sleep(500);
  }
  return { ok: false, detail: lastDetail };
}

async function requestOnce(url) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 2000);
  try {
    const response = await fetch(url, { signal: controller.signal });
    const text = await response.text();
    let body = null;
    try {
      body = JSON.parse(text);
    } catch {
      body = text;
    }
    return { status: response.status, body };
  } finally {
    clearTimeout(timer);
  }
}

async function waitForHealth(server, port) {
  const deadline = Date.now() + STARTUP_TIMEOUT_MS;
  const url = `http://127.0.0.1:${port}/api/health`;
  while (Date.now() < deadline) {
    if (server.spawnError) {
      throw new Error(`${server.label} 启动失败：${server.spawnError.message}`);
    }
    if (server.child.exitCode !== null) {
      throw new Error(`${server.label} 提前退出 code=${server.child.exitCode}\n${tail(server.output)}`);
    }
    try {
      const result = await requestOnce(url);
      if (result.status === 200 && result.body && result.body.status === 'ok') {
        return result.body;
      }
    } catch {
      /* 尚未监听 */
    }
    await sleep(250);
  }
  throw new Error(`${server.label} 等待 /api/health 超时（${STARTUP_TIMEOUT_MS}ms）\n${tail(server.output)}`);
}

async function stopServer(server, graceMs = 6000) {
  if (!server || !server.child || server.child.exitCode !== null) return;
  try {
    server.child.stdin.write('novelmuse:shutdown\n');
  } catch {
    /* stdin 可能已关闭 */
  }
  const exited = await Promise.race([
    server.exitPromise.then(() => true),
    sleep(graceMs).then(() => false),
  ]);
  if (!exited) {
    killTreeSync(server.child);
    await Promise.race([server.exitPromise, sleep(2000)]);
  }
}

// ------------------------------------------------------------
// HTTP 客户端
// ------------------------------------------------------------
function createApi(label, port, onProjectCreated) {
  const base = `http://127.0.0.1:${port}`;
  return {
    label,
    base,
    port,
    async request(method, pathname, options = {}) {
      const headers = { ...(options.headers ?? {}) };
      if (options.projectId) headers['x-project-id'] = options.projectId;
      let body;
      if (options.body !== undefined) {
        headers['content-type'] = 'application/json';
        body = JSON.stringify(options.body);
      }
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS);
      let response;
      try {
        response = await fetch(`${base}${pathname}`, {
          method,
          headers,
          body,
          signal: controller.signal,
        });
      } finally {
        clearTimeout(timer);
      }
      const text = await response.text();
      let parsed = null;
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = text;
      }
      if (
        onProjectCreated
        && method === 'POST'
        && pathname === '/api/projects'
        && response.status === 201
        && parsed
        && parsed.data
        && typeof parsed.data.id === 'string'
      ) {
        onProjectCreated(parsed.data.id);
      }
      return {
        method,
        path: pathname,
        status: response.status,
        body: parsed,
      };
    },
  };
}

function describeRequest(result) {
  return `${result.method} ${result.path} -> HTTP ${result.status}: ${tail(JSON.stringify(result.body), 600)}`;
}

function assertStatus(result, expected) {
  const allowed = Array.isArray(expected) ? expected : [expected];
  if (!allowed.includes(result.status)) {
    throw new Error(`期望 HTTP ${allowed.join('/')}，实际 ${describeRequest(result)}`);
  }
  return result;
}

// ------------------------------------------------------------
// 归一化与比较
// ------------------------------------------------------------
const ID_KEY = /(?:^id$|Id$|Ids$)/;
const TIMESTAMP_KEY = /At$/;

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function canonicalStringify(value) {
  return JSON.stringify(value);
}

/**
 * 语义归一化：
 * - id 类字段（id / xxxId / xxxIds）值掩码为 "<id>"
 * - 时间戳字段（xxxAt）值掩码为 "<ts>"
 * - null 视为缺失（JSON undefined 与 null 在可选字段上语义等价）
 * - 数组排序后再比较（列表/内嵌数组顺序不参与语义比较）
 */
function normalize(value, key = '') {
  if (value === null || value === undefined) return undefined;

  if (ID_KEY.test(key)) {
    if (Array.isArray(value)) {
      return value.map(() => '<id>').sort();
    }
    return '<id>';
  }
  if (TIMESTAMP_KEY.test(key)) {
    return '<ts>';
  }

  if (Array.isArray(value)) {
    return value
      .map((item) => normalize(item, ''))
      .filter((item) => item !== undefined)
      .sort((a, b) => canonicalStringify(a).localeCompare(canonicalStringify(b)));
  }
  if (isPlainObject(value)) {
    const out = {};
    for (const childKey of Object.keys(value).sort()) {
      const normalized = normalize(value[childKey], childKey);
      if (normalized !== undefined) out[childKey] = normalized;
    }
    return out;
  }
  return value;
}

function typeName(value) {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'array';
  return typeof value;
}

function firstDiff(expected, actual, pathName = '$') {
  if (typeName(expected) !== typeName(actual)) {
    return `${pathName}: 类型 TS=${typeName(expected)} / Rust=${typeName(actual)}`;
  }
  if (Array.isArray(expected)) {
    if (expected.length !== actual.length) {
      return `${pathName}: 数组长度 TS=${expected.length} / Rust=${actual.length}`;
    }
    for (let i = 0; i < expected.length; i += 1) {
      const diff = firstDiff(expected[i], actual[i], `${pathName}[${i}]`);
      if (diff) return diff;
    }
    return null;
  }
  if (isPlainObject(expected)) {
    const keys = new Set([...Object.keys(expected), ...Object.keys(actual)]);
    for (const key of [...keys].sort()) {
      const inExpected = Object.prototype.hasOwnProperty.call(expected, key);
      const inActual = Object.prototype.hasOwnProperty.call(actual, key);
      if (!inExpected) return `${pathName}.${key}: TS 缺失 / Rust=${canonicalStringify(actual[key])}`;
      if (!inActual) return `${pathName}.${key}: TS=${canonicalStringify(expected[key])} / Rust 缺失`;
      const diff = firstDiff(expected[key], actual[key], `${pathName}.${key}`);
      if (diff) return diff;
    }
    return null;
  }
  if (expected !== actual) {
    return `${pathName}: TS=${canonicalStringify(expected)} / Rust=${canonicalStringify(actual)}`;
  }
  return null;
}

/** 收集「一边 null、另一边缺失」的字段，仅作信息提示（已按语义等价归一化）。 */
function collectNullMissing(tsValue, rustValue, pathName, out) {
  if (isPlainObject(tsValue) && isPlainObject(rustValue)) {
    const keys = new Set([...Object.keys(tsValue), ...Object.keys(rustValue)]);
    for (const key of keys) {
      const inTs = Object.prototype.hasOwnProperty.call(tsValue, key);
      const inRust = Object.prototype.hasOwnProperty.call(rustValue, key);
      const childPath = `${pathName}.${key}`;
      if (!inTs && inRust && rustValue[key] === null) {
        out.push(`${childPath}（TS 缺失 / Rust null）`);
      } else if (inTs && !inRust && tsValue[key] === null) {
        out.push(`${childPath}（TS null / Rust 缺失）`);
      } else if (inTs && inRust) {
        collectNullMissing(tsValue[key], rustValue[key], childPath, out);
      }
    }
    return;
  }
  if (Array.isArray(tsValue) && Array.isArray(rustValue) && tsValue.length === rustValue.length) {
    for (let i = 0; i < tsValue.length; i += 1) {
      collectNullMissing(tsValue[i], rustValue[i], `${pathName}[${i}]`, out);
    }
  }
}

function errorCode(body) {
  if (isPlainObject(body) && isPlainObject(body.error) && typeof body.error.code === 'string') {
    return body.error.code;
  }
  return null;
}

function compareStep(tsStep, rustStep) {
  if (tsStep.skip || rustStep.skip) {
    return {
      status: 'SKIP',
      detail: tsStep.reason ?? rustStep.reason ?? '未对拍',
    };
  }
  if (tsStep.error || rustStep.error) {
    return {
      status: 'DIFF',
      detail: `执行失败 TS=${tsStep.error ?? 'ok'} / Rust=${rustStep.error ?? 'ok'}`,
    };
  }
  if (tsStep.status !== rustStep.status) {
    return {
      status: 'DIFF',
      detail: `状态码 TS=${tsStep.status} / Rust=${rustStep.status}`,
    };
  }

  const tsBody = tsStep.body;
  const rustBody = rustStep.body;

  // 顶层外层结构必须一致（{data} / {success,data} / {error}）
  const tsKeys = isPlainObject(tsBody) ? Object.keys(tsBody).sort() : [typeName(tsBody)];
  const rustKeys = isPlainObject(rustBody) ? Object.keys(rustBody).sort() : [typeName(rustBody)];
  if (tsKeys.join(',') !== rustKeys.join(',')) {
    return {
      status: 'DIFF',
      detail: `响应外层键 TS=${tsKeys.join('|')} / Rust=${rustKeys.join('|')}`,
    };
  }

  // 错误响应：比较 error.code（message 文案允许不同），并确认 error 是对象
  if (tsStep.status >= 400) {
    const tsCode = errorCode(tsBody);
    const rustCode = errorCode(rustBody);
    if (tsCode === null || rustCode === null) {
      return {
        status: 'DIFF',
        detail: `错误响应缺少 error.code（TS=${tsCode} / Rust=${rustCode}）`,
      };
    }
    if (tsCode !== rustCode) {
      return {
        status: 'DIFF',
        detail: `error.code TS=${tsCode} / Rust=${rustCode}`,
      };
    }
    return { status: 'PASS', detail: `HTTP ${tsStep.status}, error.code=${tsCode}` };
  }

  // 可选严格模式：把「一边 null、另一边缺失」也算作 DIFF（默认按语义等价处理）
  if (STRICT_PRESENCE) {
    const presence = [];
    collectNullMissing(tsBody, rustBody, '$', presence);
    if (presence.length > 0) {
      const rest = presence.length > 1 ? `（另 ${presence.length - 1} 处同类差异）` : '';
      return { status: 'DIFF', detail: `字段存在性：${presence[0]}${rest}` };
    }
  }

  const diff = firstDiff(normalize(tsBody), normalize(rustBody));
  if (diff) return { status: 'DIFF', detail: diff };
  return { status: 'PASS', detail: `HTTP ${tsStep.status}` };
}

// ------------------------------------------------------------
// 场景矩阵
// ------------------------------------------------------------
const randomId = () => randomUUID();

async function createProject(api, name) {
  return assertStatus(await api.request('POST', '/api/projects', {
    body: { name, description: 'parity scenario', mode: 'manual' },
  }), 201);
}

async function createChapter(api, projectId, title, wordCount = 3) {
  return assertStatus(await api.request('POST', '/api/chapters', {
    projectId,
    body: { projectId, title, content: 'parity content', wordCount, status: 'draft' },
  }), 201);
}

function step(name, result, extra = {}) {
  return { name, status: result.status, body: result.body, ...extra };
}

function skipped(name, reason) {
  return { name, skip: true, reason };
}

/** 插件内容场景的 SKIP 文案：默认模式保留旧说明，插件模式说明桥接为何未就绪。 */
function pluginContentSkipReason(fallback) {
  if (!WITH_PLUGINS_REQUESTED) return fallback;
  const detail = pluginSkillsInactiveDetail || '插件技能桥接未就绪';
  return `插件技能内容不可比：${detail}（已跳过该场景）`;
}

// ------------------------------------------------------------
// AI 端点辅助
// ------------------------------------------------------------

/** 稳定 JSON（对象 key 排序），用于拼接 SSE 首帧，避免 key 顺序造成假 DIFF。 */
function stableStringify(value) {
  if (Array.isArray(value)) return `[${value.map(stableStringify).join(',')}]`;
  if (value !== null && typeof value === 'object') {
    return `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${stableStringify(value[key])}`).join(',')}}`;
  }
  return JSON.stringify(value);
}

/**
 * AI 配置响应稳定化：
 * - `apiKeyHint` 只保留「是否已配置」的语义（非空统一为 `<hint>`），避免把测试 Key 末位当成契约；
 * - 其余字段（baseUrl/model/provider/apiKeyConfigured/_source/采样参数）原样参与比较。
 */
function stabilizeAiConfigBody(body) {
  if (!isPlainObject(body)) return body;
  const out = { ...body };
  if (isPlainObject(out.data)) {
    out.data = { ...out.data };
    if (typeof out.data.apiKeyHint === 'string' && out.data.apiKeyHint !== '') {
      out.data.apiKeyHint = '<hint>';
    }
  }
  return out;
}

/** `GET /api/ai/models` 无 Key 时的失败形状：只比较 ok / status / error 是否存在，不比较错误文案。 */
function canonicalModelsBody(body) {
  if (!isPlainObject(body)) return body;
  const out = { ok: body.ok };
  if (body.status !== undefined) out.status = body.status;
  if ('error' in body) out.error = typeof body.error === 'string' ? '<error>' : body.error;
  if ('models' in body) out.models = body.models;
  return out;
}

/** 智能体静态字段（排除随插件数据变化的 total / enabled 统计）。 */
function staticSkillTarget(target) {
  if (!isPlainObject(target)) return target;
  const out = {};
  for (const key of ['id', 'name', 'kind', 'short', 'color', 'description', 'group', 'source']) {
    if (key in target) out[key] = target[key];
  }
  return out;
}

function coreSkillTargets(body) {
  const targets = isPlainObject(body) && isPlainObject(body.data) && Array.isArray(body.data.targets)
    ? body.data.targets
    : [];
  return targets.filter((t) => isPlainObject(t) && t.source === 'core').map(staticSkillTarget);
}

/** 从技能库响应里找出本次安装的技能（TS/Rust id 均带 `<userId>:` 命名空间）。 */
function findInstalledSkill(body, rawId) {
  const skills = isPlainObject(body) && isPlainObject(body.data) && Array.isArray(body.data.skills)
    ? body.data.skills
    : [];
  return skills.find((s) => isPlainObject(s)
    && (s.name === rawId || (typeof s.id === 'string' && s.id.endsWith(`:${rawId}`)))) ?? null;
}

function parseSseFrames(text) {
  const frames = [];
  for (const block of String(text).split('\n\n')) {
    const line = block.split('\n').find((l) => l.startsWith('data:'));
    if (!line) continue;
    try {
      frames.push(JSON.parse(line.slice(5).trim()));
    } catch {
      /* 忽略解析不了的帧 */
    }
  }
  return frames;
}

/**
 * SSE 归一化：只比较响应头类别、帧序列的「种类」与首帧内容。
 * 错误帧的 message 文案按形状处理（统一成 `<msg>`），首帧（agent 身份帧）完整比较。
 */
function canonicalSse(result) {
  const contentType = (result.contentType ?? '').startsWith('text/event-stream')
    ? 'text/event-stream'
    : (result.contentType ?? '');
  const frames = parseSseFrames(result.raw ?? '');
  return {
    contentType,
    frameKinds: frames.map((f) => (f && f.error === true ? 'error' : f && f.done === true ? 'done' : 'data')),
    firstFrame: frames.length > 0 ? stableStringify(frames[0]) : null,
  };
}

function sseStep(name, result) {
  if (result.error) return { name, error: result.error, status: result.status };
  return { name, status: result.status, body: canonicalSse(result) };
}

/**
 * POST 一个 SSE 端点，读取到首个 `{error:true}` / `{done:true}` 帧（或超时）后主动断开。
 * 不使用 response.text()：那会一直等到流结束，而这里恰恰要在读到有限字节后中止。
 */
async function readSse(port, pathname, options = {}) {
  const headers = {};
  if (options.projectId) headers['x-project-id'] = options.projectId;
  let body;
  if (options.body !== undefined) {
    headers['content-type'] = 'application/json';
    body = JSON.stringify(options.body);
  }
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), SSE_READ_TIMEOUT_MS);
  let status;
  let contentType = '';
  let raw = '';
  let reader = null;
  try {
    const response = await fetch(`http://127.0.0.1:${port}${pathname}`, {
      method: 'POST',
      headers,
      body,
      signal: controller.signal,
    });
    status = response.status;
    contentType = response.headers.get('content-type') ?? '';
    if (!response.body) return { status, contentType, raw };
    reader = response.body.getReader();
    const decoder = new TextDecoder();
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      raw += decoder.decode(value, { stream: true });
      if (/"error"\s*:\s*true/.test(raw) || /"done"\s*:\s*true/.test(raw)) break;
    }
    return { status, contentType, raw };
  } catch (error) {
    // 超时 abort（或服务端提前断开）时返回已读到的部分，交由比较逻辑判断。
    if (status === undefined) return { error: error?.message ?? String(error) };
    return { status, contentType, raw };
  } finally {
    clearTimeout(timer);
    if (reader) {
      try {
        await reader.cancel();
      } catch {
        /* 已关闭 */
      }
    }
  }
}

function entityScenarios() {
  return [
    {
      id: 'characters',
      create: () => ({
        name: 'Aster',
        aliases: ['Ash'],
        role: 'protagonist',
        tags: ['lead'],
      }),
      list: (pid) => `/api/characters/projects/${pid}`,
      detail: (id) => `/api/characters/${id}`,
    },
    {
      id: 'items',
      create: () => ({
        name: 'Ring',
        type: 'artifact',
        description: 'heirloom',
        tags: ['prop'],
      }),
      list: (pid) => `/api/items/projects/${pid}`,
      detail: (id) => `/api/items/${id}`,
    },
    {
      id: 'locations',
      create: () => ({
        name: 'Riverside',
        description: 'a small town',
        latitude: 12.5,
        longitude: 34.5,
        mapZoom: 3,
        world: 'main',
        tags: ['place'],
      }),
      list: (pid) => `/api/locations/projects/${pid}`,
      detail: (id) => `/api/locations/${id}`,
    },
    {
      id: 'events',
      create: () => ({
        title: 'Encounter',
        description: 'they meet',
        chapter: 1,
        participants: [],
        relatedItems: [],
        relatedLocations: [],
        consequences: [],
        tags: ['event'],
      }),
      list: (pid) => `/api/events/projects/${pid}`,
      detail: (id) => `/api/events/${id}`,
    },
    {
      id: 'foreshadows',
      create: () => ({
        description: 'Old scar',
        type: 'trauma',
        status: 'planted',
        seedChapter: 1,
        seedText: 'a scar',
        hints: [],
        relatedCharacters: [],
        relatedItems: [],
        relatedEvents: [],
        earmarks: [],
        tags: ['seed'],
      }),
      list: (pid) => `/api/foreshadows/projects/${pid}`,
      detail: (id) => `/api/foreshadows/${id}`,
    },
    {
      id: 'earmarks',
      needsChapter: true,
      create: (chapterId) => ({
        chapterId,
        type: 'possibility',
        description: 'maybe',
        outcome: 'unknown',
        probability: 50,
        relatedCharacters: [],
        relatedItems: [],
        tags: ['mark'],
      }),
      list: (pid) => `/api/earmarks/projects/${pid}`,
      detail: (id) => `/api/earmarks/${id}`,
    },
    {
      id: 'annotations',
      needsChapter: true,
      create: (chapterId) => ({
        chapterId,
        type: 'custom',
        startOffset: 0,
        endOffset: 4,
        selectedText: 'text',
        color: '#ffcc00',
        description: 'note',
      }),
      list: (pid) => `/api/annotations/projects/${pid}`,
      detail: (id) => `/api/annotations/${id}`,
    },
    {
      id: 'outline',
      create: () => ({
        type: 'act',
        title: 'Act One',
        description: 'opening',
        order: 1,
        linkedChapterIds: [],
        tags: ['structure'],
      }),
      list: (pid) => `/api/outline/projects/${pid}`,
      detail: (id) => `/api/outline/${id}`,
    },
    {
      id: 'timeline',
      create: () => ({
        title: 'Day One',
        description: 'begin',
        chapter: 1,
        timestamp: 'day-1',
        order: 1,
        characterIds: [],
        type: 'event',
        color: '#336699',
      }),
      list: (pid) => `/api/timeline/projects/${pid}`,
      detail: (id) => `/api/timeline/${id}`,
    },
    {
      id: 'notes',
      create: () => ({
        title: 'Note',
        content: 'remember this',
        tags: ['memo'],
        pinned: true,
      }),
      list: (pid) => `/api/notes/projects/${pid}`,
      detail: (id) => `/api/notes/${id}`,
    },
    {
      id: 'references',
      create: () => ({
        title: 'Reference',
        author: 'Anon',
        content: 'body',
        chapters: [{ title: 'One', content: 'first' }],
        currentChapter: 0,
        source: 'manual',
      }),
      list: (pid) => `/api/references/projects/${pid}`,
      detail: (id) => `/api/references/${id}`,
    },
    {
      id: 'snapshots',
      needsChapter: true,
      bodyProjectId: false,
      create: (chapterId) => ({
        chapterId,
        content: 'snapshot body',
        wordCount: 4,
        label: 'manual',
        auto: false,
      }),
      list: (pid, chapterId) => `/api/snapshots/chapters/${chapterId}`,
      detail: (id) => `/api/snapshots/${id}`,
    },
    {
      id: 'stats',
      needsChapter: true,
      hasDetail: false,
      // TS 的 WritingStats 对外不含 id（列表/创建都刻意省略），不能用 data.id 做后续读取
      hasId: false,
      create: (chapterId) => ({
        date: '2026-12-09',
        wordCount: 1234,
        chapterId,
        duration: 3600,
      }),
      list: (pid) => `/api/stats/projects/${pid}`,
      detail: () => null,
    },
    {
      id: 'credits',
      needsCharacter: true,
      create: (chapterId, characterId) => ({
        characterId,
        chapter: 1,
        type: 'gain',
        amount: 100,
        reason: 'reward',
        tags: [],
      }),
      list: (pid) => `/api/credits/projects/${pid}`,
      detail: (id) => `/api/credits/${id}`,
    },
  ];
}

async function runEntityScenario(api, spec) {
  const project = await createProject(api, `Parity ${spec.id}`);
  const projectId = project.body.data.id;

  let chapterId = null;
  if (spec.needsChapter) {
    const chapter = await createChapter(api, projectId, `${spec.id} chapter`);
    chapterId = chapter.body.data.id;
  }

  let characterId = null;
  if (spec.needsCharacter) {
    const character = assertStatus(await api.request('POST', '/api/characters', {
      projectId,
      body: { projectId, name: 'Credit Holder' },
    }), 201);
    characterId = character.body.data.id;
  }

  const body = spec.create(chapterId, characterId);
  if (spec.bodyProjectId !== false) body.projectId = projectId;

  const created = assertStatus(await api.request('POST', `/api/${spec.id}`, {
    projectId,
    body,
  }), 201);
  const id = created.body?.data?.id;
  if (spec.hasId !== false && (typeof id !== 'string' || id.length === 0)) {
    throw new Error(`${spec.id} 创建响应缺少 data.id: ${tail(JSON.stringify(created.body))}`);
  }

  const steps = [
    step(`${spec.id}.create`, created),
    step(`${spec.id}.list`, await api.request('GET', spec.list(projectId, chapterId), { projectId })),
  ];

  if (spec.hasDetail === false) {
    steps.push(skipped(`${spec.id}.detail`, 'TS/Rust 均无 GET /api/stats/:id（仅 DELETE），无详情可对拍'));
    steps.push(step(`${spec.id}.summary`, await api.request(
      'GET',
      `/api/${spec.id}/projects/${projectId}/summary`,
      { projectId },
    )));
  } else {
    steps.push(step(`${spec.id}.detail`, await api.request('GET', spec.detail(id), { projectId })));
  }
  return steps;
}

const scenarios = [
  {
    id: 'projects-chapters',
    async run(api) {
      const project = await createProject(api, 'Parity Project');
      const projectId = project.body.data.id;
      const steps = [step('projects.create', project)];

      steps.push(step('projects.list', await api.request('GET', '/api/projects')));
      steps.push(step('projects.detail', await api.request('GET', `/api/projects/${projectId}`)));
      steps.push(step('projects.update', await api.request('PUT', `/api/projects/${projectId}`, {
        body: { name: 'Parity Project Updated' },
      })));
      steps.push(step('projects.detail_missing', await api.request('GET', `/api/projects/${randomId()}`)));

      const chapter = await createChapter(api, projectId, 'Chapter One');
      const chapterId = chapter.body.data.id;
      steps.push(step('chapters.create', chapter));
      steps.push(step('chapters.list', await api.request(
        'GET',
        `/api/chapters/projects/${projectId}`,
        { projectId },
      )));
      steps.push(step('chapters.detail', await api.request('GET', `/api/chapters/${chapterId}`, { projectId })));
      steps.push(step('chapters.update', await api.request('PUT', `/api/chapters/${chapterId}`, {
        projectId,
        body: { title: 'Chapter One Updated', content: 'updated content' },
      })));
      steps.push(step('chapters.count', await api.request(
        'GET',
        `/api/chapters/projects/${projectId}/count`,
        { projectId },
      )));
      steps.push(step('chapters.list_missing_project', await api.request(
        'GET',
        `/api/chapters/projects/${randomId()}`,
      )));

      // ---- 回收站 / 还原 / 重排 / 硬删除 ----
      const secondChapter = await createChapter(api, projectId, 'Chapter Two');
      const secondId = secondChapter.body.data.id;
      steps.push(step('chapters.create_second', secondChapter));
      // 章节增删后应同步 projects.currentWordCount（两章各 3 字）。
      steps.push(step('projects.detail_after_chapters', await api.request(
        'GET',
        `/api/projects/${projectId}`,
      )));

      steps.push(step('chapters.soft_delete', await api.request('DELETE', `/api/chapters/${secondId}`, {
        projectId,
      })));
      steps.push(step('projects.detail_after_soft_delete', await api.request(
        'GET',
        `/api/projects/${projectId}`,
      )));
      steps.push(step('chapters.trash_list', await api.request(
        'GET',
        `/api/chapters/projects/${projectId}/trash`,
        { projectId },
      )));
      // 回收站中的章节详情应返回 404（「章节已在回收站」）。
      steps.push(step('chapters.detail_trashed', await api.request(
        'GET',
        `/api/chapters/${secondId}`,
        { projectId },
      )));
      steps.push(step('chapters.restore', await api.request('POST', `/api/chapters/${secondId}/restore`, {
        projectId,
      })));
      steps.push(step('projects.detail_after_restore', await api.request(
        'GET',
        `/api/projects/${projectId}`,
      )));
      // PUT 不存在章节 → upsert 创建，返回 201。
      steps.push(step('chapters.upsert_create', await api.request(
        'PUT',
        '/api/chapters/parity-upsert-chapter',
        { projectId, body: { title: 'Upserted Chapter' } },
      )));
      steps.push(step('chapters.reorder', await api.request('PUT', `/api/chapters/${chapterId}/reorder`, {
        projectId,
        body: { orderedIds: [secondId, chapterId] },
      })));
      // 列表在归一化时会排序，这里用详情比较 order 是否真正落库。
      steps.push(step('chapters.detail_after_reorder_second', await api.request(
        'GET',
        `/api/chapters/${secondId}`,
        { projectId },
      )));
      steps.push(step('chapters.detail_after_reorder_first', await api.request(
        'GET',
        `/api/chapters/${chapterId}`,
        { projectId },
      )));
      steps.push(step('chapters.soft_delete_for_hard', await api.request('DELETE', `/api/chapters/${secondId}`, {
        projectId,
      })));
      steps.push(step('chapters.hard_delete', await api.request(
        'DELETE',
        `/api/chapters/${secondId}?hard=true`,
        { projectId },
      )));
      steps.push(step('chapters.trash_after_hard', await api.request(
        'GET',
        `/api/chapters/projects/${projectId}/trash`,
        { projectId },
      )));

      return steps;
    },
  },
  {
    id: 'characters-locations-extras',
    async run(api) {
      const project = await createProject(api, 'Parity Extras');
      const projectId = project.body.data.id;
      const create = async (kind, id, body) => assertStatus(
        await api.request('POST', `/api/${kind}`, {
          projectId,
          body: { id, projectId, ...body },
        }),
        201,
      );
      const steps = [];

      // 自动合并：同名角色应合并为一个（主角色取 createdAt 较早者）。
      steps.push(step('characters.merge_similar.create_a', await create('characters', 'parity-char-a', {
        name: 'Aria', aliases: ['Ari'], chapters: [1], tags: ['lead'],
      })));
      steps.push(step('characters.merge_similar.create_b', await create('characters', 'parity-char-b', {
        name: 'Aria', aliases: ['Ary'], chapters: [2], tags: ['support'],
      })));
      steps.push(step('characters.merge_similar', await api.request(
        'POST',
        '/api/characters/merge-similar',
        { projectId },
      )));
      steps.push(step('characters.merge_similar.list', await api.request(
        'GET',
        `/api/characters/projects/${projectId}`,
        { projectId },
      )));

      // 手动合并：名字更长者为主动角色。
      steps.push(step('characters.manual_merge.create_a', await create('characters', 'parity-char-c', {
        name: 'Borin', aliases: [], chapters: [1], tags: [],
      })));
      steps.push(step('characters.manual_merge.create_b', await create('characters', 'parity-char-d', {
        name: 'Borin the Elder', aliases: ['Elder'], chapters: [2], tags: [],
      })));
      steps.push(step('characters.manual_merge', await api.request(
        'POST',
        '/api/characters/parity-char-c/merge/parity-char-d',
        { projectId, body: { deleteMerged: true } },
      )));
      steps.push(step('characters.manual_merge.list', await api.request(
        'GET',
        `/api/characters/projects/${projectId}`,
        { projectId },
      )));

      // 坐标分配依赖 location.id，使用固定 id 才能跨后端得到相同坐标。
      steps.push(step('locations.assign_coords.create_a', await create('locations', 'parity-loc-a', {
        name: 'North Gate', chapters: [1],
      })));
      steps.push(step('locations.assign_coords.create_b', await create('locations', 'parity-loc-b', {
        name: 'South Gate', chapters: [2],
      })));
      steps.push(step('locations.assign_coords', await api.request(
        'POST',
        '/api/locations/assign-coords',
        { projectId },
      )));
      steps.push(step('locations.assign_coords.list', await api.request(
        'GET',
        `/api/locations/projects/${projectId}`,
        { projectId },
      )));
      return steps;
    },
  },
  ...entityScenarios().map((spec) => ({
    id: spec.id,
    run: (api) => runEntityScenario(api, spec),
  })),

  // ---- AI：配置 / 模型（不访问真实外部 AI） ----
  // 两个后端都注入 OPENAI_BASE_URL=http://127.0.0.1:<空闲端口>/v1、OPENAI_API_KEY=''，
  // 因此出站请求只会落到本机一个没人监听的端口（ECONNREFUSED），绝不会打到真实服务商。
  {
    id: 'ai-config',
    async run(api) {
      const steps = [];
      const dummyBase = `http://127.0.0.1:${aiDummyPort}/v1`;

      const def = await api.request('GET', '/api/ai/config');
      steps.push(step('ai-config.get_default', def, { body: stabilizeAiConfigBody(def.body) }));

      const saved = await api.request('POST', '/api/ai/config', {
        body: {
          baseUrl: dummyBase,
          model: 'parity-model',
          provider: 'openai',
          apiKey: 'sk-parity-1234',
          temperature: 0.6,
          topP: 0.9,
        },
      });
      steps.push(step('ai-config.save_basic', saved, { body: stabilizeAiConfigBody(saved.body) }));

      const afterSave = await api.request('GET', '/api/ai/config');
      steps.push(step('ai-config.get_after_save', afterSave, { body: stabilizeAiConfigBody(afterSave.body) }));

      // 采样参数显式传 null = 清除该项（恢复服务商默认）。
      const samplingNull = await api.request('POST', '/api/ai/config', {
        body: { temperature: null, topP: null, frequencyPenalty: null, presencePenalty: null },
      });
      steps.push(step('ai-config.sampling_null', samplingNull, { body: stabilizeAiConfigBody(samplingNull.body) }));

      const afterSampling = await api.request('GET', '/api/ai/config');
      steps.push(step('ai-config.get_after_sampling_null', afterSampling, { body: stabilizeAiConfigBody(afterSampling.body) }));

      const cleared = await api.request('POST', '/api/ai/config', { body: { clearApiKey: true } });
      steps.push(step('ai-config.clear_api_key', cleared, { body: stabilizeAiConfigBody(cleared.body) }));

      const afterClear = await api.request('GET', '/api/ai/config');
      steps.push(step('ai-config.get_after_clear_key', afterClear, { body: stabilizeAiConfigBody(afterClear.body) }));

      // 保存期 SSRF 拦截：私网 IP 字面量，不做 DNS，必定本地拒绝。
      const ssrf = await api.request('POST', '/api/ai/config', {
        body: { baseUrl: 'http://192.168.1.10/v1' },
      });
      steps.push(step('ai-config.ssrf_block', ssrf));

      // 无 Key 的模型探测：构造 OpenAI 兼容 /models 请求，连接被拒后返回 {ok:false,error}。
      const models = await api.request('GET', '/api/ai/models');
      steps.push(step('ai-models.no_key', models, { body: canonicalModelsBody(models.body) }));

      return steps;
    },
  },

  // ---- AI：技能注册表 / 市场 / 库 / 智能体开关 ----
  {
    id: 'ai-skills',
    async run(api) {
      const steps = [];

      const skills = await api.request('GET', '/api/ai/skills');
      steps.push(step('ai-skills.skills_http', skills, { body: {} }));
      if (pluginSkillsActive) {
        // 插件就绪时比较完整注册表：展示元数据来自同一份插件代码，
        // id 由 normalize 掩码、数组排序后比较，语义应完全一致。
        steps.push(step('ai-skills.skills_content', skills));
      } else {
        steps.push(skipped(
          'ai-skills.skills_content',
          pluginContentSkipReason(
            'TS 内置插件在运行时注册技能（本机 22 项），Rust 未启用插件宿主（PLUGIN_HOST_DISABLE=1）；内容取决于插件执行环境，跳过内容比较',
          ),
        ));
      }

      const market = await api.request('GET', '/api/ai/skill-market');
      steps.push(step('ai-skills.market', market));

      const lib0 = await api.request('GET', '/api/ai/skill-library');
      steps.push(step('ai-skills.library_http', lib0, { body: {} }));
      if (pluginSkillsActive) {
        // 首次访问时两侧都会把插件注册表种入 skill_library（builtin）。
        // 比较完整基线：skills / byCategory / orphans。
        steps.push(step('ai-skills.library_baseline', lib0));
      } else {
        steps.push(skipped(
          'ai-skills.library_baseline',
          pluginContentSkipReason(
            'TS 首次访问会把插件注册表种入 skill_library（22 条 builtin），Rust 未启用插件宿主（0 条）；跳过基线内容比较',
          ),
        ));
      }

      const installed = await api.request('POST', '/api/ai/skill-library/install', {
        body: {
          id: AI_SKILL_RAW_ID,
          name: AI_SKILL_RAW_ID,
          description: 'parity probe skill',
          category: 'agent',
          ownerAgent: 'plot-designer',
          systemPrompt: 'parity prompt',
          contextKeys: ['outline'],
        },
      });
      steps.push(step('ai-skills.install', installed));
      const installedId = installed.body?.data?.id;
      if (typeof installedId !== 'string' || installedId.length === 0) {
        throw new Error(`技能安装未返回 data.id: ${tail(JSON.stringify(installed.body), 400)}`);
      }

      // 列表内容只取本次安装的条目，避免插件内置技能数量差异污染对比。
      const lib1 = await api.request('GET', '/api/ai/skill-library');
      steps.push(step('ai-skills.library_installed_item', lib1, {
        body: { item: findInstalledSkill(lib1.body, AI_SKILL_RAW_ID) },
      }));

      const targets = await api.request('GET', '/api/ai/skill-targets');
      steps.push(step('ai-skills.targets_core', targets, {
        body: { targets: coreSkillTargets(targets.body) },
      }));
      if (pluginSkillsActive) {
        // 完整智能体清单：包含插件声明的 agent 及 total/enabled 统计。
        steps.push(step('ai-skills.targets_counts', targets));
      } else {
        steps.push(skipped(
          'ai-skills.targets_counts',
          pluginContentSkipReason(
            '各 agent 的 total/enabled 统计包含插件注册并种入的技能；Rust 未启用插件宿主，计数不可比',
          ),
        ));
      }

      const detail = await api.request('GET', '/api/ai/skill-targets/plot-designer');
      steps.push(step('ai-skills.target_detail', detail, {
        body: { target: staticSkillTarget(detail.body?.data?.target ?? null) },
      }));
      if (pluginSkillsActive) {
        // 完整详情：target 统计 + 该 agent 名下技能（含 enabled/configured）。
        steps.push(step('ai-skills.target_detail_skills', detail));
      } else {
        steps.push(skipped(
          'ai-skills.target_detail_skills',
          pluginContentSkipReason(
            '该 agent 名下的技能由插件内置技能构成（TS 有 / Rust 无），技能清单不可比',
          ),
        ));
      }

      const unknown = await api.request('GET', '/api/ai/skill-targets/not-an-agent');
      steps.push(step('ai-skills.target_unknown', unknown));

      const toggle = await api.request('PUT', '/api/ai/skill-targets/plot-designer/toggle', {
        body: { skillId: installedId, enabled: true },
      });
      steps.push(step('ai-skills.toggle', toggle));

      const toggleMissing = await api.request('PUT', '/api/ai/skill-targets/plot-designer/toggle', {
        body: { enabled: true },
      });
      steps.push(step('ai-skills.toggle_missing_skill', toggleMissing));

      const toggleAll = await api.request('PUT', '/api/ai/skill-targets/plot-designer/toggle-all', {
        body: { enabled: true },
      });
      steps.push(step('ai-skills.toggle_all', toggleAll, {
        body: { agentId: toggleAll.body?.data?.agentId, enabled: toggleAll.body?.data?.enabled },
      }));
      if (pluginSkillsActive) {
        // 插件就绪后 count 应一致：该 agent 名下内置技能 + 本次安装的技能。
        steps.push(step('ai-skills.toggle_all_count', toggleAll));
      } else {
        steps.push(skipped(
          'ai-skills.toggle_all_count',
          pluginContentSkipReason(
            'count 统计包含插件内置技能，Rust 未启用插件宿主时计数不可比；agentId/enabled 回显已比较',
          ),
        ));
      }

      const removed = await api.request('DELETE', `/api/ai/skill-library/${encodeURIComponent(installedId)}`);
      steps.push(step('ai-skills.delete', removed));

      const lib2 = await api.request('GET', '/api/ai/skill-library');
      steps.push(step('ai-skills.after_delete', lib2, {
        body: { present: Boolean(findInstalledSkill(lib2.body, AI_SKILL_RAW_ID)) },
      }));

      return steps;
    },
  },

  // ---- AI：无 Key / 无外部依赖的普通与 SSE 端点 ----
  {
    id: 'ai-chat',
    async run(api) {
      const steps = [];

      // 无 Key + 回环空端口：TS 走 fetch 失败 → 500 INTERNAL_ERROR；Rust 在客户端层直接拒绝 → 500 INTERNAL_ERROR。
      const chat = await api.request('POST', '/api/ai/chat', {
        body: { simple: true, userMessage: 'parity ping' },
      });
      steps.push(step('ai-chat.chat_no_key', chat));

      const gateway = await api.request('POST', '/api/ai/gateway', {
        body: { feature: 'chat', payload: { userMessage: 'parity ping' } },
      });
      steps.push(step('ai-chat.gateway_no_key', gateway));

      // ghost 是旁路能力：任何失败都静默降级为 200 + 空串。
      const ghost = await api.request('POST', '/api/ai/ghost', {
        body: { beforeText: '他推开门，' },
      });
      steps.push(step('ai-chat.ghost_silent', ghost));

      const project = await createProject(api, 'Parity AI Chat');
      const pid = project.body.data.id;
      steps.push(step('ai-chat.outline_project', project));

      // check-outline 不调用 AI，纯项目上下文检查。
      const outline = await api.request('POST', '/api/ai/check-outline', {
        projectId: pid,
        body: { projectId: pid },
      });
      steps.push(step('ai-chat.check_outline', outline));

      return steps;
    },
  },
  {
    id: 'ai-sse',
    async run(api) {
      const steps = [];

      const project = await createProject(api, 'Parity AI SSE');
      const pid = project.body.data.id;
      steps.push(step('ai-sse.project', project));

      // 首帧为 agent 身份帧；无 Key 时随后是 {error:true,message}。读到错误帧即主动断开。
      const chatStream = await readSse(api.port, '/api/ai/chat-stream', {
        body: { userMessage: 'parity ping' },
      });
      steps.push(sseStep('ai-sse.chat_stream', chatStream));

      const scanStream = await readSse(api.port, '/api/ai/scan-timeline-stream', {
        projectId: pid,
        body: {
          chapterContent: '第一章正文内容',
          chapterTitle: '第一章',
          chapterOrder: 1,
          projectName: 'Parity',
          projectId: pid,
        },
      });
      steps.push(sseStep('ai-sse.scan_timeline_stream', scanStream));

      const extractStream = await readSse(api.port, '/api/ai/extract-events-stream', {
        projectId: pid,
        body: {
          chapterContent: '第一章正文内容',
          chapterTitle: '第一章',
          chapterOrder: 1,
          keyword: '主角',
          projectId: pid,
        },
      });
      steps.push(sseStep('ai-sse.extract_events_stream', extractStream));

      return steps;
    },
  },
];

// ------------------------------------------------------------
// 表格输出
// ------------------------------------------------------------
function pad(value, width) {
  const text = String(value);
  if (text.length >= width) return text;
  return text + ' '.repeat(width - text.length);
}

function printTable(rows) {
  const statusWidth = 6;
  const scenarioWidth = Math.min(24, Math.max(8, ...rows.map((r) => r.scenario.length)));
  const stepWidth = Math.min(32, Math.max(8, ...rows.map((r) => r.step.length)));
  const header = `${pad('STATUS', statusWidth)}  ${pad('SCENARIO', scenarioWidth)}  ${pad('STEP', stepWidth)}  DETAIL`;
  log('');
  log(header);
  log('-'.repeat(Math.min(header.length + 40, 160)));
  for (const row of rows) {
    const detail = row.detail.length > 160 ? `${row.detail.slice(0, 157)}...` : row.detail;
    log(`${pad(row.status, statusWidth)}  ${pad(row.scenario, scenarioWidth)}  ${pad(row.step, stepWidth)}  ${detail}`);
  }
  log('');
}

// ------------------------------------------------------------
// 主流程
// ------------------------------------------------------------
async function main() {
  log('[parity] TS / Rust API 对拍');
  log(`[parity] repo: ${repoRoot}`);
  log(`[parity] TS  : http://127.0.0.1:${TS_PORT}  entry=${path.relative(repoRoot, TS_ENTRY)}`);
  log(`[parity] Rust: http://127.0.0.1:${RUST_PORT}  bin=${path.relative(repoRoot, RUST_BIN)}`);
  log(`[parity] 临时数据: ${tempRoot}`);

  // ---- 插件模式探测：显式开启且找得到 Bun 才启用，任何失败都安全回退 ----
  if (WITH_PLUGINS_REQUESTED) {
    bunBin = resolveBunBin();
    if (!bunBin) {
      pluginsEnabled = false;
      pluginSkillsInactiveDetail = '未找到 Bun（BUN_BIN / PATH / ~/.poc-tools/bun 均不可用）';
      err('[parity] WARN: PARITY_WITH_PLUGINS=1 但未找到 Bun，回退到无插件模式（技能内容仍 SKIP）');
    } else {
      try {
        pluginHostPort = await pickFreePort(
          PLUGIN_HOST_PORT_START,
          new Set([TS_PORT, RUST_PORT]),
        );
        pluginsEnabled = true;
        log(`[parity] 插件模式: 开启  Bun=${bunBin}`);
        log(`[parity] 插件 sidecar: http://127.0.0.1:${pluginHostPort}  PLUGINS_ROOT=${path.relative(repoRoot, PLUGINS_ROOT)}`);
      } catch (error) {
        pluginsEnabled = false;
        pluginSkillsInactiveDetail = `插件 sidecar 端口不可用：${error.message}`;
        err(`[parity] WARN: ${pluginSkillsInactiveDetail}，回退到无插件模式`);
      }
    }
  } else {
    log('[parity] 插件模式: 关闭（设置 PARITY_WITH_PLUGINS=1 可对拍插件技能内容）');
  }

  if (!fs.existsSync(TS_ENTRY)) {
    err(`[parity] SKIP: TS 入口不存在，无法对拍：${TS_ENTRY}`);
    return 2;
  }
  if (!fs.existsSync(RUST_BIN)) {
    err(`[parity] 找不到 Rust 二进制：${RUST_BIN}`);
    err('先运行：cargo build --manifest-path apps/server-rs/Cargo.toml -p novel-server-rs');
    return 1;
  }

  for (const [label, port] of [['TS', TS_PORT], ['Rust', RUST_PORT]]) {
    if (!(await isPortFree(port))) {
      err(`[parity] ${label} 端口 ${port} 已被占用，请设置 PARITY_${label === 'TS' ? 'TS' : 'RUST'}_PORT 换一个端口`);
      return 1;
    }
  }

  // 为 AI 场景挑选一个「确定无人监听」的本机端口：
  // SSRF 守卫默认放行回环地址，而该端口没有服务，出站请求会立刻 ECONNREFUSED。
  while (!(await isPortFree(aiDummyPort))) aiDummyPort += 1;
  log(`[parity] AI 出站空端口: 127.0.0.1:${aiDummyPort}（无 Key、无外部依赖）`);

  // 强制覆盖 AI 相关环境变量：清空 Key，baseUrl 指向本机空端口，避免误调真实服务商。
  // NO_PROXY 确保本机回环请求不被系统代理接管（reqwest 默认读取代理环境变量）。
  const noProxy = [process.env.NO_PROXY, process.env.no_proxy, '127.0.0.1', 'localhost']
    .filter(Boolean)
    .join(',');
  const aiEnv = {
    OPENAI_API_KEY: '',
    OPENAI_BASE_URL: `http://127.0.0.1:${aiDummyPort}/v1`,
    OPENAI_MODEL: 'gpt-4-turbo',
    OLLAMA_BASE_URL: '',
    OLLAMA_MODEL: '',
    CUSTOM_AI_BASE_URL: '',
    CUSTOM_AI_API_KEY: '',
    CUSTOM_AI_MODEL: '',
    AI_PROVIDER: 'openai',
    AI_SSRF_DISABLE: '',
    AI_SSRF_ALLOW_PRIVATE: '',
    AI_SSRF_ALLOW_LOOPBACK: '',
    NO_PROXY: noProxy,
    no_proxy: noProxy,
  };

  const tsEnv = {
    ...process.env,
    ...aiEnv,
    PORT: String(TS_PORT),
    HOST: '127.0.0.1',
    NODE_ENV: 'test',
    DB_PATH: path.join(tsDataDir, 'novelmuse.db'),
    // TS 与 Rust sidecar 必须扫描同一份插件目录，避免环境里残留的
    // PLUGINS_ROOT / PLUGINS_DIR 让两侧加载不同插件。
    PLUGINS_ROOT,
  };
  const rustEnv = {
    ...process.env,
    ...aiEnv,
    PORT: String(RUST_PORT),
    HOST: '127.0.0.1',
    DB_PATH: path.join(rustDataDir, 'novelmuse.db'),
    MIGRATIONS_DIR,
    PLUGINS_ROOT,
  };
  if (pluginsEnabled) {
    // 不设 PLUGIN_HOST_DISABLE；显式给独立端口与 Bun 路径。
    // 清空 PLUGIN_HOST_URL/CMD，确保 Rust 走自己的 Supervisor，而不是外部宿主。
    Object.assign(rustEnv, {
      PLUGIN_HOST_DISABLE: '',
      PLUGIN_HOST_URL: '',
      PLUGIN_HOST_CMD: '',
      BUN_BIN: bunBin,
      PLUGIN_HOST_PORT: String(pluginHostPort),
      PLUGIN_HOST_READY_TIMEOUT_SECS: '30',
    });
  } else {
    rustEnv.PLUGIN_HOST_DISABLE = '1';
  }

  tsServer = spawnServer('TS', process.execPath, ['--import', 'tsx', TS_ENTRY], tsEnv);
  rustServer = spawnServer('Rust', RUST_BIN, [], rustEnv);

  // ---- TS 就绪（不可用 => 整体 SKIP，退出码 2）----
  log('[parity] 等待 TS /api/health ...');
  try {
    await waitForHealth(tsServer, TS_PORT);
    log('[parity] TS ready');
  } catch (error) {
    err(`[parity] SKIP: TS 后端不可用，无法对拍。\n${error.message}`);
    await stopServer(tsServer);
    await stopServer(rustServer);
    return 2;
  }

  // ---- Rust 就绪（失败 => FAIL，退出码 1）----
  log('[parity] 等待 Rust /api/health ...');
  try {
    await waitForHealth(rustServer, RUST_PORT);
    log('[parity] Rust ready');
  } catch (error) {
    err(`[parity] FAIL: Rust 后端不可用。\n${error.message}`);
    await stopServer(tsServer);
    await stopServer(rustServer);
    return 1;
  }

  const tsApi = createApi('TS', TS_PORT, (id) => tsProjectDbIds.add(id));
  const rustApi = createApi('Rust', RUST_PORT);

  // 插件模式：等 Rust 技能桥接（经 sidecar `/internal/ai/skills`）返回非空，
  // 再开始技能场景；否则注册表尚未加载完成会把内容比较误判为 DIFF。
  if (pluginsEnabled) {
    log(`[parity] 等待 Rust 技能桥接（/api/ai/skills 非空，上限 ${SKILL_READY_TIMEOUT_MS}ms）...`);
    const bridge = await waitForSkillBridge(rustApi, SKILL_READY_TIMEOUT_MS);
    if (bridge.ok) {
      pluginSkillsActive = true;
      log(`[parity] Rust 技能桥接就绪：${bridge.count} 项技能`);
    } else {
      pluginSkillsInactiveDetail = `等待 ${SKILL_READY_TIMEOUT_MS}ms 后 /api/ai/skills 仍为空（${bridge.detail}）`;
      err(`[parity] WARN: Rust 技能桥接未就绪，5 个技能内容场景将 SKIP：${pluginSkillsInactiveDetail}`);
    }
  }

  const rows = [];
  const presenceWarnings = new Set();
  let diffCount = 0;
  let passCount = 0;
  let skipCount = 0;
  let errorCount = 0;

  for (const scenario of scenarios) {
    let tsSteps;
    let rustSteps;
    try {
      tsSteps = await scenario.run(tsApi);
    } catch (error) {
      errorCount += 1;
      rows.push({ status: 'DIFF', scenario: scenario.id, step: 'TS 执行', detail: error.message });
      diffCount += 1;
      continue;
    }
    try {
      rustSteps = await scenario.run(rustApi);
    } catch (error) {
      errorCount += 1;
      rows.push({ status: 'DIFF', scenario: scenario.id, step: 'Rust 执行', detail: error.message });
      diffCount += 1;
      continue;
    }

    const tsByName = new Map(tsSteps.map((s) => [s.name, s]));
    const rustByName = new Map(rustSteps.map((s) => [s.name, s]));
    const names = [...new Set([...tsSteps.map((s) => s.name), ...rustSteps.map((s) => s.name)])];
    for (const name of names) {
      const tsStep = tsByName.get(name) ?? { name, error: 'TS 未执行该步骤' };
      const rustStep = rustByName.get(name) ?? { name, error: 'Rust 未执行该步骤' };
      const result = compareStep(tsStep, rustStep);
      if (result.status === 'PASS') passCount += 1;
      else if (result.status === 'SKIP') skipCount += 1;
      else diffCount += 1;

      if (result.status === 'PASS' && !tsStep.skip && !rustStep.skip) {
        const collected = [];
        collectNullMissing(tsStep.body, rustStep.body, `$${name}`, collected);
        for (const item of collected) presenceWarnings.add(item);
      }
      rows.push({ status: result.status, scenario: scenario.id, step: name, detail: result.detail });
    }
  }

  printTable(rows);

  if (presenceWarnings.size > 0) {
    log('[parity] 字段存在性提示（一边 null、另一边缺失；默认按语义等价处理，不计为 DIFF）：');
    log('          如需把它们计为 DIFF，设置 PARITY_STRICT_PRESENCE=1');
    const samples = [...presenceWarnings];
    for (const item of samples.slice(0, 60)) log(`  - ${item}`);
    if (samples.length > 60) log(`  ... 共 ${samples.length} 处`);
    log('');
  }

  log(`[parity] 汇总：PASS=${passCount}  DIFF=${diffCount}  SKIP=${skipCount}`);
  if (errorCount > 0) log(`[parity] 场景执行错误：${errorCount}`);

  // 正常结束：优雅关闭两个进程，再清理临时数据
  await stopServer(tsServer);
  await stopServer(rustServer);
  cleanupSync();

  return diffCount === 0 ? 0 : 1;
}

let exitCode;
try {
  exitCode = await main();
} catch (error) {
  err(`[parity] 脚本异常：${error?.stack ?? error}`);
  exitCode = 1;
} finally {
  cleanupSync();
}
process.exit(exitCode ?? 1);

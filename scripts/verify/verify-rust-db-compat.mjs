#!/usr/bin/env node
// Rust / TS 后端 SQLite 时间戳兼容性验证。
//
// 背景：TS 后端使用 Drizzle `integer(..., { mode: 'timestamp' })`，SQLite 里存
// Unix **秒**；API 层再转成毫秒返回。Rust 必须保持同样的库格式，否则两套后端
// 无法读写同一份用户数据。
//
// 流程：
//   1) 启动 TS 后端，创建项目 + 章节，记录 API 返回的毫秒时间戳；
//   2) 直接读 SQLite，断言库里是秒；
//   3) 把 TS 生成的库拷给 Rust（主库 + 项目库），启动 Rust，读取同一份数据，
//      断言 API 时间戳恢复为毫秒、内容一致；
//   4) 通过 Rust 新建章节，直接读库断言仍写秒。
//
// 用法：
//   node scripts/verify/verify-rust-db-compat.mjs
// 环境变量：
//   RUST_SERVER_BIN   Rust 二进制（默认 target/debug/novel-server-rs[.exe]）
//   COMPAT_KEEP_DATA=1 保留临时目录
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');
const isWin = process.platform === 'win32';
const rustBin = process.env.RUST_SERVER_BIN
  ?? path.join(repoRoot, 'apps', 'server-rs', 'target', 'debug', isWin ? 'novel-server-rs.exe' : 'novel-server-rs');
const tsEntry = path.join(repoRoot, 'apps', 'server', 'src', 'index.ts');
const migrationsDir = path.join(repoRoot, 'packages', 'db', 'drizzle');
const keepData = process.env.COMPAT_KEEP_DATA === '1';

const tsPort = Number(process.env.COMPAT_TS_PORT ?? 39131);
const rustPort = Number(process.env.COMPAT_RUST_PORT ?? 39132);
const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'novelmuse-db-compat-'));
const tsDir = path.join(tempRoot, 'ts');
const rustDir = path.join(tempRoot, 'rust');
const rustProjects = path.join(rustDir, 'projects');
fs.mkdirSync(tsDir, { recursive: true });
fs.mkdirSync(rustProjects, { recursive: true });

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const nowMs = () => Date.now();
const nowSec = () => Math.floor(Date.now() / 1000);

let tsChild = null;
let rustChild = null;
const tsOutput = [];
const rustOutput = [];
let tsProjectId = null;

function attachOutput(child, sink) {
  child.stdout.on('data', (chunk) => sink.push(chunk.toString()));
  child.stderr.on('data', (chunk) => sink.push(chunk.toString()));
}

function tail(lines) {
  return lines.join('').slice(-3000);
}

async function waitFor(url, child, output) {
  for (let i = 0; i < 300; i += 1) {
    if (child.exitCode !== null) {
      throw new Error(`进程提前退出 code=${child.exitCode}\n${tail(output)}`);
    }
    try {
      const response = await fetch(url);
      if (response.status === 200) return;
    } catch {
      /* 尚未监听 */
    }
    await sleep(200);
  }
  throw new Error(`等待 ${url} 超时\n${tail(output)}`);
}

async function api(base, method, pathname, { projectId, body } = {}) {
  const headers = {};
  if (projectId) headers['x-project-id'] = projectId;
  let payload;
  if (body !== undefined) {
    headers['content-type'] = 'application/json';
    payload = JSON.stringify(body);
  }
  const response = await fetch(`${base}${pathname}`, { method, headers, body: payload });
  const text = await response.text();
  let parsed = null;
  try { parsed = JSON.parse(text); } catch { parsed = text; }
  return { status: response.status, body: parsed };
}

function assertStatus(result, expected, label) {
  if (result.status !== expected) {
    throw new Error(`${label}: 期望 ${expected}，实际 ${result.status} ${JSON.stringify(result.body)}`);
  }
  return result.body?.data;
}

async function stop(child) {
  if (!child || child.exitCode !== null) return;
  try { child.stdin.write('novelmuse:shutdown\n'); } catch { /* ignore */ }
  for (let i = 0; i < 100; i += 1) {
    if (child.exitCode !== null) return;
    await sleep(100);
  }
  if (isWin) spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
  else child.kill('SIGKILL');
  await sleep(500);
}

/** 拷贝 SQLite 主文件及 -wal/-shm 侧车文件。 */
function copyWithSidecars(sourceDb, targetDb) {
  for (const suffix of ['', '-wal', '-shm']) {
    const source = `${sourceDb}${suffix}`;
    if (fs.existsSync(source)) fs.copyFileSync(source, `${targetDb}${suffix}`);
  }
}

function assertMs(value, label) {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    throw new Error(`${label}: 不是数字（${JSON.stringify(value)}）`);
  }
  if (value < 1_000_000_000_000) {
    throw new Error(`${label}: 看起来是秒而不是毫秒（${value}）`);
  }
  if (Math.abs(value - nowMs()) > 15 * 60 * 1000) {
    throw new Error(`${label}: 与当前时间偏差过大（${value} vs ${nowMs()}）`);
  }
}

function assertSec(value, label) {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    throw new Error(`${label}: 不是数字（${JSON.stringify(value)}）`);
  }
  if (value >= 1_000_000_000_000) {
    throw new Error(`${label}: 库里应是秒，实际是毫秒（${value}）`);
  }
  if (Math.abs(value - nowSec()) > 15 * 60) {
    throw new Error(`${label}: 与当前时间偏差过大（${value} vs ${nowSec()}）`);
  }
}

async function main() {
  const Database = (await import('better-sqlite3')).default;
  if (!fs.existsSync(rustBin)) {
    throw new Error(`找不到 Rust 二进制：${rustBin}\n先运行：cargo build -p novel-server-rs`);
  }

  const baseTs = `http://127.0.0.1:${tsPort}`;
  tsChild = spawn(process.execPath, ['--import', 'tsx', tsEntry], {
    cwd: repoRoot,
    env: {
      ...process.env,
      HOST: '127.0.0.1',
      PORT: String(tsPort),
      DB_PATH: path.join(tsDir, 'novelmuse.db'),
      MIGRATIONS_DIR: migrationsDir,
    },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  attachOutput(tsChild, tsOutput);
  await waitFor(`${baseTs}/api/health`, tsChild, tsOutput);

  const project = assertStatus(await api(baseTs, 'POST', '/api/projects', {
    body: { name: 'DB Compat', mode: 'manual' },
  }), 201, 'TS projects.create');
  tsProjectId = project.id;
  const chapter = assertStatus(await api(baseTs, 'POST', '/api/chapters', {
    projectId: tsProjectId,
    body: { projectId: tsProjectId, title: '第一章', content: '<p>你好世界</p>', wordCount: 4 },
  }), 201, 'TS chapters.create');
  assertMs(project.createdAt, 'TS 项目 createdAt');
  assertMs(chapter.createdAt, 'TS 章节 createdAt');

  // TS 的项目库固定写到仓库 data/projects（与 DB_PATH 无关）。
  const tsProjectDb = path.join(repoRoot, 'data', 'projects', `${tsProjectId}.db`);
  if (!fs.existsSync(tsProjectDb)) {
    throw new Error(`TS 未生成项目库：${tsProjectDb}`);
  }
  await stop(tsChild);

  const tsMainDb = path.join(tsDir, 'novelmuse.db');
  const rawMain = new Database(tsMainDb, { readonly: true });
  const rawProjectRow = rawMain
    .prepare('SELECT created_at, updated_at FROM projects WHERE id = ?')
    .get(tsProjectId);
  rawMain.close();
  assertSec(rawProjectRow.created_at, 'TS 主库 projects.created_at');

  const rawProject = new Database(tsProjectDb, { readonly: true });
  const rawChapterRow = rawProject
    .prepare('SELECT created_at, updated_at FROM chapters WHERE id = ?')
    .get(chapter.id);
  rawProject.close();
  assertSec(rawChapterRow.created_at, 'TS 项目库 chapters.created_at');

  // 把同一份数据交给 Rust：主库 + 项目库目录结构（含 WAL 侧车）。
  copyWithSidecars(tsMainDb, path.join(rustDir, 'novelmuse.db'));
  copyWithSidecars(tsProjectDb, path.join(rustProjects, `${tsProjectId}.db`));

  const baseRust = `http://127.0.0.1:${rustPort}`;
  rustChild = spawn(rustBin, [], {
    cwd: repoRoot,
    env: {
      ...process.env,
      HOST: '127.0.0.1',
      PORT: String(rustPort),
      DB_PATH: path.join(rustDir, 'novelmuse.db'),
      MIGRATIONS_DIR: migrationsDir,
      PLUGIN_HOST_DISABLE: '1',
    },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  attachOutput(rustChild, rustOutput);
  await waitFor(`${baseRust}/api/health`, rustChild, rustOutput);

  const projects = assertStatus(
    await api(baseRust, 'GET', '/api/projects'),
    200,
    'Rust projects.list',
  );
  const readProject = projects.find((item) => item.id === tsProjectId);
  if (!readProject) throw new Error('Rust 未读到 TS 创建的项目');
  if (readProject.name !== 'DB Compat') throw new Error('Rust 读到的项目名称不一致');
  assertMs(readProject.createdAt, 'Rust 读取 TS 项目 createdAt');

  const readChapter = assertStatus(
    await api(baseRust, 'GET', `/api/chapters/${chapter.id}`, { projectId: tsProjectId }),
    200,
    'Rust chapters.detail',
  );
  if (readChapter.content !== '<p>你好世界</p>') {
    throw new Error('Rust 读到的章节内容不一致');
  }
  assertMs(readChapter.createdAt, 'Rust 读取 TS 章节 createdAt');

  // Rust 新建章节后，库内仍必须是秒。
  const newChapter = assertStatus(await api(baseRust, 'POST', '/api/chapters', {
    projectId: tsProjectId,
    body: { projectId: tsProjectId, title: '第二章', content: 'rust', wordCount: 4 },
  }), 201, 'Rust chapters.create');
  assertMs(newChapter.createdAt, 'Rust API 返回的 createdAt');
  await stop(rustChild);

  const rawRust = new Database(path.join(rustProjects, `${tsProjectId}.db`), { readonly: true });
  const rawRustChapter = rawRust
    .prepare('SELECT created_at FROM chapters WHERE id = ?')
    .get(newChapter.id);
  rawRust.close();
  assertSec(rawRustChapter.created_at, 'Rust 项目库 chapters.created_at');

  console.log('[verify-rust-db-compat] PASS：DB 存秒、API 返回毫秒，TS/Rust 可互通');
}

let exitCode = 1;
try {
  await main();
  exitCode = 0;
} catch (error) {
  console.error(`[verify-rust-db-compat] FAIL: ${error.message}`);
  if (tsOutput.length) console.error(`--- TS ---\n${tail(tsOutput)}`);
  if (rustOutput.length) console.error(`--- Rust ---\n${tail(rustOutput)}`);
} finally {
  await stop(tsChild);
  await stop(rustChild);
  if (tsProjectId) {
    for (const suffix of ['', '-wal', '-shm', '-journal']) {
      fs.rmSync(path.join(repoRoot, 'data', 'projects', `${tsProjectId}.db${suffix}`), { force: true });
    }
  }
  if (!keepData) fs.rmSync(tempRoot, { recursive: true, force: true });
  else console.log(`[verify-rust-db-compat] 临时目录保留：${tempRoot}`);
}
process.exit(exitCode);

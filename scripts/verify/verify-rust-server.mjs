#!/usr/bin/env node
// Rust 后端冒烟：health → 创建项目 → 创建章节 → 列表回读。
// 用法：先构建 apps/server-rs，再 node scripts/verify/verify-rust-server.mjs
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');
const isWin = process.platform === 'win32';
const bin = process.env.RUST_SERVER_BIN
  ?? path.join(repoRoot, 'apps', 'server-rs', 'target', 'debug', isWin ? 'novel-server-rs.exe' : 'novel-server-rs');
const dataDir = process.env.RUST_VERIFY_DIR
  ?? path.join(repoRoot, '.tmp', 'rust-verify');
const port = Number(process.env.RUST_VERIFY_PORT ?? 3825);

if (!fs.existsSync(bin)) {
  console.error(`[verify-rust] 找不到二进制：${bin}\n先运行：cd apps/server-rs && cargo build -p novel-server-rs`);
  process.exit(1);
}

fs.rmSync(dataDir, { recursive: true, force: true });
fs.mkdirSync(dataDir, { recursive: true });

const child = spawn(bin, [], {
  cwd: repoRoot,
  env: {
    ...process.env,
    HOST: '127.0.0.1',
    PORT: String(port),
    DB_PATH: path.join(dataDir, 'novelmuse.db'),
    MIGRATIONS_DIR: path.join(repoRoot, 'packages', 'db', 'drizzle'),
  },
  // stdin 保留给优雅关闭协议（同时结束 Rust 与它拉起的插件 sidecar）。
  stdio: ['pipe', 'pipe', 'pipe'],
});

let output = '';
child.stdout.on('data', (chunk) => { output += chunk; });
child.stderr.on('data', (chunk) => { output += chunk; });

let exited = false;
child.on('exit', (code) => {
  exited = true;
  if (code !== 0) console.error(`[verify-rust] server 退出 code=${code}`);
});

const base = `http://127.0.0.1:${port}`;

async function request(pathname, init) {
  const response = await fetch(`${base}${pathname}`, init);
  const text = await response.text();
  let body = null;
  try { body = JSON.parse(text); } catch { body = text; }
  return { status: response.status, body };
}

async function waitForHealth() {
  for (let i = 0; i < 240; i += 1) {
    if (exited) throw new Error(`server 提前退出\n${output}`);
    try {
      const result = await request('/api/health');
      if (result.status === 200) return result.body;
    } catch { /* not ready */ }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error(`等待 /api/health 超时\n${output}`);
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

async function stopServer() {
  if (exited) return;
  try { child.stdin.write('novelmuse:shutdown\n'); } catch { /* ignore */ }
  for (let i = 0; i < 100; i += 1) {
    if (exited) return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  // 兜底：强杀整个进程树（含 sidecar），避免管道保持 Node 进程不退出。
  if (isWin) {
    spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
  } else {
    child.kill('SIGKILL');
  }
  await new Promise((resolve) => setTimeout(resolve, 500));
}

try {
  const health = await waitForHealth();
  assert(health.status === 'ok', `health.status=${health.status}`);
  assert(health.database === 'connected', `health.database=${health.database}`);
  console.log('[verify-rust] health ok');

  const createdProject = await request('/api/projects', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'Rust verify project' }),
  });
  assert(createdProject.status === 201, `创建项目 HTTP ${createdProject.status}`);
  const projectId = createdProject.body?.data?.id;
  assert(typeof projectId === 'string' && projectId.length > 0, '创建项目缺少 id');

  const createdChapter = await request('/api/chapters', {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-project-id': projectId },
    body: JSON.stringify({ projectId, title: 'Rust verify chapter', content: 'hello' }),
  });
  assert(createdChapter.status === 201, `创建章节 HTTP ${createdChapter.status}`);
  assert(createdChapter.body?.data?.projectId === projectId, '章节 projectId 不匹配');

  // API 合同：时间戳返回毫秒（库内存秒由 verify:rust:db-compat 单独验证）。
  const chapterCreatedAt = createdChapter.body?.data?.createdAt;
  assert(
    typeof chapterCreatedAt === 'number' && Math.abs(chapterCreatedAt - Date.now()) < 5 * 60 * 1000,
    `章节 createdAt 应为毫秒级当前时间，实际 ${chapterCreatedAt}`,
  );

  const list = await request(`/api/chapters/projects/${projectId}`, {
    headers: { 'x-project-id': projectId },
  });
  assert(list.status === 200, `章节列表 HTTP ${list.status}`);
  assert(Array.isArray(list.body?.data) && list.body.data.length === 1, '章节列表应为 1 条');

  // 未注册的 /api/* 必须是 404 JSON，不能被 SPA fallback 吞成 200 HTML。
  const unknownApi = await request('/api/__definitely_missing__');
  assert(unknownApi.status === 404, `未知 API 期望 404，实际 ${unknownApi.status}`);
  assert(unknownApi.body?.error?.code === 'NOT_FOUND', `未知 API 错误形状异常: ${JSON.stringify(unknownApi.body)}`);

  // 删除项目应同时清理项目库文件。
  const projectDbPath = path.join(dataDir, 'projects', `${projectId}.db`);
  assert(fs.existsSync(projectDbPath), `删除前项目库不存在: ${projectDbPath}`);
  const deleted = await request(`/api/projects/${projectId}`, { method: 'DELETE' });
  assert(deleted.status === 200, `删除项目 HTTP ${deleted.status}`);
  assert(deleted.body?.data?.success === true, `删除项目响应应为 {success:true}: ${JSON.stringify(deleted.body)}`);
  assert(!fs.existsSync(projectDbPath), `删除后项目库仍残留: ${projectDbPath}`);

  console.log('[verify-rust] projects/chapters ok');
  console.log('[verify-rust] PASS');
} catch (error) {
  console.error('[verify-rust] FAIL:', error.message);
  console.error(output.slice(-4000));
  process.exitCode = 1;
} finally {
  await stopServer();
}

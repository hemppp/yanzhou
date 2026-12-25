#!/usr/bin/env node
// 前端数据层 → Rust 后端端到端联调。
//
// ★ 适用范围：旧 React 前端（apps/web）的回归测试；不覆盖 apps/web-rs。
//
// 启动 Rust server（托管 apps/web/dist），再用 vitest 运行
// apps/web/src/test/rustBackend.e2e.test.ts —— 该测试导入的是 UI 实际使用的
// @novel-plugins/data-core 服务层（ApiClient / X-Project-Id / {data} 解包），
// 不是直接 curl。
//
// 用法：先构建 Rust server 与 web dist，再运行
//   node scripts/verify/verify-ui-e2e.mjs
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');
const isWin = process.platform === 'win32';
const bin = process.env.RUST_SERVER_BIN
  ?? path.join(repoRoot, 'apps', 'server-rs', 'target', 'debug', isWin ? 'novel-server-rs.exe' : 'novel-server-rs');
const webDist = path.join(repoRoot, 'apps', 'web', 'dist');
const dataDir = process.env.RUST_VERIFY_DIR
  ?? path.join(repoRoot, '.tmp', 'rust-ui-e2e');
const port = Number(process.env.RUST_VERIFY_PORT ?? 3832);
const vitest = path.join(repoRoot, 'node_modules', 'vitest', 'vitest.mjs');

if (!fs.existsSync(bin)) {
  console.error(`[verify-ui-e2e] 找不到二进制：${bin}\n先运行：cd apps/server-rs && cargo build -p novel-server-rs`);
  process.exit(1);
}
if (!fs.existsSync(path.join(webDist, 'index.html'))) {
  console.error(`[verify-ui-e2e] 缺少前端构建产物：${webDist}\n先运行：corepack pnpm --filter @novel/web build`);
  process.exit(1);
}
if (!fs.existsSync(vitest)) {
  console.error(`[verify-ui-e2e] 找不到 vitest：${vitest}\n先运行：corepack pnpm install`);
  process.exit(1);
}

/** 解析 Bun：显式 BUN_BIN → PATH → 本机常用安装目录。 */
function resolveBunBin() {
  const explicit = process.env.BUN_BIN?.trim();
  if (explicit) return explicit;
  for (const dir of (process.env.PATH ?? '').split(path.delimiter)) {
    if (!dir) continue;
    const candidate = path.join(dir, isWin ? 'bun.exe' : 'bun');
    if (fs.existsSync(candidate)) return candidate;
  }
  const fallback = path.join(os.homedir(), '.poc-tools', 'bun', isWin ? 'bun.exe' : 'bun');
  return fs.existsSync(fallback) ? fallback : null;
}

fs.rmSync(dataDir, { recursive: true, force: true });
fs.mkdirSync(dataDir, { recursive: true });

const bunBin = resolveBunBin();
const child = spawn(bin, [], {
  cwd: repoRoot,
  env: {
    ...process.env,
    HOST: '127.0.0.1',
    PORT: String(port),
    DB_PATH: path.join(dataDir, 'novelmuse.db'),
    MIGRATIONS_DIR: path.join(repoRoot, 'packages', 'db', 'drizzle'),
    WEB_DIST_PATH: webDist,
    ...(bunBin ? { BUN_BIN: bunBin } : {}),
  },
  stdio: ['pipe', 'pipe', 'pipe'],
});

let output = '';
child.stdout.on('data', (chunk) => { output += chunk; });
child.stderr.on('data', (chunk) => { output += chunk; });

let exited = false;
child.on('exit', (code) => {
  exited = true;
  if (code !== 0) console.error(`[verify-ui-e2e] server 退出 code=${code}`);
});

const base = `http://127.0.0.1:${port}`;

async function waitForHealth() {
  for (let i = 0; i < 240; i += 1) {
    if (exited) throw new Error(`server 提前退出\n${output}`);
    try {
      const response = await fetch(`${base}/api/health`);
      if (response.status === 200) return;
    } catch { /* not ready */ }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error(`等待 /api/health 超时\n${output}`);
}

function runVitest() {
  const testFile = path.join('src', 'test', 'rustBackend.e2e.test.ts');
  return new Promise((resolve) => {
    const runner = spawn(process.execPath, [vitest, 'run', testFile], {
      cwd: path.join(repoRoot, 'apps', 'web'),
      env: {
        ...process.env,
        VITE_API_BASE_URL: `${base}/api`,
        RUST_E2E_BASE_URL: base,
      },
      stdio: 'inherit',
    });
    runner.on('exit', (code) => resolve(code ?? 1));
  });
}

async function stopServer() {
  if (exited) return;
  // 与其它 verify 脚本一致：先走 stdin 优雅关闭，超时再强杀进程树。
  try { child.stdin.write('novelmuse:shutdown\n'); } catch { /* ignore */ }
  for (let i = 0; i < 40; i += 1) {
    if (exited) return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  if (isWin) {
    spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
  } else {
    child.kill('SIGKILL');
  }
  await new Promise((resolve) => setTimeout(resolve, 500));
}

async function assertStaticHosting() {
  for (const pathname of ['/', '/settings']) {
    const response = await fetch(`${base}${pathname}`);
    const type = response.headers.get('content-type') ?? '';
    if (response.status !== 200 || !type.includes('text/html')) {
      throw new Error(`${pathname} 静态托管异常：HTTP ${response.status} ${type}`);
    }
  }
  // 未知 /api/* 不能被 SPA fallback 吞成 200 HTML。
  const unknown = await fetch(`${base}/api/__definitely_missing__`);
  const body = await unknown.json().catch(() => null);
  if (unknown.status !== 404 || body?.error?.code !== 'NOT_FOUND') {
    throw new Error(`未知 API 应为 404 JSON，实际 ${unknown.status} ${JSON.stringify(body)}`);
  }
}

let exitCode = 1;
try {
  await waitForHealth();
  await assertStaticHosting();
  console.log('[verify-ui-e2e] health/static/API 404 ok，开始运行前端数据层测试');
  exitCode = await runVitest();
  console.log(exitCode === 0 ? '[verify-ui-e2e] PASS' : `[verify-ui-e2e] FAIL (vitest exit ${exitCode})`);
  if (exitCode !== 0) console.error(output.slice(-4000));
} catch (error) {
  console.error('[verify-ui-e2e] FAIL:', error.message);
  console.error(output.slice(-4000));
} finally {
  await stopServer();
  fs.rmSync(dataDir, { recursive: true, force: true });
}

process.exit(exitCode);

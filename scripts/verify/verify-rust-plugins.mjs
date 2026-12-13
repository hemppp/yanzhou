#!/usr/bin/env node
// Rust 后端插件 sidecar 冒烟：
// 1) server 启动时自动拉起 Bun sidecar；
// 2) /api/plugins 经 Rust 反代返回 200；
// 3) stdin 关闭协议同时结束 server 与 sidecar。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');
const isWin = process.platform === 'win32';
const bin = process.env.RUST_SERVER_BIN
  ?? path.join(repoRoot, 'apps', 'server-rs', 'target', 'debug', isWin ? 'novel-server-rs.exe' : 'novel-server-rs');
const dataDir = process.env.RUST_VERIFY_DIR
  ?? path.join(repoRoot, '.tmp', 'rust-plugins-verify');
const port = Number(process.env.RUST_VERIFY_PORT ?? 3826);
const sidecarPort = Number(process.env.RUST_VERIFY_SIDECAR_PORT ?? 3827);

if (!fs.existsSync(bin)) {
  console.error(`[verify-rust-plugins] 找不到二进制：${bin}\n先运行：cargo build -p novel-server-rs`);
  process.exit(1);
}

fs.rmSync(dataDir, { recursive: true, force: true });
fs.mkdirSync(dataDir, { recursive: true });

/** 解析 Bun：显式 BUN_BIN → PATH → 本机常用安装目录（与 parity 脚本一致）。 */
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

const bunBin = resolveBunBin();

const child = spawn(bin, [], {
  cwd: repoRoot,
  env: {
    ...process.env,
    HOST: '127.0.0.1',
    PORT: String(port),
    PLUGIN_HOST_PORT: String(sidecarPort),
    ...(bunBin ? { BUN_BIN: bunBin } : {}),
    DB_PATH: path.join(dataDir, 'novelmuse.db'),
    MIGRATIONS_DIR: path.join(repoRoot, 'packages', 'db', 'drizzle'),
  },
  stdio: ['pipe', 'pipe', 'pipe'],
});

let output = '';
child.stdout.on('data', (chunk) => { output += chunk; });
child.stderr.on('data', (chunk) => { output += chunk; });

const exitPromise = new Promise((resolve) => {
  child.on('exit', (code, signal) => resolve({ code, signal }));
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
  for (let i = 0; i < 600; i += 1) {
    if (child.exitCode !== null) throw new Error(`server 提前退出\n${output}`);
    try {
      const result = await request('/api/health');
      if (result.status === 200) return result;
    } catch {
      // 尚未监听
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`等待 /api/health 超时\n${output}`);
}

try {
  const health = await waitForHealth();
  if (health.body?.status !== 'ok') throw new Error(`health 非 ok: ${JSON.stringify(health.body)}`);
  // sidecar 的插件状态应透传到宿主 /api/health（与 TS 一致，供前端插件管理使用）。
  if (!Array.isArray(health.body?.plugins) || health.body.plugins.length === 0) {
    throw new Error(`health.plugins 应为非空数组: ${JSON.stringify(health.body?.plugins)}`);
  }
  console.log(`[verify-rust-plugins] health ok（${health.body.plugins.length} 个插件状态）`);

  // 宿主本身不提供插件列表接口，插件各自注册 /api/plugins/{id}。
  // 这里断言请求确实到达 sidecar：未配置时 Rust 返回 503，到达上游则是 404。
  const plugins = await request('/api/plugins');
  if (plugins.status !== 404) {
    throw new Error(`/api/plugins 期望上游 404（证明代理可达），实际 ${plugins.status}: ${JSON.stringify(plugins.body)}`);
  }
  console.log('[verify-rust-plugins] reverse proxy reachable (upstream 404)');

  // Settings 插件管理页直接依赖这组路由，必须由 Rust 代理到 sidecar。
  const manager = await request('/api/plugin-manager');
  if (manager.status !== 200 || !Array.isArray(manager.body?.plugins)) {
    throw new Error(`/api/plugin-manager 期望 200 + plugins 数组，实际 ${manager.status}: ${JSON.stringify(manager.body)}`);
  }
  if (!manager.body.plugins.some((plugin) => plugin.id === 'novel.plugin-manager')) {
    throw new Error('插件管理器未挂载（列表缺少 novel.plugin-manager）');
  }
  const deps = await request('/api/plugin-manager/deps');
  if (deps.status !== 200 || !deps.body?.deps) {
    throw new Error(`/api/plugin-manager/deps 期望 200 + deps，实际 ${deps.status}: ${JSON.stringify(deps.body)}`);
  }
  console.log(`[verify-rust-plugins] plugin-manager ok（${manager.body.plugins.length} 个插件）`);

  if (!output.includes('插件 sidecar 已就绪')) {
    throw new Error(`未发现 sidecar 就绪日志\n${output}`);
  }
  console.log('[verify-rust-plugins] sidecar ready');

  child.stdin.write('novelmuse:shutdown\n');
  const exited = await Promise.race([
    exitPromise,
    new Promise((resolve) => setTimeout(() => resolve(null), 15000)),
  ]);
  if (!exited) throw new Error(`server 未在 15s 内退出\n${output}`);
  if (exited.code !== 0 && exited.code !== null) {
    throw new Error(`server 退出码 ${exited.code}\n${output}`);
  }
  const sidecarStillUp = await fetch(`http://127.0.0.1:${sidecarPort}/api/health`)
    .then(() => true)
    .catch(() => false);
  if (sidecarStillUp) throw new Error('server 退出后 sidecar 仍在监听或端口被占用');
  console.log('[verify-rust-plugins] graceful shutdown ok (sidecar stopped)');
  console.log('[verify-rust-plugins] PASS');
} catch (error) {
  console.error(`[verify-rust-plugins] FAIL: ${error.message}`);
  child.kill();
  process.exitCode = 1;
} finally {
  setTimeout(() => process.exit(process.exitCode ?? 0), 500);
}

#!/usr/bin/env node
// Rust/WASM 前端（apps/web-rs）托管冒烟：
//   health → 静态 index / wasm / SPA 回退 → 项目 CRUD。
//
// 用法（先构建 web-rs 与 Rust server）：
//   node apps/web-rs/build.mjs
//   node scripts/verify/verify-web-rs.mjs
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');
const isWin = process.platform === 'win32';
const bin = process.env.RUST_SERVER_BIN
  ?? path.join(repoRoot, 'apps', 'server-rs', 'target', 'debug', isWin ? 'novel-server-rs.exe' : 'novel-server-rs');
const dist = path.join(repoRoot, 'apps', 'web-rs', 'dist');
const dataDir = process.env.WEB_RS_VERIFY_DIR ?? path.join(repoRoot, '.tmp', 'web-rs-verify');
// 3836 被人工对比用的 React 实例占用过，换到 3837 避免撞端口。
const port = Number(process.env.WEB_RS_VERIFY_PORT ?? 3837);

if (!fs.existsSync(bin)) {
  console.error(`[verify-web-rs] 找不到 Rust server：${bin}`);
  process.exit(1);
}
if (!fs.existsSync(path.join(dist, 'index.html'))) {
  console.error(`[verify-web-rs] 缺少 web-rs 构建产物：${dist}\n先运行：node apps/web-rs/build.mjs`);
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
    WEB_DIST_PATH: dist,
    PLUGIN_HOST_DISABLE: '1',
  },
  stdio: ['pipe', 'pipe', 'pipe'],
});

let output = '';
child.stdout.on('data', (chunk) => { output += chunk; });
child.stderr.on('data', (chunk) => { output += chunk; });

let exited = false;
child.on('exit', () => { exited = true; });

const base = `http://127.0.0.1:${port}`;

async function request(pathname, init) {
  const response = await fetch(`${base}${pathname}`, init);
  const text = await response.text();
  let body = null;
  try { body = JSON.parse(text); } catch { body = text; }
  return { status: response.status, type: response.headers.get('content-type') ?? '', body, text };
}

async function waitForHealth() {
  for (let i = 0; i < 240; i += 1) {
    if (exited) throw new Error(`server 提前退出\n${output}`);
    try {
      const result = await request('/api/health');
      if (result.status === 200) return;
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
  if (isWin) {
    spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
  } else {
    child.kill('SIGKILL');
  }
  await new Promise((resolve) => setTimeout(resolve, 500));
}

try {
  await waitForHealth();
  console.log('[verify-web-rs] health ok');

  const index = await request('/');
  assert(index.status === 200 && index.type.includes('text/html'), `index 异常：${index.status} ${index.type}`);
  assert(index.text.includes('novel_web_rs.js'), 'index 未引用 wasm-bindgen 产物');

  for (const [pathname, typePart] of [
    ['/pkg/novel_web_rs.js', 'javascript'],
    ['/pkg/novel_web_rs_bg.wasm', 'application/wasm'],
    ['/assets/nm-engine.js', 'javascript'],
    ['/assets/nm-engine.css', 'css'],
    ['/assets/web-rs-tailwind.css', 'css'],
  ]) {
    const asset = await request(pathname);
    assert(asset.status === 200, `${pathname} HTTP ${asset.status}`);
    assert(asset.type.includes(typePart), `${pathname} content-type=${asset.type}`);
  }

  const spa = await request('/bookshelf');
  assert(spa.status === 200 && spa.type.includes('text/html'), `/bookshelf SPA 回退异常：${spa.status}`);

  // 深层路由的 SPA 回退必须是同一份 index，且 WASM 入口用绝对路径
  // （相对路径会解析成 /project/pkg/...，被回退成 HTML，模块 MIME 校验失败）。
  const deep = await request('/project/00000000-0000-0000-0000-000000000000/abc');
  assert(deep.status === 200 && deep.type.includes('text/html'), `深层路由回退异常：${deep.status}`);
  assert(
    deep.text.includes("from '/pkg/novel_web_rs.js'"),
    '深层路由 index 的 WASM 入口不是绝对路径',
  );
  assert(index.text.includes('Content-Security-Policy'), 'index 缺少 CSP');
  assert(index.text.includes('wasm-unsafe-eval'), 'CSP 未允许 wasm-unsafe-eval');
  assert(index.text.includes('nm-engine.js'), 'index 未引用编辑器引擎');

  const created = await request('/api/projects', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'web-rs verify' }),
  });
  assert(created.status === 201, `创建项目 HTTP ${created.status}`);
  const projectId = created.body?.data?.id;
  assert(typeof projectId === 'string' && projectId.length > 0, '创建项目缺少 id');

  const list = await request('/api/projects');
  assert(list.status === 200, `项目列表 HTTP ${list.status}`);
  assert(list.body?.data?.some((p) => p.id === projectId), '项目列表未包含新建项目');

  const deleted = await request(`/api/projects/${projectId}`, { method: 'DELETE' });
  assert(deleted.status === 200 && deleted.body?.data?.success === true, '删除项目响应异常');

  // ---- 会员体系已移除：/api/license 不再存在 ----
  const license = await request('/api/license');
  assert(license.status === 404, `会员接口应已移除，实际 HTTP ${license.status}`);

  // ---- 扫榜（Rust 侧直连，不依赖 Bun sidecar） ----
  const sources = await request('/api/ai/bookscan/sources');
  assert(sources.status === 200, `/api/ai/bookscan/sources HTTP ${sources.status}`);
  const ids = (sources.body?.data?.sources ?? []).map((source) => source.id);
  for (const expected of ['jjwxc', 'fanqie', 'qimao', 'qidian']) {
    assert(ids.includes(expected), `书源缺少 ${expected}`);
  }

  console.log('[verify-web-rs] static assets + SPA fallback + project CRUD ok');
  console.log('[verify-web-rs] membership removed + bookscan ok');
  console.log('[verify-web-rs] PASS');
} catch (error) {
  console.error('[verify-web-rs] FAIL:', error.message);
  console.error(output.slice(-4000));
  process.exitCode = 1;
} finally {
  await stopServer();
  fs.rmSync(dataDir, { recursive: true, force: true });
}

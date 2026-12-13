// ============================================================
// 砚舟动态插件 sidecar（Bun）—— Rust server 的插件兼容层
//
// 背景：现有插件是 TypeScript + Cordis + Hono，运行时从磁盘动态 import。
// Rust 全量替换前由本进程继续承载它们；Rust server 通过 `/api/plugins/*`
// 反向代理把请求转到这里（见 crates/plugin-host）。
//
// 本文件只做「最小装配」：
//   - 复用 apps/server/src/plugin/{host,builtin,local-scanner,kv-service}.ts
//   - 复用 @novel/db / 本地用户引导（插件路由默认鉴权 + 插件 KV 需要）
//   - 只启动 Cordis 宿主；不启动桌面端静态资源、不注册进程级业务定时器
//
// 为什么没有直接 import apps/server/src/index.ts：
//   该入口是「完整 TS 后端」——会初始化代理、数据库迁移、章节回收站定时器、
//   20+ 内置业务模块和退出协议，并固定监听 PORT。sidecar 只需要插件宿主，
//   引进来会把整套业务再起一遍。因此这里抽取最小启动逻辑，复用其装配函数。
//
// 运行方式（Bun）：
//   C:/.../bun.exe apps/server-rs/sidecar/plugin-host.ts
//
// 环境变量：
//   PLUGIN_HOST_PORT  监听端口，默认 3780
//   PLUGIN_HOST_BIND  绑定地址，默认 127.0.0.1（设为 0.0.0.0 才对外）
//   PLUGINS_ROOT      插件根目录（含 manual/auto/shared/local），默认仓库 apps/plugins
//   DB_PATH           主库路径（与 Rust server 共用；插件 KV / 项目库 / 鉴权需要）
//   HOST_MODE         all（默认）/ manual / auto，沿用现有插件宿主语义
//
// 内部只读端点（Rust 宿主专用，不对外）：
//   GET /internal/ai/skills
//     → { skills: listSkillMetas(), defs: getAllSkills(), targets: listSkillTargets() }
//   其中 `skills` 是 GET /api/ai/skills 的展示元数据，`defs` 供 Rust
//   `ensureSeeded()` 种入技能库（含 systemPrompt / ownerAgent），
//   `targets` 含插件声明的智能体。该路由是精确匹配，不影响 /api/* 与健康检查。
//   POST /internal/plugins/mount
//     入参 { id, name, description, path }，调用宿主 addPluginEntry 即时挂载
//     Rust create_plugin 刚写入 <plugins_root>/local/<id>/ 的插件，返回 { ok, error? }。
//
// 关闭协议：父进程向 stdin 写一行 `novelmuse:shutdown\n`（与桌面端一致），
//   或发送 SIGINT/SIGTERM；收到后 dispose Cordis 宿主、落盘关库、退出。
// ============================================================

// ★ 必须最先求值：加载仓库根 .env（与 apps/server/src/index.ts 同语义）。
//   ESM 按 import 顺序执行，故本行先于下面所有模块的顶层代码。
import '../../server/src/env.js';

import { existsSync, readFileSync } from 'fs';
import { dirname, join, resolve, sep } from 'path';
import { closeAllProjectDbs, closeDatabase, initDatabase } from '../../../packages/db/src/index.ts';
import { BUILTIN_PLUGINS } from '../../server/src/plugin/builtin.js';
import { createServerPluginHost, normalizeHostMode } from '../../server/src/plugin/host.js';
import { createPluginManagerEntry } from '../../server/src/plugin/manager.js';
import { createSqliteKvService } from '../../server/src/plugin/kv-service.js';
import {
  LOCAL_PLUGINS_DIR,
  localEntryFromMeta,
  scanLocalPluginsDetailed,
  type LocalPluginMeta,
} from '../../server/src/plugin/local-scanner.js';
import { initProxy } from '../../server/src/lib/proxy-agent.js';
import { ensureLocalUser } from '../../server/src/services/local-user-service.js';
import { getAllSkills, listSkillMetas } from '../../server/src/ai/agents/skills.js';
import { listSkillTargets } from '../../server/src/ai/agents/skill-targets.js';

const DEFAULT_PORT = 3780;

// ------------------------------------------------------------
// stdout/stderr 断管守卫（与 apps/server/src/index.ts 同款）
// 父进程（Rust server）退出后管道断开，console.* 抛出的 EPIPE 若不吞掉
// 会升级成 uncaughtException，进而与异常处理器形成自激循环。
// ------------------------------------------------------------
let stdioBroken = false;
const onStdioError = (): void => {
  stdioBroken = true;
};
process.stdout.on('error', onStdioError);
process.stderr.on('error', onStdioError);

function readPort(): number {
  const raw = process.env.PLUGIN_HOST_PORT;
  if (raw === undefined || raw.trim() === '') return DEFAULT_PORT;
  const port = Number(raw);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error(`PLUGIN_HOST_PORT 非法（期望 1-65535 的整数，收到 "${raw}"）`);
  }
  return port;
}

const port = readPort();
const bindHost = process.env.PLUGIN_HOST_BIND === '0.0.0.0' ? '0.0.0.0' : '127.0.0.1';
const hostMode = normalizeHostMode(process.env.HOST_MODE);
const kv = createSqliteKvService();
const host = createServerPluginHost({ kv, hostMode });

// ------------------------------------------------------------
// 内部只读端点：GET /internal/ai/skills
//
// Rust 宿主据此桥接 `ctx.ai.skills.register` 的运行时注册表：
//   - skills : listSkillMetas() —— GET /api/ai/skills 的展示元数据
//   - defs   : getAllSkills()   —— 技能库种子（systemPrompt / ownerAgent）
//   - targets: listSkillTargets() —— 含插件声明的智能体
//
// 用 webServer 的 **exact** 路由注册：精确匹配 /internal/ai/skills，
// 排在 /api 前缀与 fallback 之前，不改变 /api/plugins/* 与 /api/health 行为。
// ------------------------------------------------------------
interface InternalWebServer {
  register(route: {
    kind: 'exact';
    path: string;
    handler: (req: import('http').IncomingMessage, res: import('http').ServerResponse) => void | Promise<void>;
  }): () => void;
}

function registerInternalSkillsRoute(): void {
  const webServer = (host.ctx as unknown as { webServer?: InternalWebServer }).webServer;
  if (!webServer || typeof webServer.register !== 'function') {
    throw new Error('webServer 服务不可用，无法注册内部技能端点');
  }
  webServer.register({
    kind: 'exact',
    path: '/internal/ai/skills',
    handler(req, res) {
      if (req.method !== 'GET' && req.method !== 'HEAD') {
        res.writeHead(405, { 'content-type': 'application/json; charset=utf-8', allow: 'GET, HEAD' });
        res.end(JSON.stringify({ error: { code: 'METHOD_NOT_ALLOWED', message: '该端点只读' } }));
        return;
      }
      let body: string;
      try {
        body = JSON.stringify({
          skills: listSkillMetas(),
          defs: Object.values(getAllSkills()),
          targets: listSkillTargets(),
        });
      } catch (err) {
        res.writeHead(500, { 'content-type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({
          error: {
            code: 'INTERNAL_ERROR',
            message: err instanceof Error ? err.message : String(err),
          },
        }));
        return;
      }
      res.writeHead(200, {
        'content-type': 'application/json; charset=utf-8',
        'cache-control': 'no-store',
        'content-length': Buffer.byteLength(body),
      });
      if (req.method === 'HEAD') {
        res.end();
        return;
      }
      res.end(body);
    },
  });
}

// ------------------------------------------------------------
// 内部端点：POST /internal/plugins/mount
//
// Rust `create_plugin` 工具把插件文件写入 `<plugins_root>/local/<id>/` 后，
// 调用本端点请求宿主即时挂载（对应 TS 的 `host.addPluginEntry(localEntryFromMeta(meta))`）。
//
// 入参（JSON）：
//   { id, name, description, path }   // path = 插件目录的绝对路径
// 出参（JSON）：
//   { ok: true } | { ok: false, error: string }
//
// 安全：path 必须是 `<plugins_root>/local/` 下的一级子目录（与 create_plugin
// 写入位置一致），id 必须为反向域名风格且与 plugin.json 一致。
// 该端点与 `/internal/ai/skills` 一样用 webServer 的 exact 路由注册，
// 不影响 /api/* 与健康检查。
// ------------------------------------------------------------
const INTERNAL_PLUGIN_ID_PATTERN = /^[a-z0-9]+(\.[a-z0-9]+)+$/;
const MAX_MOUNT_BODY_BYTES = 1_000_000;

function sendJson(
  res: import('http').ServerResponse,
  status: number,
  payload: unknown,
  extraHeaders: Record<string, string> = {},
): void {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    'content-type': 'application/json; charset=utf-8',
    'cache-control': 'no-store',
    'content-length': Buffer.byteLength(body),
    ...extraHeaders,
  });
  res.end(body);
}

async function readMountBody(req: import('http').IncomingMessage): Promise<string> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = typeof chunk === 'string' ? Buffer.from(chunk) : (chunk as Buffer);
    total += buf.length;
    if (total > MAX_MOUNT_BODY_BYTES) {
      throw new Error('请求体过大');
    }
    chunks.push(buf);
  }
  return Buffer.concat(chunks).toString('utf8');
}

async function handlePluginMount(
  req: import('http').IncomingMessage,
  res: import('http').ServerResponse,
): Promise<void> {
  if (req.method !== 'POST') {
    sendJson(res, 405, { ok: false, error: '该端点只接受 POST' }, { allow: 'POST' });
    return;
  }

  let raw: string;
  try {
    raw = await readMountBody(req);
  } catch (err) {
    sendJson(res, 413, { ok: false, error: err instanceof Error ? err.message : String(err) });
    return;
  }

  let body: Record<string, unknown>;
  try {
    const parsed = JSON.parse(raw || '{}');
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      sendJson(res, 400, { ok: false, error: '请求体必须是 JSON 对象' });
      return;
    }
    body = parsed as Record<string, unknown>;
  } catch {
    sendJson(res, 400, { ok: false, error: '请求体不是合法 JSON' });
    return;
  }

  const rawPath = typeof body.path === 'string' ? body.path.trim() : '';
  if (!rawPath) {
    sendJson(res, 400, { ok: false, error: '缺少插件目录路径 path' });
    return;
  }

  // 路径边界：必须是 <plugins_root>/local 的一级子目录。
  const localRoot = resolve(LOCAL_PLUGINS_DIR);
  const dir = resolve(rawPath);
  if (dirname(dir) !== localRoot || !dir.startsWith(localRoot + sep)) {
    sendJson(res, 400, { ok: false, error: '插件路径非法（必须是 local 插件目录下的一级子目录）' });
    return;
  }

  const manifestPath = join(dir, 'plugin.json');
  if (!existsSync(manifestPath)) {
    sendJson(res, 400, { ok: false, error: 'plugin.json 不存在（插件文件未写入？）' });
    return;
  }

  let rawManifest: Record<string, unknown>;
  try {
    rawManifest = JSON.parse(readFileSync(manifestPath, 'utf-8')) as Record<string, unknown>;
  } catch (err) {
    sendJson(res, 400, {
      ok: false,
      error: `plugin.json 解析失败: ${err instanceof Error ? err.message : String(err)}`,
    });
    return;
  }

  const manifestId = typeof rawManifest.id === 'string' ? rawManifest.id : '';
  const bodyId = typeof body.id === 'string' ? body.id.trim() : '';
  const id = bodyId || manifestId;
  if (!id || !INTERNAL_PLUGIN_ID_PATTERN.test(id)) {
    sendJson(res, 400, { ok: false, error: `插件 id 非法: "${id}"` });
    return;
  }
  if (manifestId && manifestId !== id) {
    sendJson(res, 400, {
      ok: false,
      error: `插件 id 与 manifest 不一致: 请求 "${id}" / manifest "${manifestId}"`,
    });
    return;
  }

  const serverEntry =
    typeof rawManifest.serverEntry === 'string' ? rawManifest.serverEntry : './server/index.ts';
  const webEntry =
    typeof rawManifest.webEntry === 'string' ? rawManifest.webEntry : './web/index.tsx';
  const meta: LocalPluginMeta = {
    id,
    dir,
    parentDirName: 'local',
    mode: 'shared',
    rawManifest,
    serverEntry,
    webEntry,
  };

  try {
    const result = await host.addPluginEntry(localEntryFromMeta(meta));
    if (result.ok) {
      sendJson(res, 200, { ok: true });
    } else {
      sendJson(res, 200, { ok: false, error: result.error ?? '挂载失败' });
    }
  } catch (err) {
    sendJson(res, 200, {
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    });
  }
}

function registerInternalPluginMountRoute(): void {
  const webServer = (host.ctx as unknown as { webServer?: InternalWebServer }).webServer;
  if (!webServer || typeof webServer.register !== 'function') {
    throw new Error('webServer 服务不可用，无法注册内部插件挂载端点');
  }
  webServer.register({
    kind: 'exact',
    path: '/internal/plugins/mount',
    handler: handlePluginMount,
  });
}

// ------------------------------------------------------------
// 优雅关闭
// ------------------------------------------------------------
let shuttingDown = false;
async function closeGracefully(reason: string): Promise<void> {
  if (shuttingDown) return;
  shuttingDown = true;
  if (!stdioBroken) console.warn(`[plugin-host] 收到 ${reason}，正在关闭 Cordis 宿主...`);

  try {
    await host.dispose();
  } catch (err) {
    if (!stdioBroken) console.error('[plugin-host] 释放 Cordis 宿主失败:', err);
  }
  // sql.js 回退引擎下数据库仅在内存，必须显式关闭才能落盘。
  try {
    await Promise.race([
      closeAllProjectDbs(),
      new Promise<void>((_, reject) => setTimeout(() => reject(new Error('closeAllProjectDbs 超时')), 3000)),
    ]);
  } catch (err) {
    if (!stdioBroken) console.error('[plugin-host] 关闭项目库失败:', err);
  }
  try {
    await Promise.race([
      closeDatabase(),
      new Promise<void>((_, reject) => setTimeout(() => reject(new Error('closeDatabase 超时')), 3000)),
    ]);
  } catch (err) {
    if (!stdioBroken) console.error('[plugin-host] 关闭主库失败:', err);
  }
  process.exit(0);
}

process.on('SIGINT', () => void closeGracefully('SIGINT'));
process.on('SIGTERM', () => void closeGracefully('SIGTERM'));
process.on('uncaughtException', (err) => {
  if (!stdioBroken) console.error('[plugin-host] 未捕获异常（宿主继续运行）:', err);
});
process.on('unhandledRejection', (reason) => {
  if (!stdioBroken) console.error('[plugin-host] 未处理的 Promise 拒绝（宿主继续运行）:', reason);
});

// ------------------------------------------------------------
// stdin 控制通道（与 apps/server/src/index.ts 相同字面量）
// 仅在 stdin 不是 TTY（父进程 spawn 时 stdio[0]='pipe'）时启用，
// 不改变终端交互场景。
// ------------------------------------------------------------
if (process.stdin.isTTY !== true) {
  const SHUTDOWN_TOKEN = 'novelmuse:shutdown';
  let stdinBuf = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (chunk: string) => {
    stdinBuf += chunk;
    let nl = stdinBuf.indexOf('\n');
    while (nl !== -1) {
      const line = stdinBuf.slice(0, nl).trim();
      stdinBuf = stdinBuf.slice(nl + 1);
      if (line === SHUTDOWN_TOKEN) {
        void closeGracefully('stdin');
        return;
      }
      nl = stdinBuf.indexOf('\n');
    }
    if (stdinBuf.length > 4096) stdinBuf = '';
  });
  process.stdin.on('error', () => {
    /* stdin 提前关闭不影响服务运行 */
  });
  process.stdin.resume();
}

// ------------------------------------------------------------
// 启动
// ------------------------------------------------------------
(async () => {
  // 插件里的 AI 调用与 TS 后端一样需要代理；失败只告警，不阻断宿主。
  try {
    await initProxy();
  } catch (err) {
    if (!stdioBroken) console.warn('[plugin-host] 代理初始化失败（继续启动）:', err);
  }

  let dbReady = false;
  try {
    // 与 Rust server 共用 DB_PATH；插件 KV、项目库与 requireAuth 都依赖主库。
    await initDatabase(process.env.DB_PATH);
    await ensureLocalUser();
    dbReady = true;
  } catch (err) {
    // 降级启动：/api/health 会报 database: unavailable，插件路由会因鉴权失败返回 500。
    // 明确记录失败点，不伪造成功。
    if (!stdioBroken) console.error('[plugin-host] 数据库初始化失败（以降级模式启动）:', err);
  }

  // 持久化禁用清单（与 TS 后端同一个 KV key）
  const disabled = dbReady ? (kv.get<string[]>('novel.host', 'disabled-plugins') ?? []) : [];
  host.setInitialDisabled(disabled);

  // 本地插件扫描：安装门逐项校验，坏插件只被拒绝并上报，不影响其余插件。
  let scan: ReturnType<typeof scanLocalPluginsDetailed> = { entries: [], rejected: [] };
  try {
    scan = scanLocalPluginsDetailed();
  } catch (err) {
    if (!stdioBroken) console.error('[plugin-host] 本地插件扫描失败（跳过本地插件）:', err);
  }
  host.recordInstallRejections(
    scan.rejected.map((r) => ({ id: r.id, message: `${r.code}: ${r.message}` })),
  );

  // 与 TS 后端一致：内置条目 + 插件管理器 + 本地插件一起进安装门
  // （依赖排序/跳过语义不变）。插件管理器也以插件身份挂载，
  // 因此 `/api/plugin-manager/*` 与 `/api/plugins/*` 都由本进程提供。
  // 核心业务模块的 /api/* 路由在 sidecar 内也会注册，但 Rust 只代理
  // 上述两组插件路径，其余路径不会经由反向代理进入本进程。
  await host.mount([
    ...BUILTIN_PLUGINS,
    createPluginManagerEntry(() => host),
    ...scan.entries,
  ]);

  const started = await host.start({ port, host: bindHost });

  // 技能注册表已由 host.mount() 填好，start() 之后 webServer 才可用。
  try {
    registerInternalSkillsRoute();
  } catch (err) {
    // 内部端点失败不应影响插件宿主本身；Rust 侧会回退空数组并记录 warning。
    if (!stdioBroken) console.error('[plugin-host] 注册内部技能端点失败:', err);
  }

  // 内部动态挂载端点（Rust create_plugin 写入文件后调用）。
  try {
    registerInternalPluginMountRoute();
  } catch (err) {
    // 挂载端点失败时 create_plugin 会回退为「重启后自动加载」，不阻断宿主。
    if (!stdioBroken) console.error('[plugin-host] 注册内部插件挂载端点失败:', err);
  }

  if (!stdioBroken) {
    console.warn(
      `[plugin-host] ready → http://${bindHost}:${started.port}`
      + `（HOST_MODE=${hostMode}，本地插件 ${scan.entries.length} 个，拒绝 ${scan.rejected.length} 个）`,
    );
  }
})().catch((err) => {
  if (!stdioBroken) console.error('[plugin-host] 启动失败:', err);
  stdioBroken = true;
  process.exit(1);
});

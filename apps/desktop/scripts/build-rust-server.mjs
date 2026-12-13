#!/usr/bin/env node
/**
 * 把 Rust 后端二进制放进 electron-builder 的 extraResources 源目录：
 *
 *     <repo>/apps/server-rs/target/{release,debug}/novel-server-rs[.exe]
 *         → apps/desktop/payload/server-rs/novel-server-rs[.exe]
 *
 * 之后 electron-builder.yml / package.json 的 build.extraResources
 * `{ from: "payload/server-rs", to: "server-rs" }` 会把它投递到安装包的
 * `resources/server-rs/`，与主进程 rust-binary.ts 的打包态解析路径一致。
 *
 * 重要顺序：必须在本脚本**之前**运行 build-server-payload.mjs —— 后者会
 * `rmrf(payload)` 清空整个 payload 目录（含 server-rs/）。
 *
 * 用法：
 *     node apps/desktop/scripts/build-rust-server.mjs
 *     # 或按需指定：
 *     NOVELMUSE_RUST_SERVER_BIN=/abs/path/novel-server-rs.exe node apps/desktop/scripts/build-rust-server.mjs
 *
 * 二进制解析优先级：
 *   1. NOVELMUSE_RUST_SERVER_BIN
 *   2. target/release/novel-server-rs[.exe]（发布优先，体积/性能更好）
 *   3. target/debug/novel-server-rs[.exe]（开发者本地 cargo build 默认产物）
 *
 * 找不到二进制时**不失败**：保留空的 payload/server-rs 目录并以 WARN 退出 0，
 * 这样默认（TS 引擎）打包链路不受影响；Rust 引擎启动时会给出明确错误。
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DESKTOP = path.resolve(__dirname, '..');
const REPO = path.resolve(DESKTOP, '..', '..');
const RUST_ROOT = path.join(REPO, 'apps', 'server-rs');
const OUT_DIR = path.join(DESKTOP, 'payload', 'server-rs');
const PLATFORM = process.platform;
const BIN_NAME = PLATFORM === 'win32' ? 'novel-server-rs.exe' : 'novel-server-rs';

const log = (...a) => console.log('[rust-server]', ...a);
const warn = (...a) => console.warn('[rust-server] WARN', ...a);

function resolveSource() {
  const override = process.env.NOVELMUSE_RUST_SERVER_BIN;
  if (typeof override === 'string' && override.trim().length > 0) {
    const p = path.resolve(override.trim());
    if (fs.existsSync(p)) return { path: p, source: 'NOVELMUSE_RUST_SERVER_BIN' };
    warn(`NOVELMUSE_RUST_SERVER_BIN 指向的文件不存在：${p}`);
    return null;
  }
  const candidates = [
    { path: path.join(RUST_ROOT, 'target', 'release', BIN_NAME), source: 'target/release' },
    { path: path.join(RUST_ROOT, 'target', 'debug', BIN_NAME), source: 'target/debug' },
  ];
  for (const c of candidates) {
    if (fs.existsSync(c.path)) return c;
  }
  return null;
}

function main() {
  // 始终确保输出目录存在：extraResources 的 from 路径必须有效，
  // 否则纯 TS 打包会因目录缺失而报错。
  fs.mkdirSync(OUT_DIR, { recursive: true });

  const found = resolveSource();
  if (found === null) {
    warn(
      '未找到 Rust 后端二进制，payload/server-rs 将为空（纯 TS 打包不受影响）。\n' +
        '  如需随包分发 Rust 引擎：先执行\n' +
        '    cargo build --manifest-path apps/server-rs/Cargo.toml -p novel-server-rs --release\n' +
        '  （或根目录 pnpm build:server:rust），再重新运行本脚本。',
    );
    return;
  }

  const dest = path.join(OUT_DIR, BIN_NAME);
  fs.copyFileSync(found.path, dest);
  // Windows 可执行文件本身无需可执行位；其它平台保留。
  if (PLATFORM !== 'win32') {
    fs.chmodSync(dest, 0o755);
  }
  const bytes = fs.statSync(dest).size;
  log(`已投递 Rust 后端二进制：${path.relative(REPO, found.path)} → ${path.relative(REPO, dest)}`);
  log(`来源=${found.source}，大小=${bytes} B`);
}

main();

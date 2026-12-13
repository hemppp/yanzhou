// ============================================================
// apps/desktop/src/rust-binary.ts
// Rust 后端二进制定位（`NOVELMUSE_SERVER_ENGINE=rust` 时使用）。
//
// 解析优先级（逐条命中即返回）：
//   1. `NOVELMUSE_RUST_SERVER_BIN`（显式覆盖；设置后若不存在则**直接失败**，
//      不静默回退到其它路径 —— 用户意图优先且错误必须可见）；
//   2. 开发态：`<repoRoot>/apps/server-rs/target/debug/novel-server-rs[.exe]`
//      然后 `<repoRoot>/apps/server-rs/target/release/novel-server-rs[.exe]`；
//   3. 打包态：`<process.resourcesPath>/server-rs/novel-server-rs[.exe]`。
//
// ★ 本模块刻意保持**无 Electron 依赖、无运行时副作用**（只做路径拼装 +
//   `fs.existsSync`），因此可被 Node 单测直接加载（见 scripts/rust-binary.test.mjs）。
// ============================================================

import fs from 'node:fs';
import path from 'node:path';

/** 显式覆盖环境变量名（与 `NOVELMUSE_SERVER_ENGINE` 同族）。 */
export const RUST_SERVER_BIN_ENV = 'NOVELMUSE_RUST_SERVER_BIN';

/** 二进制文件名（Windows 带 `.exe`）。 */
export function rustServerBinaryName(platform: NodeJS.Platform = process.platform): string {
  return platform === 'win32' ? 'novel-server-rs.exe' : 'novel-server-rs';
}

/** 二进制来源（用于日志与错误信息）。 */
export type RustBinarySource = 'env' | 'dev-debug' | 'dev-release' | 'packaged';

/** `resolveRustServerBinary()` 的入参。 */
export interface RustBinaryResolveOptions {
  /** `app.isPackaged`。 */
  isPackaged: boolean;
  /** 打包态 `process.resourcesPath`；开发态传 null。 */
  resourcesPath: string | null;
  /** 开发态仓库根（`findRepoRoot()`）；打包态传 null。 */
  repoRoot: string | null;
  /** 宿主环境（读取 `NOVELMUSE_RUST_SERVER_BIN`），默认 `process.env`。 */
  env?: Record<string, string | undefined>;
  /** 目标平台，默认 `process.platform`。 */
  platform?: NodeJS.Platform;
  /** 存在性判定（单测注入用），默认 `fs.existsSync`。 */
  exists?: (target: string) => boolean;
}

/** 解析结果：成功带路径与来源；失败带搜索过的候选清单。 */
export type RustBinaryResolution =
  | { ok: true; path: string; source: RustBinarySource }
  | { ok: false; reason: string; searched: string[] };

/**
 * 定位 Rust server 二进制。
 *
 * @returns 命中返回 `{ ok: true, path, source }`；未命中返回 `{ ok: false }`
 *   且 `searched` 是完整候选清单（按尝试顺序），供错误对话框展示。
 */
export function resolveRustServerBinary(
  options: RustBinaryResolveOptions,
): RustBinaryResolution {
  const platform = options.platform ?? process.platform;
  const exists = options.exists ?? ((target: string) => fs.existsSync(target));
  const binaryName = rustServerBinaryName(platform);
  const searched: string[] = [];

  // ---- 1) 显式覆盖 ----
  const override = (options.env ?? process.env)[RUST_SERVER_BIN_ENV];
  if (typeof override === 'string' && override.trim().length > 0) {
    const resolved = path.resolve(override.trim());
    searched.push(resolved);
    if (exists(resolved)) {
      return { ok: true, path: resolved, source: 'env' };
    }
    // 显式指定却不存在 ⇒ 立即失败（不静默回退），错误指向该路径。
    return {
      ok: false,
      reason:
        `${RUST_SERVER_BIN_ENV} 指向的 Rust 后端二进制不存在：${resolved}`,
      searched,
    };
  }

  // ---- 2) 开发态：target/debug 优先，其次 target/release ----
  if (!options.isPackaged) {
    if (options.repoRoot === null) {
      return {
        ok: false,
        reason: '开发态未能定位仓库根（pnpm-workspace.yaml），无法解析 Rust 二进制路径。',
        searched,
      };
    }
    const targetRoot = path.join(options.repoRoot, 'apps', 'server-rs', 'target');
    const candidates: Array<{ path: string; source: RustBinarySource }> = [
      { path: path.join(targetRoot, 'debug', binaryName), source: 'dev-debug' },
      { path: path.join(targetRoot, 'release', binaryName), source: 'dev-release' },
    ];
    for (const candidate of candidates) {
      searched.push(candidate.path);
      if (exists(candidate.path)) {
        return { ok: true, path: candidate.path, source: candidate.source };
      }
    }
    return {
      ok: false,
      reason:
        '未找到开发态 Rust 二进制。请先执行 `cargo build -p novel-server-rs`' +
        '（或 `pnpm build:server:rust` 产出 release），也可用 ' +
        `${RUST_SERVER_BIN_ENV} 指定绝对路径。`,
      searched,
    };
  }

  // ---- 3) 打包态：<resources>/server-rs/<binary> ----
  if (options.resourcesPath === null) {
    return {
      ok: false,
      reason: '打包态未提供 process.resourcesPath，无法解析 Rust 二进制路径。',
      searched,
    };
  }
  const packaged = path.join(options.resourcesPath, 'server-rs', binaryName);
  searched.push(packaged);
  if (exists(packaged)) {
    return { ok: true, path: packaged, source: 'packaged' };
  }
  return {
    ok: false,
    reason:
      '安装包内未找到 Rust 后端二进制（resources/server-rs）。' +
      '请确认打包前执行了 `pnpm --filter @novel/desktop rust:payload`。',
    searched,
  };
}

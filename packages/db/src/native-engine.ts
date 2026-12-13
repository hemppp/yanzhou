// ============================================================
// 原生 SQLite 引擎选择（Node / Bun）
//
// - Node：better-sqlite3（WAL，原生性能）
// - Bun ：bun:sqlite（内置，无需原生编译；Bun 不支持 better-sqlite3）
//
// 本模块只做「选引擎 + 薄兼容层」，不承载任何业务迁移逻辑。
// better-sqlite3-adapter / project-db / migrate-to-project-dbs 共用这里的
// Database 构造器、Drizzle 构造器与 PRAGMA 兼容函数。
//
// 注意：模块名用变量形式持有，避免 TypeScript 在编译期静态解析
// 另一运行时才有的模块（Node 下不应解析 bun:sqlite，反之亦然）。
// ============================================================

export type NativeEngine = 'bun-sqlite' | 'better-sqlite3';

const BUN_SQLITE: string = 'bun:sqlite';
const BUN_DRIZZLE: string = 'drizzle-orm/bun-sqlite';
const NODE_SQLITE: string = 'better-sqlite3';
const NODE_DRIZZLE: string = 'drizzle-orm/better-sqlite3';

/** 当前进程是否运行在 Bun 上（Bun 会注入 process.versions.bun） */
export function isBunRuntime(): boolean {
  return typeof (process.versions as unknown as { bun?: string }).bun === 'string';
}

/** 当前运行时对应的原生引擎标识（同步、无 IO） */
export function detectNativeEngine(): NativeEngine {
  return isBunRuntime() ? 'bun-sqlite' : 'better-sqlite3';
}

export interface NativeEngineModules {
  engine: NativeEngine;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  Database: any;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  drizzle: any;
}

let _cache: NativeEngineModules | null = null;

/**
 * 按运行时加载对应的 SQLite 驱动与 Drizzle 驱动。
 * 失败时抛错，由上层决定是否回退 sql.js。
 */
export async function loadNativeEngine(): Promise<NativeEngineModules> {
  if (_cache) return _cache;

  const engine = detectNativeEngine();
  if (engine === 'bun-sqlite') {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const sqliteMod = (await import(BUN_SQLITE)) as any;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const drizzleMod = (await import(BUN_DRIZZLE)) as any;
    const Database = sqliteMod.Database ?? sqliteMod.default;
    if (!Database) throw new Error('[DB] bun:sqlite 未导出 Database');
    if (!drizzleMod.drizzle) throw new Error('[DB] drizzle-orm/bun-sqlite 未导出 drizzle');
    _cache = { engine, Database, drizzle: drizzleMod.drizzle };
  } else {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const sqliteMod = (await import(NODE_SQLITE)) as any;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const drizzleMod = (await import(NODE_DRIZZLE)) as any;
    _cache = {
      engine,
      Database: sqliteMod.default ?? sqliteMod.Database,
      drizzle: drizzleMod.drizzle,
    };
  }
  return _cache;
}

/**
 * 应用通用 PRAGMA。
 * better-sqlite3 有 `.pragma()`；bun:sqlite 没有，只能走 `exec('PRAGMA ...')`。
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function applyPragmas(sqlite: any): void {
  execPragma(sqlite, 'journal_mode = WAL');
  execPragma(sqlite, 'busy_timeout = 5000');
  execPragma(sqlite, 'foreign_keys = ON');
}

/** 执行单条 PRAGMA（传入不含 `PRAGMA` 前缀的部分） */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function execPragma(sqlite: any, pragma: string): void {
  if (typeof sqlite?.pragma === 'function') {
    sqlite.pragma(pragma);
    return;
  }
  sqlite.exec(`PRAGMA ${pragma}`);
}

/** 读取 `PRAGMA table_info(<table>)`，两种引擎返回结构一致（name/type/notnull/...） */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function tableInfo(sqlite: any, table: string): Array<{ name: string }> {
  if (typeof sqlite?.pragma === 'function') {
    return sqlite.pragma(`table_info(${table})`) as Array<{ name: string }>;
  }
  return sqlite.prepare(`PRAGMA table_info(${table})`).all() as Array<{ name: string }>;
}

/** WAL checkpoint（默认 TRUNCATE，把 WAL 合并回主库） */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function checkpoint(sqlite: any, mode: 'TRUNCATE' | 'PASSIVE' | 'FULL' | 'RESTART' = 'TRUNCATE'): void {
  execPragma(sqlite, `wal_checkpoint(${mode})`);
}

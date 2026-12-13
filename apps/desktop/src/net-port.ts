// ============================================================
// apps/desktop/src/net-port.ts
// 为 Rust 后端挑一个具体空闲端口。
//
// 为什么需要：TS server（`apps/server/src/index.ts`）在 `PORT=0` 时由监听器
// 上报实际端口并打印到 stderr；而 Rust 版（`crates/server/src/main.rs`）在
// 握手行里打印的是**配置里的 PORT 原值**，`PORT=0` 会输出
// `http://localhost:0` ⇒ 桌面端握手正则解析出 0 并被拒绝 ⇒ 超时。
// 因此 Rust 引擎必须由桌面端先挑一个真实端口再注入 `PORT`。
//
// 实现：短暂监听 `127.0.0.1:0` 拿到由内核分配的端口后立即关闭。
// 存在理论上的 TOCTOU 竞态（关闭到 Rust 重新监听之间端口被别人抢走），
// 概率极低；真发生时 Rust `bind` 失败 ⇒ 早退 ⇒ 现有的启动失败/重启策略兜底。
// ============================================================

import net from 'node:net';

/** 挑选一个当前空闲的本地 TCP 端口。 */
export function pickFreePort(host = '127.0.0.1'): Promise<number> {
  return new Promise<number>((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.once('error', (error) => {
      reject(error);
    });
    server.listen(0, host, () => {
      const address = server.address();
      if (address === null || typeof address === 'string') {
        server.close(() => reject(new Error('无法从临时监听器获取端口（address 非对象）')));
        return;
      }
      const { port } = address;
      server.close((closeError) => {
        if (closeError) {
          reject(closeError);
          return;
        }
        resolve(port);
      });
    });
  });
}

/** 引擎选择结果（含对非法取值的说明，便于主进程记录 WARN）。 */
export interface ServerEngineSelection {
  engine: 'ts' | 'rust';
  /** 原始取值（未设置时为 null）。 */
  raw: string | null;
  /** 取值无法识别（已回退 ts）。 */
  unrecognized: boolean;
}

/** 从 `NOVELMUSE_SERVER_ENGINE` 解析引擎；缺省 / 非法一律 `ts`（保持现状）。 */
export function selectServerEngine(raw: string | undefined | null): ServerEngineSelection {
  if (raw === undefined || raw === null || raw.trim().length === 0) {
    return { engine: 'ts', raw: null, unrecognized: false };
  }
  const value = raw.trim().toLowerCase();
  if (value === 'rust') {
    return { engine: 'rust', raw, unrecognized: false };
  }
  if (value === 'ts') {
    return { engine: 'ts', raw, unrecognized: false };
  }
  return { engine: 'ts', raw, unrecognized: true };
}

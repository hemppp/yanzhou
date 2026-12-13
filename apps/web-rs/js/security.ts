// 本地加密存储的 JS 引擎（Web Crypto + IndexedDB）。
//
// 为什么放在 JS：IndexedDB 的异步请求/事务生命周期在 Rust 侧要靠 Promise
// 包装 + 事件回调，代码量与出错面都远大于这 60 行。协议与 React 版
// `apps/web/src/services/security/encryptionService.ts` 一致：
// AES-256-GCM、PBKDF2-HMAC-SHA256（600k 迭代）、
// 库 `novelmuse_db` / 表 `encrypted_data`。

const DB_NAME = 'novelmuse_db';
const STORE_NAME = 'encrypted_data';
const ITERATIONS = 600_000;

function openOnce(version?: number): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = version === undefined ? indexedDB.open(DB_NAME) : indexedDB.open(DB_NAME, version);
    request.onerror = () => reject(request.error ?? new Error('无法打开数据库'));
    request.onsuccess = () => resolve(request.result);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME);
      }
    };
  });
}

/**
 * 打开库并确保表存在。
 *
 * 旧版建过库但**没建表**时（早期版本 / 其它模块只开了库），直接
 * `open(name, 1)` 不会触发 upgrade，事务会报「object stores was not found」。
 * 故这里检测后以 version+1 重开一次，触发 upgrade 建表。
 */
async function openDB(): Promise<IDBDatabase> {
  const db = await openOnce();
  if (db.objectStoreNames.contains(STORE_NAME)) {
    return db;
  }
  const nextVersion = db.version + 1;
  db.close();
  return openOnce(nextVersion);
}

async function deriveKey(password: string, salt: Uint8Array): Promise<CryptoKey> {
  const material = await crypto.subtle.importKey(
    'raw',
    new TextEncoder().encode(password),
    'PBKDF2',
    false,
    ['deriveKey'],
  );
  return crypto.subtle.deriveKey(
    { name: 'PBKDF2', salt, iterations: ITERATIONS, hash: 'SHA-256' },
    material,
    { name: 'AES-GCM', length: 256 },
    false,
    ['encrypt', 'decrypt'],
  );
}

export interface SecurityResult {
  ok: boolean;
  message: string;
}

/** 加密→解密往返验证，并把测试记录写入 IndexedDB。 */
export async function testEncryption(password: string): Promise<SecurityResult> {
  try {
    const salt = crypto.getRandomValues(new Uint8Array(16));
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const key = await deriveKey(password, salt);
    const plain = new TextEncoder().encode('novelmuse-encryption-test');
    const cipher = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, plain);
    const roundtrip = await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, key, cipher);
    const text = new TextDecoder().decode(roundtrip);
    if (text !== 'novelmuse-encryption-test') {
      return { ok: false, message: '解密结果与原文不一致' };
    }

    const db = await openDB();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, 'readwrite');
      tx.onerror = () => reject(tx.error ?? new Error('写入失败'));
      tx.oncomplete = () => resolve();
      tx.objectStore(STORE_NAME).put(
        { salt, iv, updatedAt: Date.now() },
        'nm:security:test',
      );
    });
    db.close();
    return { ok: true, message: '加密与解密验证通过（AES-256-GCM）' };
  } catch (error) {
    return { ok: false, message: error instanceof Error ? error.message : String(error) };
  }
}

/** 删除测试记录。 */
export async function clearEncryption(): Promise<SecurityResult> {
  try {
    const db = await openDB();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, 'readwrite');
      tx.onerror = () => reject(tx.error ?? new Error('删除失败'));
      tx.oncomplete = () => resolve();
      tx.objectStore(STORE_NAME).delete('nm:security:test');
    });
    db.close();
    return { ok: true, message: '已清除本地加密测试数据' };
  } catch (error) {
    return { ok: false, message: error instanceof Error ? error.message : String(error) };
  }
}

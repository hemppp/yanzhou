// 文件夹（ZIP）下载桥接。
//
// 浏览器不能直接往磁盘写目录，所以「按文件夹导出」的落地方式是：把每个章节
// 写成 ZIP 里的一条路径（`书名/第一章 xxx.md`），解压后就是同名文件夹 +
// 逐章文件。用 Blob + createObjectURL 下载，不用 data: URL —— 整本书的正文
// 有几 MB，data: URL 会被浏览器长度限制截断。
//
// fflate 只有 8 kB（esbuild 打进 nm-engine.js），同步压缩，Rust 侧不需要
// 处理 Promise。

import { zipSync, strToU8 } from 'fflate';

export interface ZipEntry {
  /** ZIP 内的相对路径，例如 `书名/01 第一章 夜雨.md`。 */
  path: string;
  content: string;
}

export interface ZipResult {
  ok: boolean;
  message: string;
}

/** 打包并触发下载（同步，返回结果对象供 Rust 读取）。 */
export function downloadZip(filename: string, entries: ZipEntry[]): ZipResult {
  try {
    if (entries.length === 0) {
      return { ok: false, message: '没有可打包的文件' };
    }
    const data: Record<string, Uint8Array> = {};
    for (const entry of entries) {
      data[entry.path] = strToU8(entry.content);
    }
    // level 6：文本压缩率与耗时折中；整本书（数百 KB）压缩耗时在几十毫秒量级。
    const zipped = zipSync(data, { level: 6 });
    const blob = new Blob([zipped], { type: 'application/zip' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    anchor.style.display = 'none';
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    // 立刻 revoke 会让部分浏览器取消下载，延后释放。
    setTimeout(() => URL.revokeObjectURL(url), 10_000);
    return { ok: true, message: `已打包 ${entries.length} 个文件` };
  } catch (error) {
    return {
      ok: false,
      message: error instanceof Error ? error.message : String(error),
    };
  }
}

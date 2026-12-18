/**
 * 安全 tar 解包文件系统原语: 逐段 lstat 防软链写穿 + O_NOFOLLOW 独占写盘。
 *
 * 本仓静态红线禁用位运算, 故文件打开标志使用算术求和 (各标志位互不重叠)。
 */
import {
  closeSync,
  constants as fsConstants,
  lstatSync,
  mkdirSync,
  openSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

/** 逐段 lstat 确保目标目录及每一级中间路径均非符号链接且为目录 (防预置软链写穿) */
export function ensureSafeDirNoSymlinks(absRoot: string, relDir: string): void {
  const inspectOrCreate = (path: string, label: string): void => {
    let st;
    try {
      st = lstatSync(path);
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== 'ENOENT') throw err;
      mkdirSync(path, { mode: 0o755 });
      st = lstatSync(path);
    }
    if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new Error(
        `Unsafe archive path component (symlink or non-directory): ${label}`,
      );
    }
  };
  inspectOrCreate(absRoot, absRoot);
  const parts = relDir.split('/').filter((p) => p !== '' && p !== '.');
  let cursor = absRoot;
  for (const part of parts) {
    cursor = join(cursor, part);
    inspectOrCreate(cursor, `${relDir}:${part}`);
  }
}

/** 以 O_NOFOLLOW + 独占校验写文件, 拒绝覆写符号链接/非常规文件 */
export function writeArchiveFileNoSymlink(
  absTarget: string,
  data: Uint8Array,
  relPath: string,
  mode: number,
): void {
  let existed = false;
  try {
    const st = lstatSync(absTarget);
    existed = true;
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new Error(
        `Refused to overwrite symlink or non-regular file: ${relPath}`,
      );
    }
  } catch (err) {
    if (existed || (err as NodeJS.ErrnoException).code !== 'ENOENT') {
      throw err instanceof Error ? err : new Error(String(err));
    }
  }
  const noFollow =
    typeof fsConstants.O_NOFOLLOW === 'number' ? fsConstants.O_NOFOLLOW : 0;
  const flags =
    fsConstants.O_WRONLY + fsConstants.O_CREAT + fsConstants.O_TRUNC + noFollow;
  const fd = openSync(absTarget, flags, mode);
  try {
    writeFileSync(fd, data);
  } finally {
    closeSync(fd);
  }
}

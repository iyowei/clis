/**
 * `sweep-cli` 配置文件存在性/类型探测与防符号链接原子落盘原语 (独立拆分以保 cli-commands.ts 精炼)。
 */
import { randomBytes } from 'node:crypto';
import { lstat, mkdir, open, rename, rm } from 'node:fs/promises';
import { dirname, join, posix, win32 } from 'node:path';

import { firstSymlinkOnTarget } from '@iyowei/sweep';

import { collapseConfigPath, hasInvalidConfigLeaf } from './init-parse.ts';

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

/** 探测原始未折叠配置路径上首个非目录祖先段 (含 `<file>/../<file>` 同名自穿越), 全为目录或不存在返 null */
export async function firstNonDirectoryAncestor(
  rawPath: string,
  platform: NodeJS.Platform = process.platform,
): Promise<string | null> {
  const trimmed = rawPath.trim();
  if (trimmed === '') return null;
  const isWin = platform === 'win32';
  const ops = isWin ? win32 : posix;
  const split = (tail: string): string[] =>
    isWin ? tail.split(/[\\/]+/) : tail.split('/');
  let prefix: string;
  let rawParts: string[];
  if (ops.isAbsolute(trimmed)) {
    const rawRoot = ops.parse(trimmed).root;
    prefix = ops.normalize(rawRoot);
    rawParts = split(trimmed.slice(rawRoot.length));
  } else {
    const cwd = ops.resolve('.');
    const rawRoot = ops.parse(cwd).root;
    prefix = ops.normalize(rawRoot);
    rawParts = [...split(cwd.slice(rawRoot.length)), ...split(trimmed)];
  }
  const parts = rawParts.filter((p) => p !== '' && p !== '.');
  let cursor = prefix;
  const seen = new Set<string>();
  for (let i = 0; i < parts.length; i += 1) {
    const part = parts[i]!;
    if (part === '..') {
      cursor = ops.dirname(cursor);
      continue;
    }
    cursor = ops.join(cursor, part);
    if (i >= parts.length - 1) continue;
    const key = isWin ? cursor.toLowerCase() : cursor;
    if (seen.has(key)) continue;
    seen.add(key);
    if (platform === 'darwin' && MACOS_SYS_ROOT_LINKS.has(cursor)) continue;
    try {
      const st = await lstat(cursor);
      if (st.isSymbolicLink() || !st.isDirectory()) return cursor;
    } catch (error) {
      const code = (error as { code?: string }).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') continue;
      throw error;
    }
  }
  return null;
}

export async function pathExists(path: string): Promise<boolean> {
  try {
    await lstat(path);
    return true;
  } catch {
    return false;
  }
}

export async function rootIsDirectory(path: string): Promise<boolean> {
  try {
    return (await lstat(path)).isDirectory();
  } catch {
    return false;
  }
}

export async function pathIsNonRegular(path: string): Promise<boolean> {
  try {
    const st = await lstat(path);
    return !st.isFile() && !st.isDirectory() && !st.isSymbolicLink();
  } catch {
    return false;
  }
}

async function renameWithWinRetry(src: string, dest: string): Promise<void> {
  for (let attempt = 0; attempt < 4; attempt += 1) {
    try {
      await rename(src, dest);
      return;
    } catch (error) {
      const code = (error as { code?: string }).code;
      if (
        process.platform === 'win32' &&
        (code === 'EPERM' || code === 'EACCES' || code === 'EBUSY') &&
        attempt < 3
      ) {
        await new Promise((done) => setTimeout(done, 40 * (attempt + 1)));
        continue;
      }
      throw error;
    }
  }
}

export async function writeConfigFile(
  path: string,
  text: string,
): Promise<void> {
  const trimmed = path.trim();
  if (hasInvalidConfigLeaf(trimmed)) {
    throw new Error(`Refused to write configuration to invalid path: ${path}`);
  }
  const preLink = await firstSymlinkOnTarget(trimmed);
  if (preLink !== null) {
    throw new Error(`Refused to write configuration via symlink: ${preLink}`);
  }
  const badAnc = await firstNonDirectoryAncestor(trimmed);
  if (badAnc !== null) {
    throw new Error(
      `Refused to write configuration via non-directory ancestor: ${badAnc}`,
    );
  }
  const targetPath = collapseConfigPath(trimmed);
  if (targetPath !== trimmed) {
    const collapsedLink = await firstSymlinkOnTarget(targetPath);
    if (collapsedLink !== null) {
      throw new Error(
        `Refused to write configuration via symlink: ${collapsedLink}`,
      );
    }
  }
  try {
    const st = await lstat(targetPath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new Error(
        `Refused to write configuration to symlink or non-regular file: ${targetPath}`,
      );
    }
  } catch (err) {
    if ((err as { code?: string }).code !== 'ENOENT') throw err;
  }
  const dir = dirname(targetPath);
  await mkdir(dir, { recursive: true });
  const link = await firstSymlinkOnTarget(targetPath);
  if (link !== null) {
    throw new Error(`Refused to write configuration via symlink: ${link}`);
  }
  const tmpPath = join(
    dir,
    `.config.${String(process.pid)}.${randomBytes(6).toString('hex')}.tmp`,
  );
  let handle: Awaited<ReturnType<typeof open>> | null = null;
  try {
    handle = await open(tmpPath, 'wx', 0o600);
    await handle.writeFile(text, 'utf8');
    await handle.close();
    handle = null;
    await renameWithWinRetry(tmpPath, targetPath);
  } catch (error) {
    if (handle !== null) {
      try {
        await handle.close();
      } catch {
        // ignore close failure
      }
    }
    await rm(tmpPath, { force: true }).catch(() => {});
    throw error;
  }
}

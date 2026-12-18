/**
 * 祖先链符号链接守卫、跨平台未折叠路径拼接、原子文件写 (0644/0600) 与有界普通文件读取。
 */
import { randomBytes } from 'node:crypto';
import {
  chmodSync,
  closeSync,
  constants as fsConstants,
  fstatSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, posix, resolve, win32 } from 'node:path';

import {
  type FileLockOptions,
  withFileLock as runWithFileLock,
} from './file-lock.ts';
import { DbStateError, type DbStateLocale, dbLoc } from './types.ts';

export type { FileLockOptions };

/** 在目标文件同目录加排他锁 (`${targetFile}.lock`), 先经路径与祖先软链守卫再落锁 */
export const withFileLock = <T>(
  targetFile: string,
  fn: () => T,
  opts: FileLockOptions = {},
): T => {
  assertSafeStateFile(targetFile, opts.locale);
  assertSafeStateFile(`${targetFile}.lock`, opts.locale);
  return runWithFileLock(targetFile, fn, opts);
};

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);
const WIN32_DRIVE_REL_RE = /^[A-Za-z]:(?![/\\])/;
const WIN32_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;
const DEFAULT_MAX_FILE_BYTES = 2 * 1024 * 1024;
const RETRYABLE_RENAME_CODES = new Set(['EPERM', 'EACCES', 'EBUSY']);
const WIN32_RENAME_DELAYS_MS = [25, 75, 150, 300] as const;
const SLEEP_BUFFER = new Int32Array(new SharedArrayBuffer(4));

const sleepSync = (ms: number): void => {
  if (ms <= 0) return;
  Atomics.wait(SLEEP_BUFFER, 0, 0, ms);
};

const getErrCode = (err: unknown): string =>
  typeof err === 'object' && err !== null && 'code' in err
    ? String((err as { code?: unknown }).code)
    : '';

function assertDirComponentSafe(current: string, locale?: DbStateLocale): void {
  try {
    const st = lstatSync(current);
    if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new DbStateError(
        dbLoc(
          locale,
          `拒绝经由符号链接或非目录路径访问状态目录: ${current}`,
          `Refused to access state directory via symlink or non-directory path: ${current}`,
        ),
      );
    }
  } catch (err) {
    if (getErrCode(err) === 'ENOENT') return;
    if (err instanceof DbStateError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new DbStateError(
      dbLoc(
        locale,
        `检查状态目录安全状态失败 (${current}): ${detail}`,
        `Failed to inspect state directory safety (${current}): ${detail}`,
      ),
    );
  }
}

function collectRawDirChain(
  rawPath: string,
  platform: NodeJS.Platform,
): { chain: string[]; leaf: string } {
  const isWin = platform === 'win32';
  const ops = isWin ? win32 : posix;
  const splitParts = (tail: string): string[] =>
    isWin ? tail.split(/[\\/]+/) : tail.split('/');

  let prefix: string;
  let segments: string[];
  if (ops.isAbsolute(rawPath)) {
    const rawRoot = ops.parse(rawPath).root;
    prefix = ops.normalize(rawRoot);
    segments = splitParts(rawPath.slice(rawRoot.length));
  } else {
    const cwd = resolve('.');
    const rawRoot = ops.parse(cwd).root;
    prefix = ops.normalize(rawRoot);
    segments = [
      ...splitParts(cwd.slice(rawRoot.length)),
      ...splitParts(rawPath),
    ];
  }

  const chain: string[] = [];
  const seen = new Set<string>();
  let cursor = prefix;
  for (const part of segments) {
    if (part === '' || part === '.') continue;
    if (part === '..') {
      cursor = ops.dirname(cursor);
      continue;
    }
    cursor = ops.join(cursor, part);
    const key = isWin ? cursor.toLowerCase() : cursor;
    if (!seen.has(key)) {
      seen.add(key);
      chain.push(cursor);
    }
  }
  return { chain, leaf: cursor };
}

/** 校验目标目录及其所有祖先不含符号链接 (按原始路径逐段检查, 防 `symlink/..` 词法逃逸) */
export function assertSafeStateDir(
  dirPath: string,
  locale?: DbStateLocale,
  platform: NodeJS.Platform = process.platform,
  treatLeafAsAncestor = false,
): void {
  if (dirPath.trim() === '' || dirPath.includes('\0')) {
    throw new DbStateError(
      dbLoc(
        locale,
        '状态目录路径不能为空或包含 NUL 字节',
        'State directory path must not be empty or contain NUL bytes',
      ),
    );
  }
  if (
    WIN32_DEVICE_PREFIX_RE.test(dirPath) ||
    (platform === 'win32' && WIN32_DRIVE_REL_RE.test(dirPath))
  ) {
    throw new DbStateError(
      dbLoc(
        locale,
        `拒绝经由不安全盘符相对或设备路径访问状态目录: ${dirPath}`,
        `Refused to access state directory via drive-relative or device path: ${dirPath}`,
      ),
    );
  }
  const { chain, leaf } = collectRawDirChain(dirPath, platform);
  for (const current of chain) {
    if (
      (treatLeafAsAncestor || current !== leaf) &&
      platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(current.toLowerCase())
    ) {
      continue;
    }
    assertDirComponentSafe(current, locale);
  }
}

function assertLeafRegularOrAbsent(
  targetPath: string,
  locale?: DbStateLocale,
): void {
  try {
    const st = lstatSync(targetPath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new DbStateError(
        dbLoc(
          locale,
          `拒绝读写符号链接或非常规状态文件: ${targetPath}`,
          `Refused to read or write symlink or non-regular state file: ${targetPath}`,
        ),
      );
    }
  } catch (err) {
    if (getErrCode(err) === 'ENOENT') return;
    if (err instanceof DbStateError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new DbStateError(
      dbLoc(
        locale,
        `检查状态文件安全状态失败 (${targetPath}): ${detail}`,
        `Failed to inspect state file safety (${targetPath}): ${detail}`,
      ),
    );
  }
}

/** 校验状态/凭据文件路径本身非符号链接且祖先链安全 (覆盖未折叠链与折叠后真实叶节点) */
export function assertSafeStateFile(
  filePath: string,
  locale?: DbStateLocale,
  platform: NodeJS.Platform = process.platform,
): void {
  if (filePath.trim() === '' || filePath.includes('\0')) {
    throw new DbStateError(
      dbLoc(
        locale,
        '状态文件路径不能为空或包含 NUL 字节',
        'State file path must not be empty or contain NUL bytes',
      ),
    );
  }
  if (
    WIN32_DEVICE_PREFIX_RE.test(filePath) ||
    (platform === 'win32' && WIN32_DRIVE_REL_RE.test(filePath))
  ) {
    throw new DbStateError(
      dbLoc(
        locale,
        `拒绝经由不安全盘符相对或设备路径访问状态文件: ${filePath}`,
        `Refused to access state file via drive-relative or device path: ${filePath}`,
      ),
    );
  }
  if (/[\\/]$/.test(filePath) || /(?:^|[\\/])\.\.?$/.test(filePath)) {
    throw new DbStateError(
      dbLoc(
        locale,
        `拒绝读写目录尾部或 . / .. 状态文件路径: ${filePath}`,
        `Refused state file path ending in separator or . / .. segment: ${filePath}`,
      ),
    );
  }
  const ops = platform === 'win32' ? win32 : posix;
  assertSafeStateDir(ops.dirname(filePath), locale, platform, true);
  assertLeafRegularOrAbsent(filePath, locale);
  if (/(?:^|[\\/])\.\.(?:[\\/]|$)/.test(filePath)) {
    const { leaf } = collectRawDirChain(filePath, platform);
    if (leaf !== filePath) {
      assertLeafRegularOrAbsent(leaf, locale);
    }
  }
}

/** 未折叠拼接原始相对路径 (避免 resolve 提前消去 `symlink/..`, 保留 Win32 盘符相对形态防绕过守卫) */
export const joinRawUncollapsed = (
  base: string,
  rel: string,
  platform: NodeJS.Platform = process.platform,
): string => {
  if (platform === 'win32') {
    const baseDrive = /^([A-Za-z]:)/.exec(base)?.[1];
    const baseRoot = win32.parse(base).root;
    const relWinRoot = win32.parse(rel).root;
    if (
      baseDrive !== undefined &&
      (relWinRoot === '/' || relWinRoot === '\\')
    ) {
      return `${baseDrive}${rel}`;
    }
    if (
      /^[\\/]{2}/.test(baseRoot) &&
      (relWinRoot === '/' || relWinRoot === '\\')
    ) {
      return `${baseRoot.replace(/[\\/]+$/, '')}${rel}`;
    }
    if (win32.isAbsolute(rel) || /^[A-Za-z]:/.test(rel)) return rel;
    if (base === '') return rel;
    if (WIN32_DRIVE_REL_RE.test(base)) {
      return base.endsWith(':') ? `${base}${rel}` : `${base}\\${rel}`;
    }
    const trimmedBase = base.replace(/[/\\]+$/, '');
    return trimmedBase === '' ? `\\${rel}` : `${trimmedBase}\\${rel}`;
  }
  if (posix.isAbsolute(rel)) return rel;
  if (base === '') return rel;
  const trimmedBase = base.replace(/\/+$/, '');
  return trimmedBase === '' ? `/${rel}` : `${trimmedBase}/${rel}`;
};

const renameAtomically = (tmpPath: string, targetPath: string): void => {
  const maxAttempts =
    process.platform === 'win32' ? WIN32_RENAME_DELAYS_MS.length + 1 : 1;
  for (let attempt = 0; attempt < maxAttempts; attempt += 1) {
    try {
      renameSync(tmpPath, targetPath);
      return;
    } catch (err) {
      const canRetry =
        process.platform === 'win32' &&
        RETRYABLE_RENAME_CODES.has(getErrCode(err)) &&
        attempt < maxAttempts - 1;
      if (!canRetry) throw err;
      sleepSync(WIN32_RENAME_DELAYS_MS[attempt] ?? 100);
    }
  }
};

/** 原子写入文件 (强制 LF、同目录排他临时文件 wx + fsync + chmod + 跨平台 rename) */
export const writeFileAtomic = (
  filePath: string,
  content: string,
  mode = 0o644,
  locale?: DbStateLocale,
): void => {
  assertSafeStateFile(filePath, locale);
  const normalized = content.replaceAll('\r\n', '\n');
  const dir = dirname(filePath);
  const tmpName = `.${basename(filePath)}.${process.pid}.${randomBytes(6).toString('hex')}.tmp`;
  const tmpPath = join(dir, tmpName);

  let fd: number | null = null;
  try {
    fd = openSync(tmpPath, 'wx', mode);
    writeFileSync(fd, normalized, 'utf8');
    fsyncSync(fd);
    closeSync(fd);
    fd = null;
    chmodSync(tmpPath, mode);
    renameAtomically(tmpPath, filePath);
  } catch (err) {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {
        // ignore close failure on error path
      }
    }
    rmSync(tmpPath, { force: true });
    throw err;
  }
};

/** 安全确保目录存在 (先检祖先软链再递归创建, 权限默认 0755) */
export const ensureSafeDir = (
  dirPath: string,
  mode = 0o755,
  locale?: DbStateLocale,
  treatLeafAsAncestor = false,
): void => {
  assertSafeStateDir(dirPath, locale, process.platform, treatLeafAsAncestor);
  mkdirSync(dirPath, { recursive: true, mode });
};

/** best-effort 递归清理临时/备份目录: 遇只读子目录先对非软链目录补 0700 写权限再重试 */
export function removeDirBestEffort(dir: string): void {
  try {
    rmSync(dir, { recursive: true, force: true });
    return;
  } catch {
    // fallback: relax read-only subdirectories first
  }
  const relaxDirs = (cur: string): void => {
    try {
      const st = lstatSync(cur);
      if (st.isSymbolicLink() || !st.isDirectory()) return;
      try {
        chmodSync(cur, 0o700);
      } catch {
        // ignore chmod failure
      }
      for (const name of readdirSync(cur)) {
        relaxDirs(join(cur, name));
      }
    } catch {
      // ignore readdir failure
    }
  };
  relaxDirs(dir);
  try {
    rmSync(dir, { recursive: true, force: true });
  } catch {
    // never throw from cleanup
  }
}

export interface ReadRegularFileOptions {
  maxBytes?: number;
  notFoundMessage?: string;
  locale?: DbStateLocale;
}

/** 安全读取普通文本文件 (拦截 FIFO/目录/超大文件防挂死与内存耗尽, 自动剥除 UTF-8 BOM) */
export function readRegularTextFile(
  filePath: string,
  opts: ReadRegularFileOptions = {},
): string {
  const maxBytes = opts.maxBytes ?? DEFAULT_MAX_FILE_BYTES;
  const noFollow =
    typeof fsConstants.O_NOFOLLOW === 'number' ? fsConstants.O_NOFOLLOW : 0;
  let fd: number;
  try {
    const lst = lstatSync(filePath);
    if (lst.isSymbolicLink()) {
      throw new DbStateError(
        dbLoc(
          opts.locale,
          `拒绝经由符号链接读取文件: ${filePath}`,
          `Refused to read file through symlink: ${filePath}`,
        ),
      );
    }
    fd = openSync(filePath, fsConstants.O_RDONLY + noFollow);
  } catch (err) {
    if (err instanceof DbStateError) throw err;
    if (getErrCode(err) === 'ENOENT') {
      throw new DbStateError(
        opts.notFoundMessage ??
          dbLoc(
            opts.locale,
            `找不到文件 ${filePath}`,
            `File not found: ${filePath}`,
          ),
      );
    }
    throw new DbStateError(
      dbLoc(
        opts.locale,
        `无法读取文件 (${filePath}): ${err instanceof Error ? err.message : String(err)}`,
        `Failed to inspect file (${filePath}): ${err instanceof Error ? err.message : String(err)}`,
      ),
    );
  }
  try {
    const st = fstatSync(fd);
    if (!st.isFile() || st.size > maxBytes) {
      throw new DbStateError(
        dbLoc(
          opts.locale,
          `路径必须为不超过 ${Math.round(maxBytes / (1024 * 1024))} MiB 的普通文件: ${filePath}`,
          `Path must be a regular file no larger than ${Math.round(maxBytes / (1024 * 1024))} MiB: ${filePath}`,
        ),
      );
    }
    return readFileSync(fd, 'utf8').replace(/^\uFEFF/, '');
  } finally {
    closeSync(fd);
  }
}

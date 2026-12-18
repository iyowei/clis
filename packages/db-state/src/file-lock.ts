/**
 * 排他文件写锁实现 (`${targetFile}.lock`): 先写齐 `pid+token` 再原子硬链落锁,
 * 拒绝符号链接/非普通文件锁, 经独立 `.reclaim` 排他锁串行回收死锁与超时 0 字节空锁。
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync,
  linkSync,
  lstatSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';

import { DbStateError, type DbStateLocale, dbLoc } from './types.ts';

const EMPTY_LOCK_STALE_MS = 2000;
const MAX_LOCK_FILE_BYTES = 64 * 1024;

interface LockInfo {
  exists: boolean;
  unsafe: boolean;
  pid: number | null;
  token: string | null;
  emptyAgeMs: number;
}

const getErrCode = (err: unknown): string =>
  typeof err === 'object' && err !== null && 'code' in err
    ? String((err as { code?: unknown }).code)
    : '';

const isProcessAlive = (pid: number): boolean => {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return getErrCode(err) === 'EPERM';
  }
};

const lockConflictError = (
  lockPath: string,
  ownerHint: string,
  toolName: string,
  locale?: DbStateLocale,
): DbStateError =>
  new DbStateError(
    dbLoc(
      locale,
      `检测到并发写锁 ${lockPath}${ownerHint}, 可能有另一个 ${toolName} 进程正在运行 (若确认无并发进程, 请手动删除该锁文件后重试)`,
      `Concurrent write lock detected at ${lockPath}${ownerHint}; another ${toolName} process may be running (remove the lock file manually if stale and retry)`,
    ),
  );

const inspectLockFile = (lockPath: string): LockInfo => {
  let st;
  try {
    st = lstatSync(lockPath);
  } catch (err) {
    if (getErrCode(err) === 'ENOENT') {
      return {
        exists: false,
        unsafe: false,
        pid: null,
        token: null,
        emptyAgeMs: 0,
      };
    }
    return {
      exists: true,
      unsafe: true,
      pid: null,
      token: null,
      emptyAgeMs: 0,
    };
  }
  if (st.isSymbolicLink() || !st.isFile()) {
    return {
      exists: true,
      unsafe: true,
      pid: null,
      token: null,
      emptyAgeMs: 0,
    };
  }
  if (st.size === 0) {
    return {
      exists: true,
      unsafe: false,
      pid: null,
      token: null,
      emptyAgeMs: Math.max(0, Date.now() - st.mtimeMs),
    };
  }
  if (st.size > MAX_LOCK_FILE_BYTES) {
    return {
      exists: true,
      unsafe: true,
      pid: null,
      token: null,
      emptyAgeMs: 0,
    };
  }
  try {
    const raw = readFileSync(lockPath, 'utf8');
    const pidMatch = /^pid=(\d+)$/m.exec(raw);
    const tokenMatch = /^token=([a-f0-9]+)$/m.exec(raw);
    const pid = pidMatch !== null ? Number(pidMatch[1]) : null;
    return {
      exists: true,
      unsafe: false,
      pid: pid !== null && Number.isInteger(pid) && pid > 0 ? pid : null,
      token: tokenMatch?.[1] ?? null,
      emptyAgeMs: 0,
    };
  } catch {
    return {
      exists: true,
      unsafe: false,
      pid: null,
      token: null,
      emptyAgeMs: 0,
    };
  }
};

const isStaleLock = (info: LockInfo): boolean => {
  if (!info.exists || info.unsafe) return false;
  if (info.pid !== null) return !isProcessAlive(info.pid);
  return info.emptyAgeMs >= EMPTY_LOCK_STALE_MS;
};

const tryCreateLockAtomic = (lockPath: string, payload: string): boolean => {
  const initPath = `${lockPath}.init.${process.pid}.${randomBytes(4).toString('hex')}`;
  let fd: number | null = null;
  try {
    fd = openSync(initPath, 'wx', 0o600);
    writeFileSync(fd, payload, 'utf8');
    closeSync(fd);
    fd = null;
    try {
      linkSync(initPath, lockPath);
      return true;
    } catch (err) {
      const code = getErrCode(err);
      if (code === 'EEXIST') return false;
      if (
        code !== 'EPERM' &&
        code !== 'EXDEV' &&
        code !== 'ENOTSUP' &&
        code !== 'ENOSYS'
      ) {
        throw err;
      }
    }
  } finally {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {
        // ignore close failure
      }
    }
    rmSync(initPath, { force: true });
  }
  try {
    const directFd = openSync(lockPath, 'wx', 0o600);
    try {
      writeFileSync(directFd, payload, 'utf8');
    } catch (err) {
      try {
        closeSync(directFd);
      } catch {
        // ignore close failure
      }
      rmSync(lockPath, { force: true });
      throw err;
    }
    closeSync(directFd);
    return true;
  } catch (err) {
    if (getErrCode(err) === 'EEXIST') return false;
    throw err;
  }
};

const releaseOwnedLockFile = (filePath: string, token: string): void => {
  const cur = inspectLockFile(filePath);
  if (!cur.unsafe && cur.token === token) {
    rmSync(filePath, { force: true });
  }
};

type ReclaimOutcome =
  | { kind: 'acquired' }
  | { kind: 'retry' }
  | { kind: 'unsafe' }
  | { kind: 'live'; pid: number | null };

const acquireReclaimGuard = (reclaimPath: string, payload: string): boolean => {
  if (tryCreateLockAtomic(reclaimPath, payload)) return true;
  const recInfo = inspectLockFile(reclaimPath);
  if (!isStaleLock(recInfo)) return false;
  const recStale = `${reclaimPath}.stale.${process.pid}.${randomBytes(4).toString('hex')}`;
  try {
    renameSync(reclaimPath, recStale);
  } catch {
    return false;
  }
  try {
    const moved = inspectLockFile(recStale);
    if (!isStaleLock(moved)) {
      try {
        linkSync(recStale, reclaimPath);
      } catch {
        // another process already reclaimed; never overwrite with rename
      }
      return false;
    }
  } finally {
    rmSync(recStale, { force: true });
  }
  return tryCreateLockAtomic(reclaimPath, payload);
};

const tryReclaimStaleLock = (
  lockPath: string,
  payload: string,
): ReclaimOutcome => {
  const reclaimPath = `${lockPath}.reclaim`;
  const reclaimToken = randomBytes(8).toString('hex');
  const reclaimPayload = `pid=${process.pid}\ntoken=${reclaimToken}\ncreatedAt=${new Date().toISOString()}\n`;
  if (!acquireReclaimGuard(reclaimPath, reclaimPayload)) {
    return { kind: 'live', pid: inspectLockFile(lockPath).pid };
  }
  try {
    const cur = inspectLockFile(lockPath);
    if (!cur.exists) {
      return tryCreateLockAtomic(lockPath, payload)
        ? { kind: 'acquired' }
        : { kind: 'retry' };
    }
    if (cur.unsafe) return { kind: 'unsafe' };
    if (!isStaleLock(cur)) return { kind: 'live', pid: cur.pid };

    const stalePath = `${lockPath}.stale.${process.pid}.${randomBytes(4).toString('hex')}`;
    try {
      renameSync(lockPath, stalePath);
    } catch {
      return { kind: 'retry' };
    }
    try {
      const moved = inspectLockFile(stalePath);
      if (isStaleLock(moved)) {
        rmSync(stalePath, { force: true });
        return tryCreateLockAtomic(lockPath, payload)
          ? { kind: 'acquired' }
          : { kind: 'retry' };
      }
      try {
        linkSync(stalePath, lockPath);
      } catch {
        // target already locked by another live process
      }
      return { kind: 'live', pid: moved.pid };
    } finally {
      rmSync(stalePath, { force: true });
    }
  } finally {
    releaseOwnedLockFile(reclaimPath, reclaimToken);
  }
};

const acquireLock = (
  lockPath: string,
  payload: string,
  toolName: string,
  locale?: DbStateLocale,
): void => {
  for (let attempt = 0; attempt < 3; attempt += 1) {
    if (tryCreateLockAtomic(lockPath, payload)) return;
    const info = inspectLockFile(lockPath);
    if (!info.exists) continue;
    if (info.unsafe) {
      throw new DbStateError(
        dbLoc(
          locale,
          `拒绝经由符号链接或非普通文件锁路径访问: ${lockPath}`,
          `Refused unsafe symlink or non-regular lock file at ${lockPath}`,
        ),
      );
    }
    if (attempt < 2 && isStaleLock(info)) {
      const outcome = tryReclaimStaleLock(lockPath, payload);
      if (outcome.kind === 'acquired') return;
      if (outcome.kind === 'retry') continue;
      if (outcome.kind === 'unsafe') {
        throw new DbStateError(
          dbLoc(
            locale,
            `拒绝经由符号链接或非普通文件锁路径访问: ${lockPath}`,
            `Refused unsafe symlink or non-regular lock file at ${lockPath}`,
          ),
        );
      }
      const liveHint =
        outcome.pid !== null ? ` (pid=${String(outcome.pid)})` : '';
      throw lockConflictError(lockPath, liveHint, toolName, locale);
    }
    const ownerHint = info.pid !== null ? ` (pid=${String(info.pid)})` : '';
    throw lockConflictError(lockPath, ownerHint, toolName, locale);
  }
  throw lockConflictError(lockPath, '', toolName, locale);
};

export interface FileLockOptions {
  toolName?: string;
  locale?: DbStateLocale;
}

/** 在目标文件同目录加排他锁 (`${targetFile}.lock`), 防多进程并发撕裂 */
export const withFileLock = <T>(
  targetFile: string,
  fn: () => T,
  opts: FileLockOptions = {},
): T => {
  const lockPath = `${targetFile}.lock`;
  const token = randomBytes(8).toString('hex');
  const payload = `pid=${process.pid}\ntoken=${token}\ncreatedAt=${new Date().toISOString()}\n`;
  acquireLock(lockPath, payload, opts.toolName ?? 'db-state', opts.locale);
  try {
    return fn();
  } finally {
    releaseOwnedLockFile(lockPath, token);
  }
};

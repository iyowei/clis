/**
 * `.codd-state/` 排他写锁实现: 先写齐 `pid+token` 再原子链接落锁,
 * 拒绝符号链接/非普通文件锁, 经重命名归属校验回收死锁与超时 0 字节空锁。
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

import { type CoddLocale, loc } from './locale.ts';
import { ConfigError } from './types.ts';

const EMPTY_LOCK_STALE_MS = 2000;

interface LockInfo {
  exists: boolean;
  unsafe: boolean;
  pid: number | null;
  token: string | null;
  emptyAgeMs: number;
}

const isProcessAlive = (pid: number): boolean => {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    const code =
      typeof err === 'object' && err !== null && 'code' in err
        ? String((err as { code?: unknown }).code)
        : '';
    return code === 'EPERM';
  }
};

const lockConflictError = (
  lockPath: string,
  ownerHint: string,
  locale?: CoddLocale,
): ConfigError =>
  new ConfigError(
    loc(
      locale,
      `检测到并发写锁 ${lockPath}${ownerHint}, 可能有另一个 codd 进程正在运行 (若确认无并发进程, 请手动删除该锁文件后重试)`,
      `Concurrent write lock detected at ${lockPath}${ownerHint}; another codd process may be running (remove the lock file manually if stale and retry)`,
    ),
  );

const inspectLockFile = (lockPath: string): LockInfo => {
  let st;
  try {
    st = lstatSync(lockPath);
  } catch (err) {
    const code =
      typeof err === 'object' && err !== null && 'code' in err
        ? String((err as { code?: unknown }).code)
        : '';
    if (code === 'ENOENT') {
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
      const code =
        typeof err === 'object' && err !== null && 'code' in err
          ? String((err as { code?: unknown }).code)
          : '';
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
    const code =
      typeof err === 'object' && err !== null && 'code' in err
        ? String((err as { code?: unknown }).code)
        : '';
    if (code === 'EEXIST') return false;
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
        // 已有新回收锁, 绝不用 rename 覆盖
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
        // 目标已被其他进程占锁, 严禁 rename 覆盖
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
  locale?: CoddLocale,
): void => {
  for (let attempt = 0; attempt < 3; attempt += 1) {
    if (tryCreateLockAtomic(lockPath, payload)) return;
    const info = inspectLockFile(lockPath);
    if (!info.exists) continue;
    if (info.unsafe) {
      throw new ConfigError(
        loc(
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
        throw new ConfigError(
          loc(
            locale,
            `拒绝经由符号链接或非普通文件锁路径访问: ${lockPath}`,
            `Refused unsafe symlink or non-regular lock file at ${lockPath}`,
          ),
        );
      }
      const liveHint =
        outcome.pid !== null ? ` (pid=${String(outcome.pid)})` : '';
      throw lockConflictError(lockPath, liveHint, locale);
    }
    const ownerHint = info.pid !== null ? ` (pid=${String(info.pid)})` : '';
    throw lockConflictError(lockPath, ownerHint, locale);
  }
  throw lockConflictError(lockPath, '', locale);
};

/**
 * 在状态文件同目录加排他锁 (${stateFile}.lock), 防止多进程并发改写状态与交付包。
 * 先写齐元数据再原子链接落锁, 回收陈旧死锁时经独立 `.reclaim` 排他串行化并用 `linkSync` 防误覆写活锁。
 */
export const withStateLock = <T>(
  stateFile: string,
  fn: () => T,
  locale?: CoddLocale,
): T => {
  const lockPath = `${stateFile}.lock`;
  const token = randomBytes(8).toString('hex');
  const payload = `pid=${process.pid}\ntoken=${token}\ncreatedAt=${new Date().toISOString()}\n`;
  acquireLock(lockPath, payload, locale);

  try {
    return fn();
  } finally {
    releaseOwnedLockFile(lockPath, token);
  }
};

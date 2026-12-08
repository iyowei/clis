/**
 * 安全外部二进制绝对路径解析、0600 凭据临时目录与信号/异常强制资源回收器 (`createCleanupManager`)。
 * 严禁裸名调用 `spawn`/`execFile` (防 Windows cwd 二进制劫持)。
 */
import type { ChildProcess } from 'node:child_process';
import { accessSync, constants, rmSync, statSync } from 'node:fs';
import { chmod, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, posix, win32 } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { MigrateError } from './migrate-types.ts';
import { redactMongoUris } from './migrate-uri.ts';

const WIN32_ABS_DIR_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const WIN32_DRIVE_ABS_RE = /^[A-Za-z]:[/\\]/;

const isExecutableFile = (
  filePath: string,
  platform: NodeJS.Platform = process.platform,
): boolean => {
  try {
    if (!statSync(filePath).isFile()) return false;
    if (platform !== 'win32') accessSync(filePath, constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

export const resolveWindowsSystemRoot = (
  env: NodeJS.ProcessEnv = process.env,
): string => {
  const candidates = [env.SystemRoot, env.SYSTEMROOT, env.WINDIR, env.windir];
  for (const raw of candidates) {
    const trimmed = raw?.trim() ?? '';
    if (WIN32_DRIVE_ABS_RE.test(trimmed)) return trimmed;
  }
  return 'C:\\Windows';
};

/** 仅从系统标准路径或绝对 PATH 目录解析可执行文件绝对路径 (跳过空与相对目录防劫持) */
export const resolveAbsoluteBinary = (
  name: string,
  standardPaths: readonly string[],
  platform: NodeJS.Platform = process.platform,
  deps?: {
    pathEnv?: string;
    exists?: (p: string) => boolean;
    preferStandardFirst?: boolean;
  },
): string | null => {
  const probe = deps?.exists ?? ((p: string) => isExecutableFile(p, platform));
  const preferStandard = deps?.preferStandardFirst !== false;
  const findStandard = (): string | null => {
    for (const standard of standardPaths) {
      if (probe(standard)) return standard;
    }
    return null;
  };
  const findInPath = (): string | null => {
    const isWin = platform === 'win32';
    const rawPath =
      deps?.pathEnv ??
      (process.env.PATH?.trim() || process.env.Path?.trim() || '');
    const pathSep = isWin ? ';' : ':';
    const pathApi = isWin ? win32 : posix;
    const suffixes = isWin ? ['.exe', '.cmd', '.com'] : [''];
    for (const dir of rawPath.split(pathSep)) {
      const clean = dir.trim().replace(/^"|"$/g, '');
      if (clean === '') continue;
      const isAbs = isWin
        ? WIN32_ABS_DIR_RE.test(clean)
        : clean.startsWith('/');
      if (!isAbs) continue;
      for (const ext of suffixes) {
        const candidate = pathApi.join(clean, `${name}${ext}`);
        if (probe(candidate)) return candidate;
      }
    }
    return null;
  };
  const ordered = preferStandard
    ? [findStandard, findInPath]
    : [findInPath, findStandard];
  for (const step of ordered) {
    const found = step();
    if (found !== null) return found;
  }
  return null;
};

export const resolveSshBinary = (
  platform: NodeJS.Platform = process.platform,
): string | null => {
  if (platform === 'win32') {
    const sysRoot = resolveWindowsSystemRoot();
    return resolveAbsoluteBinary(
      'ssh',
      [win32.join(sysRoot, 'System32', 'OpenSSH', 'ssh.exe')],
      platform,
    );
  }
  return resolveAbsoluteBinary(
    'ssh',
    ['/usr/bin/ssh', '/usr/local/bin/ssh'],
    platform,
  );
};

export const resolveLocalMongoBinary = (
  tool: 'mongodump' | 'mongorestore' | 'mongosh',
  platform: NodeJS.Platform = process.platform,
): string | null => {
  const std =
    platform === 'win32'
      ? []
      : [
          `/opt/homebrew/bin/${tool}`,
          `/usr/local/bin/${tool}`,
          `/usr/bin/${tool}`,
        ];
  return resolveAbsoluteBinary(tool, std, platform, {
    preferStandardFirst: false,
  });
};

export const resolveContainerBinary = (
  preferred?: string,
  platform: NodeJS.Platform = process.platform,
): { runtime: 'podman' | 'docker'; bin: string } | null => {
  if (
    preferred &&
    (preferred.startsWith('/') || WIN32_ABS_DIR_RE.test(preferred))
  ) {
    if (isExecutableFile(preferred, platform)) {
      const runtime = preferred.toLowerCase().includes('docker')
        ? 'docker'
        : 'podman';
      return { runtime, bin: preferred };
    }
  }
  const podman = resolveAbsoluteBinary(
    'podman',
    platform === 'win32'
      ? []
      : [
          '/opt/homebrew/bin/podman',
          '/usr/local/bin/podman',
          '/usr/bin/podman',
        ],
    platform,
    { preferStandardFirst: false },
  );
  if (podman !== null) return { runtime: 'podman', bin: podman };
  const docker = resolveAbsoluteBinary(
    'docker',
    platform === 'win32'
      ? []
      : [
          '/opt/homebrew/bin/docker',
          '/usr/local/bin/docker',
          '/usr/bin/docker',
        ],
    platform,
    { preferStandardFirst: false },
  );
  if (docker !== null) return { runtime: 'docker', bin: docker };
  return null;
};

export type CleanupTask = () => void | Promise<void>;

export interface CleanupManager {
  readonly cancelled: boolean;
  readonly signal: AbortSignal;
  trackChild: (child: ChildProcess) => () => void;
  addHook: (hook: CleanupTask) => () => void;
  addSyncPath: (path: string) => () => void;
  cleanupAll: () => Promise<void>;
  dispose: () => void;
}

const waitForChildExit = (child: ChildProcess, waitMs: number): Promise<void> =>
  new Promise<void>((resolve) => {
    if (child.exitCode !== null || child.signalCode !== null) {
      resolve();
      return;
    }
    const timer = setTimeout(() => {
      child.off('exit', onExit);
      resolve();
    }, waitMs);
    timer.unref?.();
    const onExit = (): void => {
      clearTimeout(timer);
      resolve();
    };
    child.once('exit', onExit);
  });

export const killChildGracefully = async (
  child: ChildProcess,
  waitMs = 300,
): Promise<void> => {
  if (child.exitCode !== null || child.signalCode !== null) return;
  try {
    child.kill('SIGTERM');
  } catch {
    return;
  }
  await waitForChildExit(child, waitMs);
  if (child.exitCode === null && child.signalCode === null) {
    try {
      child.kill('SIGKILL');
    } catch {
      return;
    }
    await waitForChildExit(child, 1500);
  }
};

/** 统一资源与信号回收器 (托管子进程、临时目录、异步清理钩子与 SIGINT/SIGTERM) */
export const createCleanupManager = (
  externalSignal?: AbortSignal,
  onSignalCancel?: () => void,
): CleanupManager => {
  const children = new Set<ChildProcess>();
  const hooks: CleanupTask[] = [];
  const syncPaths = new Set<string>();
  const controller = new AbortController();
  let cancelled = externalSignal?.aborted === true;
  if (cancelled) controller.abort();
  let cleaning: Promise<void> | null = null;
  let disposed = false;

  const forceKillAll = (): void => {
    for (const child of children) {
      try {
        if (child.exitCode === null && child.signalCode === null) {
          child.kill('SIGKILL');
        }
      } catch {
        // ignore
      }
    }
  };

  const triggerCancel = (): void => {
    if (cancelled) {
      // 二次 SIGINT / SIGTERM 立即升级 SIGKILL 彻底杜绝卡死
      forceKillAll();
      return;
    }
    cancelled = true;
    controller.abort();
    onSignalCancel?.();
    for (const child of children) {
      void killChildGracefully(child, 500);
    }
  };

  const onSigInt = (): void => {
    triggerCancel();
  };
  const onSigTerm = (): void => {
    triggerCancel();
  };
  const onAbort = (): void => {
    triggerCancel();
  };

  process.on('SIGINT', onSigInt);
  process.on('SIGTERM', onSigTerm);
  externalSignal?.addEventListener('abort', onAbort, { once: true });

  const cleanupAll = async (): Promise<void> => {
    if (cleaning !== null) return cleaning;
    cleaning = (async () => {
      const active = [...children];
      children.clear();
      await Promise.all(active.map((c) => killChildGracefully(c)));

      const pendingHooks = hooks.splice(0).reverse();
      for (const hook of pendingHooks) {
        try {
          await Promise.race([
            Promise.resolve(hook()),
            new Promise<void>((resolve) => {
              const t = setTimeout(resolve, 5000);
              t.unref?.();
            }),
          ]);
        } catch {
          // 单个清理失败不阻断其余 LIFO 清理
        }
      }
      for (const p of syncPaths) {
        try {
          rmSync(p, { recursive: true, force: true });
        } catch {
          // best-effort cleanup
        }
      }
      syncPaths.clear();
    })();
    try {
      await cleaning;
    } finally {
      cleaning = null;
    }
  };

  const dispose = (): void => {
    if (disposed) return;
    disposed = true;
    process.off('SIGINT', onSigInt);
    process.off('SIGTERM', onSigTerm);
    externalSignal?.removeEventListener('abort', onAbort);
  };

  return {
    get cancelled() {
      return cancelled;
    },
    get signal() {
      return controller.signal;
    },
    trackChild(child: ChildProcess) {
      children.add(child);
      if (cancelled) {
        void killChildGracefully(child, 200);
      }
      return () => {
        children.delete(child);
      };
    },
    addHook(hook: CleanupTask) {
      hooks.push(hook);
      let removed = false;
      return () => {
        if (removed) return;
        removed = true;
        const idx = hooks.lastIndexOf(hook);
        if (idx !== -1) hooks.splice(idx, 1);
      };
    },
    addSyncPath(path: string) {
      syncPaths.add(path);
      return () => {
        syncPaths.delete(path);
      };
    },
    cleanupAll,
    dispose,
  };
};

/** 创建独享 0700 临时目录并写入 0600 凭据文件, 执行完毕或收到信号时无条件删除 */
export const withTempSecretConfigFile = async <T>(
  prefix: string,
  content: string,
  cleanup: CleanupManager | undefined,
  fn: (dir: string, filePath: string) => Promise<T>,
): Promise<T> => {
  const dir = await mkdtemp(join(tmpdir(), `${prefix}-`));
  const removeSync = cleanup?.addSyncPath(dir);
  try {
    await chmod(dir, 0o700).catch(() => undefined);
    const filePath = join(dir, 'tool.yml');
    await writeFile(filePath, content, { mode: 0o600 });
    await chmod(filePath, 0o600).catch(() => undefined);
    return await fn(dir, filePath);
  } finally {
    removeSync?.();
    await rm(dir, { recursive: true, force: true }).catch(() => undefined);
  }
};

/** 将子进程报错信息安全脱敏并包装为 `MigrateError` */
export const wrapRedactedError = (
  code: MigrateError['code'],
  prefix: string,
  rawDetail: string,
  secrets: readonly string[],
  locale?: CoddLocale,
): MigrateError => {
  const clean = redactMongoUris(rawDetail.trim(), secrets);
  return new MigrateError(
    code,
    clean
      ? `${prefix}: ${clean}`
      : loc(
          locale,
          `${prefix} (无详细输出)`,
          `${prefix} (no diagnostic output)`,
        ),
  );
};

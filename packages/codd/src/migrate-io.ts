/**
 * 无 Shell 子进程执行、流式 `dump | restore` 管道、归档完整性校验 (gzip + SHA-256)
 * 与磁盘可用空间门禁模块。
 */
import { type ChildProcess, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { closeSync, createReadStream, openSync, readSync } from 'node:fs';
import { chmod, mkdtemp, rm, statfs } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Transform, Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { createGunzip } from 'node:zlib';

import { type CleanupManager, killChildGracefully } from './migrate-exec.ts';
import { MigrateError } from './migrate-types.ts';

/** 子进程 stdout + stderr 累计输出上限 (防异常/恶意输出撑爆内存) */
export const MAX_SPAWN_OUTPUT_BYTES = 16 * 1024 * 1024;

export interface SpawnCheckedResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
  cancelled: boolean;
}

/** 无 Shell 安全派生子进程 (支持 stdin 投喂或文件直通流、超时、清理托管与输出收集) */
export const spawnChecked = (opts: {
  bin: string;
  args: readonly string[];
  env?: NodeJS.ProcessEnv;
  stdinData?: string | Buffer;
  stdinFilePath?: string;
  timeoutMs?: number;
  cleanup?: CleanupManager;
  cwd?: string;
  maxOutputBytes?: number;
}): Promise<SpawnCheckedResult> =>
  new Promise((resolve, reject) => {
    if (opts.cleanup?.cancelled) {
      resolve({
        code: 130,
        stdout: '',
        stderr: '',
        timedOut: false,
        cancelled: true,
      });
      return;
    }
    const hasStdin =
      opts.stdinData !== undefined || opts.stdinFilePath !== undefined;
    const child = spawn(opts.bin, opts.args, {
      cwd: opts.cwd,
      env: opts.env ?? process.env,
      shell: false,
      windowsHide: true,
      stdio: [hasStdin ? 'pipe' : 'ignore', 'pipe', 'pipe'],
    });
    const untrack = opts.cleanup?.trackChild(child);
    const maxOutputBytes = opts.maxOutputBytes ?? MAX_SPAWN_OUTPUT_BYTES;
    let stdout = '';
    let stderr = '';
    let receivedBytes = 0;
    let settled = false;
    let timedOut = false;
    let fileStream: ReturnType<typeof createReadStream> | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let killTimer: ReturnType<typeof setTimeout> | undefined;
    let closeFallback: ReturnType<typeof setTimeout> | undefined;
    let exited = false;
    let exitCode: number | null | undefined;
    let stdoutClosed = !child.stdout;
    let stderrClosed = !child.stderr;
    const clearTimers = (): void => {
      if (timer !== undefined) clearTimeout(timer);
      if (killTimer !== undefined) clearTimeout(killTimer);
      if (closeFallback !== undefined) clearTimeout(closeFallback);
    };
    const finalize = (code: number | null): void => {
      if (settled) return;
      settled = true;
      fileStream?.destroy();
      clearTimers();
      untrack?.();
      resolve({
        code: code ?? (opts.cleanup?.cancelled ? 130 : 1),
        stdout,
        stderr,
        timedOut,
        cancelled: opts.cleanup?.cancelled === true,
      });
    };
    const maybeFinalize = (): void => {
      if (exited && stdoutClosed && stderrClosed) {
        finalize(exitCode ?? null);
      }
    };
    if (opts.timeoutMs !== undefined && opts.timeoutMs > 0) {
      timer = setTimeout(() => {
        timedOut = true;
        try {
          child.kill('SIGTERM');
        } catch {
          // ignore
        }
        killTimer = setTimeout(() => {
          if (child.exitCode === null && child.signalCode === null) {
            try {
              child.kill('SIGKILL');
            } catch {
              // ignore
            }
          }
        }, 500);
        killTimer.unref?.();
      }, opts.timeoutMs);
      timer.unref?.();
    }
    const failOutputLimit = (): void => {
      if (settled) return;
      settled = true;
      fileStream?.destroy();
      clearTimers();
      untrack?.();
      try {
        child.kill('SIGKILL');
      } catch {
        // ignore
      }
      reject(
        new MigrateError(
          'MIGRATE_ERROR',
          `Subprocess output exceeded ${maxOutputBytes} byte limit (${opts.bin})`,
          { bin: opts.bin, limitBytes: maxOutputBytes },
        ),
      );
    };
    const collect = (chunk: string, sink: 'stdout' | 'stderr'): void => {
      if (settled) return;
      receivedBytes += Buffer.byteLength(chunk, 'utf8');
      if (receivedBytes > maxOutputBytes) {
        failOutputLimit();
        return;
      }
      if (sink === 'stdout') stdout += chunk;
      else stderr += chunk;
    };
    child.stdout?.setEncoding('utf8');
    child.stderr?.setEncoding('utf8');
    child.stdout?.on('data', (chunk: string) => collect(chunk, 'stdout'));
    child.stderr?.on('data', (chunk: string) => collect(chunk, 'stderr'));
    child.stdout?.on('close', () => {
      stdoutClosed = true;
      maybeFinalize();
    });
    child.stderr?.on('close', () => {
      stderrClosed = true;
      maybeFinalize();
    });
    if (child.stdin) {
      child.stdin.on('error', () => {
        // 子进程提前关闭管道时由 close 事件处理
      });
      if (opts.stdinFilePath !== undefined) {
        fileStream = createReadStream(opts.stdinFilePath);
        fileStream.on('error', (err) => {
          stderr += `\n${err.message}`;
          try {
            child.stdin?.destroy();
          } catch {
            // ignore
          }
        });
        fileStream.pipe(child.stdin);
      } else if (opts.stdinData !== undefined) {
        child.stdin.end(opts.stdinData);
      }
    }
    child.on('error', (err) => {
      if (settled) return;
      settled = true;
      fileStream?.destroy();
      clearTimers();
      untrack?.();
      reject(err);
    });
    child.on('exit', (code) => {
      exited = true;
      exitCode = code;
      if (settled) return;
      // 兜底: 若运行时的 ChildProcess close 事件丢失, 待流关闭或短宽限后主动收尾
      closeFallback = setTimeout(() => finalize(exitCode ?? null), 500);
      closeFallback.unref?.();
      maybeFinalize();
    });
    child.on('close', (code) => {
      finalize(code);
    });
  });

export interface StreamPipeResult {
  dumpCode: number;
  restoreCode: number;
  firstFailedSide?: 'dump' | 'restore';
  dumpStderr: string;
  restoreStderr: string;
  bytesStreamed: number;
  sha256: string;
  cancelled: boolean;
}

/** 流式 `mongodump | mongorestore` 管道执行器 (实时计算字节数与 SHA-256, 任一端出错双向终止) */
export const spawnStreamingPipe = async (opts: {
  dumpBin: string;
  dumpArgs: readonly string[];
  dumpEnv?: NodeJS.ProcessEnv;
  restoreBin: string;
  restoreArgs: readonly string[];
  restoreEnv?: NodeJS.ProcessEnv;
  cleanup?: CleanupManager;
}): Promise<StreamPipeResult> => {
  if (opts.cleanup?.cancelled) {
    return {
      dumpCode: 130,
      restoreCode: 130,
      dumpStderr: '',
      restoreStderr: '',
      bytesStreamed: 0,
      sha256: '',
      cancelled: true,
    };
  }
  const dumpChild = spawn(opts.dumpBin, opts.dumpArgs, {
    env: opts.dumpEnv ?? process.env,
    shell: false,
    windowsHide: true,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const restoreChild = spawn(opts.restoreBin, opts.restoreArgs, {
    env: opts.restoreEnv ?? process.env,
    shell: false,
    windowsHide: true,
    stdio: ['pipe', 'ignore', 'pipe'],
  });
  const untrackDump = opts.cleanup?.trackChild(dumpChild);
  const untrackRestore = opts.cleanup?.trackChild(restoreChild);

  let dumpStderr = '';
  let restoreStderr = '';
  dumpChild.stderr.setEncoding('utf8');
  restoreChild.stderr.setEncoding('utf8');
  dumpChild.stderr.on('data', (c: string) => {
    dumpStderr += c;
  });
  restoreChild.stderr.on('data', (c: string) => {
    restoreStderr += c;
  });

  const hash = createHash('sha256');
  let bytesStreamed = 0;
  const tap = new Transform({
    transform(chunk: Buffer, _enc, cb) {
      bytesStreamed += chunk.length;
      hash.update(chunk);
      cb(null, chunk);
    },
  });

  let firstFailedSide: 'dump' | 'restore' | undefined;
  const waitExit = (
    child: ChildProcess,
    side: 'dump' | 'restore',
  ): Promise<number> =>
    new Promise((resolve, reject) => {
      child.on('error', (err) => {
        firstFailedSide ??= side;
        reject(err);
      });
      child.on('close', (code) => {
        const exitCode = code ?? 1;
        if (exitCode !== 0) firstFailedSide ??= side;
        resolve(exitCode);
      });
    });

  const dumpExitPromise = waitExit(dumpChild, 'dump');
  const restoreExitPromise = waitExit(restoreChild, 'restore');

  try {
    await pipeline(dumpChild.stdout, tap, restoreChild.stdin);
  } catch {
    await Promise.all([
      killChildGracefully(dumpChild),
      killChildGracefully(restoreChild),
    ]);
  }

  const [dumpCode, restoreCode] = await Promise.all([
    dumpExitPromise.catch(() => 1),
    restoreExitPromise.catch(() => 1),
  ]);
  untrackDump?.();
  untrackRestore?.();

  return {
    dumpCode,
    restoreCode,
    ...(firstFailedSide ? { firstFailedSide } : {}),
    dumpStderr,
    restoreStderr,
    bytesStreamed,
    sha256: hash.digest('hex'),
    cancelled: opts.cleanup?.cancelled === true,
  };
};

/** 探测文件头魔数是否为 gzip (`1f 8b`) */
export const isGzipFile = (filePath: string): boolean => {
  const fd = openSync(filePath, 'r');
  try {
    const buf = Buffer.alloc(2);
    const bytesRead = readSync(fd, buf, 0, 2, 0);
    return bytesRead >= 2 && buf[0] === 0x1f && buf[1] === 0x8b;
  } finally {
    closeSync(fd);
  }
};

/** 流式校验 gzip 归档可完整无损解压 (支持 AbortSignal 中断) */
export const verifyGzipFile = async (
  filePath: string,
  signal?: AbortSignal,
): Promise<void> => {
  const sink = new Writable({
    write(_chunk, _enc, cb) {
      cb();
    },
  });
  if (signal !== undefined) {
    await pipeline(createReadStream(filePath), createGunzip(), sink, {
      signal,
    });
  } else {
    await pipeline(createReadStream(filePath), createGunzip(), sink);
  }
};

/** 流式计算本地文件 SHA-256 摘要 (支持 AbortSignal 中断) */
export const computeFileSha256 = async (
  filePath: string,
  signal?: AbortSignal,
): Promise<string> => {
  const hash = createHash('sha256');
  const sink = new Writable({
    write(chunk: Buffer, _enc, cb) {
      hash.update(chunk);
      cb();
    },
  });
  if (signal !== undefined) {
    await pipeline(createReadStream(filePath), sink, { signal });
  } else {
    await pipeline(createReadStream(filePath), sink);
  }
  return hash.digest('hex');
};

export const formatBytes = (bytes: number): string => {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
};

export interface FsStatLike {
  bavail: number | bigint;
  bsize: number | bigint;
  frsize?: number | bigint;
}

/** 校验目录所在挂载点可用磁盘空间是否满足底线 + 预估体积 */
export const checkDirectoryDiskSpace = async (opts: {
  dir: string;
  minFreeMb: number;
  estimatedBytes: number;
  readFs?: (p: string) => Promise<FsStatLike>;
}): Promise<{
  availableBytes: number;
  requiredBytes: number;
  sufficient: boolean;
}> => {
  const readFs = opts.readFs ?? statfs;
  const info = await readFs(opts.dir);
  const frsize = Number(info.frsize ?? 0);
  const unit = frsize > 0 ? frsize : Number(info.bsize);
  const availableBytes = Number(info.bavail) * unit;
  const requiredBytes =
    Math.max(0, opts.minFreeMb) * 1024 * 1024 +
    Math.max(0, Math.ceil(opts.estimatedBytes));
  return {
    availableBytes,
    requiredBytes,
    sufficient:
      opts.minFreeMb <= 0 && opts.estimatedBytes <= 0
        ? true
        : availableBytes >= requiredBytes,
  };
};

export const createStagingTempDir = async (
  cleanup?: CleanupManager,
): Promise<{
  dir: string;
  release: () => Promise<void>;
  detachFromCleanup: () => void;
}> => {
  const dir = await mkdtemp(join(tmpdir(), 'codd-migrate-stage-'));
  await chmod(dir, 0o700).catch(() => undefined);
  const removeSync = cleanup?.addSyncPath(dir);
  return {
    dir,
    detachFromCleanup: () => {
      removeSync?.();
    },
    release: async () => {
      removeSync?.();
      await rm(dir, { recursive: true, force: true }).catch(() => undefined);
    },
  };
};

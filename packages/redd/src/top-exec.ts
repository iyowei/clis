/**
 * `redd top` 绝对路径二进制解析与子进程执行辅助 (防 Windows cwd 劫持, 内部模块)。
 */
import { spawn } from 'node:child_process';
import { accessSync, constants, statSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import { RedisTopError } from './top-types.ts';

const WIN32_ABS_DIR_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const WIN32_DRIVE_ABS_RE = /^[A-Za-z]:[/\\]/;

const isExecutable = (p: string): boolean => {
  try {
    if (!statSync(p).isFile()) return false;
    if (process.platform !== 'win32') accessSync(p, constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

const resolveAbsoluteBin = (
  name: string,
  standardPaths: readonly string[],
  preferStandard = true,
): string | null => {
  const isWin = process.platform === 'win32';
  const findStd = (): string | null => {
    for (const p of standardPaths) {
      if (isExecutable(p)) return p;
    }
    return null;
  };
  const findPath = (): string | null => {
    const raw = process.env.PATH?.trim() || process.env.Path?.trim() || '';
    const sep = isWin ? ';' : ':';
    const api = isWin ? win32 : posix;
    const exts = isWin ? ['.exe', '.cmd', '.com'] : [''];
    for (const dir of raw.split(sep)) {
      const clean = dir.trim().replace(/^"|"$/g, '');
      if (!clean) continue;
      const isAbs = isWin
        ? WIN32_ABS_DIR_RE.test(clean)
        : clean.startsWith('/');
      if (!isAbs) continue;
      for (const ext of exts) {
        const cand = api.join(clean, `${name}${ext}`);
        if (isExecutable(cand)) return cand;
      }
    }
    return null;
  };
  const steps = preferStandard ? [findStd, findPath] : [findPath, findStd];
  for (const s of steps) {
    const found = s();
    if (found) return found;
  }
  return null;
};

export const resolveReddSshBin = (): string | null => {
  if (process.platform === 'win32') {
    const sysRoot =
      [process.env.SystemRoot, process.env.SYSTEMROOT, process.env.WINDIR].find(
        (v) => v && WIN32_DRIVE_ABS_RE.test(v.trim()),
      ) ?? 'C:\\Windows';
    return resolveAbsoluteBin('ssh', [
      win32.join(sysRoot, 'System32', 'OpenSSH', 'ssh.exe'),
    ]);
  }
  return resolveAbsoluteBin('ssh', ['/usr/bin/ssh', '/usr/local/bin/ssh']);
};

export const resolveReddContainerBin = (preferred?: string): string | null => {
  if (
    preferred &&
    (preferred.startsWith('/') || WIN32_ABS_DIR_RE.test(preferred)) &&
    isExecutable(preferred)
  ) {
    return preferred;
  }
  const std = (bin: string) =>
    process.platform === 'win32'
      ? []
      : [
          `/opt/homebrew/bin/${bin}`,
          `/usr/local/bin/${bin}`,
          `/usr/bin/${bin}`,
        ];
  return (
    resolveAbsoluteBin('podman', std('podman'), false) ??
    resolveAbsoluteBin('docker', std('docker'), false)
  );
};

export interface ExecResult {
  code: number | null;
  stdout: string;
  stderr: string;
}

/** 探针子进程 stdout + stderr 累计输出上限 (防异常/恶意输出撑爆内存) */
export const MAX_PROBE_OUTPUT_BYTES = 16 * 1024 * 1024;

export const runReddExec = (opts: {
  bin: string;
  args: readonly string[];
  env?: NodeJS.ProcessEnv;
  timeoutMs: number;
  signal?: AbortSignal;
  maxOutputBytes?: number;
}): Promise<ExecResult> =>
  new Promise<ExecResult>((resolve, reject) => {
    if (opts.signal?.aborted) {
      reject(new RedisTopError('CANCELLED', 'Cancelled'));
      return;
    }
    const maxOutputBytes = opts.maxOutputBytes ?? MAX_PROBE_OUTPUT_BYTES;
    const child = spawn(opts.bin, [...opts.args], {
      env: opts.env ?? process.env,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const outChunks: Buffer[] = [];
    const errChunks: Buffer[] = [];
    let receivedBytes = 0;
    let settled = false;
    let timedOut = false;

    const cleanup = (): void => {
      clearTimeout(timer);
      opts.signal?.removeEventListener('abort', onAbort);
    };
    const onAbort = (): void => {
      if (settled) return;
      settled = true;
      cleanup();
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore
      }
      reject(new RedisTopError('CANCELLED', 'Cancelled'));
    };
    opts.signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(() => {
      if (settled) return;
      timedOut = true;
      try {
        child.kill('SIGKILL');
      } catch {
        // ignore
      }
    }, opts.timeoutMs);
    timer.unref?.();

    const collect = (target: Buffer[], chunk: Buffer): void => {
      if (settled) return;
      receivedBytes += chunk.length;
      if (receivedBytes > maxOutputBytes) {
        settled = true;
        cleanup();
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
        reject(
          new RedisTopError(
            'PROBE_ERROR',
            `Redis probe output exceeded ${maxOutputBytes} byte limit`,
          ),
        );
        return;
      }
      target.push(chunk);
    };

    child.stdout.on('data', (c: Buffer) => collect(outChunks, c));
    child.stderr.on('data', (c: Buffer) => collect(errChunks, c));
    child.on('error', (err) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(err);
    });
    child.on('close', (code) => {
      if (settled) return;
      settled = true;
      cleanup();
      if (timedOut) {
        reject(new Error(`Timed out after ${opts.timeoutMs}ms`));
        return;
      }
      resolve({
        code,
        stdout: Buffer.concat(outChunks).toString('utf8'),
        stderr: Buffer.concat(errChunks).toString('utf8'),
      });
    });
  });

/**
 * 单批 `du -sk --` 子进程执行与超时/取消击杀 (内部模块, 供 `size-du.ts` 消费)。
 */
import { spawn } from 'node:child_process';

export interface DuRunResult {
  stdout: string;
  stderr: string;
  exitCode: number | null;
  signal: NodeJS.Signals | null;
  spawnError: Error | null;
  timedOut?: boolean;
}

export interface DuRunOptions {
  timeoutMs: number;
  killGraceMs: number;
  signal?: AbortSignal;
}

/** spawn 一次 `du -sk --` 汇总本批 target, 固定 C locale 并按 UTF-8 收回 stdout / stderr (带超时与取消击杀) */
export function runDu(
  bin: string,
  targets: string[],
  env: NodeJS.ProcessEnv,
  options: DuRunOptions,
): Promise<DuRunResult> {
  if (options.signal?.aborted) {
    return Promise.resolve({
      stdout: '',
      stderr: '',
      exitCode: null,
      signal: 'SIGTERM',
      spawnError: null,
      timedOut: false,
    });
  }
  return new Promise((resolve) => {
    const child = spawn(bin, ['-sk', '--', ...targets], {
      stdio: ['ignore', 'pipe', 'pipe'],
      env,
    });
    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');
    const outChunks: string[] = [];
    const errChunks: string[] = [];
    let settled = false;
    let timedOut = false;
    let killStarted = false;
    let timeoutTimer: ReturnType<typeof setTimeout> | null = null;
    let killTimer: ReturnType<typeof setTimeout> | null = null;
    let hardTimer: ReturnType<typeof setTimeout> | null = null;

    const clearTimers = (): void => {
      if (timeoutTimer !== null) clearTimeout(timeoutTimer);
      if (killTimer !== null) clearTimeout(killTimer);
      if (hardTimer !== null) clearTimeout(hardTimer);
      timeoutTimer = null;
      killTimer = null;
      hardTimer = null;
    };
    const finish = (result: DuRunResult): void => {
      if (settled) return;
      settled = true;
      clearTimers();
      options.signal?.removeEventListener('abort', onAbort);
      resolve(result);
    };
    const terminate = (): void => {
      if (killStarted || settled) return;
      killStarted = true;
      try {
        child.kill('SIGTERM');
      } catch {
        // 子进程已退出或不可信号化
      }
      killTimer = setTimeout(() => {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
        hardTimer = setTimeout(() => {
          finish({
            stdout: outChunks.join(''),
            stderr: errChunks.join(''),
            exitCode: null,
            signal: 'SIGKILL',
            spawnError: null,
            timedOut,
          });
        }, options.killGraceMs);
      }, options.killGraceMs);
    };
    const onAbort = (): void => {
      terminate();
    };

    timeoutTimer = setTimeout(() => {
      timedOut = true;
      terminate();
    }, options.timeoutMs);
    options.signal?.addEventListener('abort', onAbort, { once: true });

    child.stdout.on('data', (chunk: string) => outChunks.push(chunk));
    child.stderr.on('data', (chunk: string) => errChunks.push(chunk));
    child.on('error', (error) => {
      finish({
        stdout: outChunks.join(''),
        stderr: errChunks.join(''),
        exitCode: null,
        signal: null,
        spawnError: error,
        timedOut,
      });
    });
    child.on('close', (exitCode, signal) => {
      finish({
        stdout: outChunks.join(''),
        stderr: errChunks.join(''),
        exitCode,
        signal,
        spawnError: null,
        timedOut,
      });
    });
  });
}

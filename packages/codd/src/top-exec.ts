/**
 * `codd top` 探针子进程带 stdin 执行辅助 (内部模块):
 * 超时/取消强杀、stdout+stderr 累计输出上限防护, 零裸命令 (调用方传入已解析的绝对路径二进制)。
 */
import { spawn } from 'node:child_process';

import { MongoTopError } from './top-types.ts';

export interface ExecResult {
  code: number | null;
  stdout: string;
  stderr: string;
}

/** 探针子进程 stdout + stderr 累计输出上限 (防异常/恶意输出撑爆内存) */
export const MAX_PROBE_OUTPUT_BYTES = 16 * 1024 * 1024;

export const execWithStdin = (opts: {
  bin: string;
  args: readonly string[];
  stdinData: string;
  env?: NodeJS.ProcessEnv;
  timeoutMs: number;
  signal?: AbortSignal;
  maxOutputBytes?: number;
}): Promise<ExecResult> =>
  new Promise<ExecResult>((resolve, reject) => {
    if (opts.signal?.aborted) {
      reject(new MongoTopError('CANCELLED', 'Cancelled'));
      return;
    }
    const maxOutputBytes = opts.maxOutputBytes ?? MAX_PROBE_OUTPUT_BYTES;
    const child = spawn(opts.bin, [...opts.args], {
      env: opts.env ?? process.env,
      stdio: ['pipe', 'pipe', 'pipe'],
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
    const killChild = (sig: NodeJS.Signals): void => {
      try {
        child.kill(sig);
      } catch {
        // ignore
      }
    };
    const onAbort = (): void => {
      if (settled) return;
      settled = true;
      cleanup();
      killChild('SIGTERM');
      reject(new MongoTopError('CANCELLED', 'Cancelled'));
    };
    opts.signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(() => {
      if (settled) return;
      timedOut = true;
      killChild('SIGKILL');
    }, opts.timeoutMs);
    timer.unref?.();

    const collect = (target: Buffer[], chunk: Buffer): void => {
      if (settled) return;
      receivedBytes += chunk.length;
      if (receivedBytes > maxOutputBytes) {
        settled = true;
        cleanup();
        killChild('SIGKILL');
        reject(
          new Error(
            `MongoDB probe output exceeded ${maxOutputBytes} byte limit`,
          ),
        );
        return;
      }
      target.push(chunk);
    };

    child.stdout.on('data', (chunk: Buffer) => collect(outChunks, chunk));
    child.stderr.on('data', (chunk: Buffer) => collect(errChunks, chunk));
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

    child.stdin.on('error', () => {
      // ignore EPIPE if child exits early
    });
    child.stdin.end(opts.stdinData, 'utf8');
  });

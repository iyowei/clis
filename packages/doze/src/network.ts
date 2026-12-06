/**
 * `@iyowei/doze` 底层 TCP 端口可达性探测 (用于在线预检与下线确认轮询, 零第三方依赖)。
 */
import { createConnection } from 'node:net';

import type { TcpProbeResult } from './types.ts';

/** 探测目标主机指定 TCP 端口是否可达并测量耗时 (支持 `AbortSignal` 即时断开释放句柄) */
export function probeTcpPort(
  host: string,
  port: number,
  timeoutMs = 1_500,
  signal?: AbortSignal,
): Promise<TcpProbeResult> {
  if (signal?.aborted === true) {
    return Promise.resolve({
      reachable: false,
      latencyMs: 0,
      reason: 'aborted',
    });
  }
  const started = Date.now();
  return new Promise((resolve) => {
    let settled = false;
    const socket = createConnection({ host, port });

    const finish = (reachable: boolean, reason?: string): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      socket.removeAllListeners();
      socket.destroy();
      resolve({
        reachable,
        latencyMs: Math.max(0, Date.now() - started),
        ...(reason !== undefined ? { reason } : {}),
      });
    };

    const onAbort = (): void => finish(false, 'aborted');
    signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(
      () => finish(false, 'timeout'),
      Math.max(50, timeoutMs),
    );
    socket.once('connect', () => finish(true));
    socket.once('error', (error: NodeJS.ErrnoException) =>
      finish(false, error.code ?? error.message),
    );
  });
}

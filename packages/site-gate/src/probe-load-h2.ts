/**
 * 内置零外依 HTTP/2 多路复用压测子模块 (`probe-load-h2.ts`):
 * 负责 SSRF IP 钉选 TLS ALPN 协商、池化 `node:http2` 并发流执行与延迟分位数统计。
 */
import { type ClientHttp2Session, connect as http2Connect } from 'node:http2';
import { isIP, connect as netConnect } from 'node:net';
import { connect as tlsConnect } from 'node:tls';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import type {
  LoadLatencyStats,
  LoadRunMetrics,
} from './probe-load-adapters.ts';
import type { ResolvedHostPin } from './security.ts';

export const MAX_LOAD_WIRE_BYTES = 512 * 1024;

export interface BuiltinLoadOutcome extends LoadRunMetrics {
  readonly runnerUsed: 'builtin-h2' | 'builtin-h1';
  readonly protocol: 'h2' | 'http/1.1';
  readonly elapsedMs: number;
  readonly ttfbLatency: LoadLatencyStats;
  readonly totalBytes: number;
  readonly throughputBytesPerSec: number;
}

export interface SingleLoadSample {
  readonly status: number;
  readonly ok: boolean;
  readonly ttfbMs: number;
  readonly totalMs: number;
  readonly bytes: number;
}

/** 计算排序延迟样本的最小/中位/p95/p99/最大毫秒值 (纯函数) */
export function computeLatencyStats(
  samplesMs: readonly number[],
): LoadLatencyStats {
  if (samplesMs.length === 0) {
    return { minMs: 0, p50Ms: 0, p95Ms: 0, p99Ms: 0, maxMs: 0 };
  }
  const sorted = [...samplesMs].sort((a, b) => a - b);
  const pick = (pct: number): number => {
    const idx = Math.min(
      sorted.length - 1,
      Math.max(0, Math.ceil((pct / 100) * sorted.length) - 1),
    );
    return Math.round(sorted[idx]! * 100) / 100;
  };
  return {
    minMs: Math.round(sorted[0]! * 100) / 100,
    p50Ms: pick(50),
    p95Ms: pick(95),
    p99Ms: pick(99),
    maxMs: Math.round(sorted[sorted.length - 1]! * 100) / 100,
  };
}

export function resolveLoadPort(parsedUrl: URL): number {
  if (parsedUrl.port !== '') return Number(parsedUrl.port);
  return parsedUrl.protocol === 'https:' ? 443 : 80;
}

/** 通过 SSRF IP 钉选 TLS 握手探测服务端是否协商 HTTP/2 (`h2`) ALPN */
export async function probeHttpsAlpn(options: {
  readonly pin: ResolvedHostPin;
  readonly parsedUrl: URL;
  readonly ca?: string | Buffer;
  readonly timeoutMs: number;
  readonly signal?: AbortSignal;
}): Promise<string | null> {
  if (options.parsedUrl.protocol !== 'https:') return null;
  if (options.signal?.aborted === true) return null;
  const cleanHost = options.parsedUrl.hostname.replace(/^\[|\]$/g, '');
  const port = resolveLoadPort(options.parsedUrl);

  return await new Promise<string | null>((resolvePromise) => {
    let settled = false;
    let sock: ReturnType<typeof tlsConnect> | null = null;
    const finish = (val: string | null): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      options.signal?.removeEventListener('abort', onAbort);
      try {
        sock?.destroy();
      } catch {
        // ignore
      }
      resolvePromise(val);
    };
    const onAbort = (): void => finish(null);
    options.signal?.addEventListener('abort', onAbort, { once: true });
    const timer = setTimeout(
      () => finish(null),
      Math.min(options.timeoutMs, 3000),
    );

    try {
      sock = tlsConnect(
        {
          host: options.pin.address,
          port,
          ...(isIP(cleanHost) === 0 ? { servername: cleanHost } : {}),
          ...(options.ca !== undefined ? { ca: options.ca } : {}),
          ALPNProtocols: ['h2', 'http/1.1'],
        },
        () => {
          const alpn =
            typeof sock?.alpnProtocol === 'string' && sock.alpnProtocol !== ''
              ? sock.alpnProtocol
              : null;
          finish(alpn);
        },
      );
      sock.once('error', () => finish(null));
    } catch {
      finish(null);
    }
  });
}

function executeH2Stream(options: {
  readonly session: ClientHttp2Session;
  readonly pathAndQuery: string;
  readonly timeoutMs: number;
  readonly signal?: AbortSignal;
}): Promise<SingleLoadSample> {
  const startedAt = performance.now();
  return new Promise<SingleLoadSample>((resolvePromise) => {
    let settled = false;
    let status = 0;
    let ttfbMs = 0;
    let bytes = 0;
    let stream: ReturnType<ClientHttp2Session['request']> | null = null;

    const finish = (sample: SingleLoadSample): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      options.signal?.removeEventListener('abort', onAbort);
      resolvePromise(sample);
    };

    const failNow = (): void => {
      const totalMs = performance.now() - startedAt;
      try {
        stream?.close();
      } catch {
        // ignore
      }
      finish({
        status: 0,
        ok: false,
        ttfbMs: ttfbMs > 0 ? ttfbMs : totalMs,
        totalMs,
        bytes,
      });
    };

    const onAbort = (): void => failNow();
    options.signal?.addEventListener('abort', onAbort, { once: true });
    const timer = setTimeout(failNow, Math.max(300, options.timeoutMs));

    try {
      stream = options.session.request({
        ':method': 'GET',
        ':path': options.pathAndQuery,
        'accept-encoding': 'br, gzip',
      });
      stream.on('response', (headers) => {
        ttfbMs = performance.now() - startedAt;
        status = Number(headers[':status'] ?? 0);
      });
      stream.on('data', (chunk: Buffer | string) => {
        bytes += Buffer.isBuffer(chunk)
          ? chunk.byteLength
          : Buffer.byteLength(chunk);
        if (bytes > MAX_LOAD_WIRE_BYTES) {
          try {
            stream?.close();
          } catch {
            // ignore
          }
          const totalMs = performance.now() - startedAt;
          finish({
            status,
            ok: status >= 200 && status < 400,
            ttfbMs: ttfbMs > 0 ? ttfbMs : totalMs,
            totalMs,
            bytes,
          });
        }
      });
      stream.once('end', () => {
        const totalMs = performance.now() - startedAt;
        finish({
          status,
          ok: status >= 200 && status < 400,
          ttfbMs: ttfbMs > 0 ? ttfbMs : totalMs,
          totalMs,
          bytes,
        });
      });
      stream.once('error', failNow);
      stream.once('close', () => {
        if (!settled) failNow();
      });
      stream.end();
    } catch {
      failNow();
    }
  });
}

function openPinnedH2Session(options: {
  readonly parsedUrl: URL;
  readonly pin: ResolvedHostPin;
  readonly ca?: string | Buffer;
  readonly timeoutMs: number;
  readonly signal?: AbortSignal;
}): Promise<ClientHttp2Session | null> {
  if (options.signal?.aborted === true) return Promise.resolve(null);
  const isHttps = options.parsedUrl.protocol === 'https:';
  const cleanHost = options.parsedUrl.hostname.replace(/^\[|\]$/g, '');
  const port = resolveLoadPort(options.parsedUrl);

  return new Promise<ClientHttp2Session | null>((resolvePromise) => {
    let settled = false;
    let session: ClientHttp2Session | null = null;
    const finish = (s: ClientHttp2Session | null): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      options.signal?.removeEventListener('abort', onAbort);
      resolvePromise(s);
    };
    const abortSession = (): void => {
      try {
        session?.destroy();
      } catch {
        // ignore
      }
      finish(null);
    };
    const onAbort = (): void => abortSession();
    options.signal?.addEventListener('abort', onAbort, { once: true });
    const timer = setTimeout(abortSession, Math.min(options.timeoutMs, 4000));

    try {
      session = isHttps
        ? http2Connect(options.parsedUrl.origin, {
            createConnection: () =>
              tlsConnect({
                host: options.pin.address,
                port,
                ...(isIP(cleanHost) === 0 ? { servername: cleanHost } : {}),
                ...(options.ca !== undefined ? { ca: options.ca } : {}),
                ALPNProtocols: ['h2'],
              }),
          })
        : http2Connect(options.parsedUrl.origin, {
            createConnection: () =>
              netConnect({
                host: options.pin.address,
                port,
                family: options.pin.family,
              }),
          });

      session.on('error', () => finish(null));
      session.once('connect', () => finish(session));
    } catch {
      finish(null);
    }
  });
}

/** 运行池化 `node:http2` 并发多路复用受控压测 */
export async function runBuiltinH2Load(options: {
  readonly parsedUrl: URL;
  readonly pin: ResolvedHostPin;
  readonly concurrency: number;
  readonly durationMs: number;
  readonly maxRequests: number;
  readonly ca?: string | Buffer;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<BuiltinLoadOutcome | null> {
  const sessionCount = Math.max(1, Math.min(options.concurrency, 4));
  const rawSessions = await Promise.all(
    Array.from({ length: sessionCount }, () =>
      openPinnedH2Session({
        parsedUrl: options.parsedUrl,
        pin: options.pin,
        ca: options.ca,
        timeoutMs: options.durationMs + 2000,
        signal: options.signal,
      }),
    ),
  );
  const sessions = rawSessions.filter(
    (s): s is ClientHttp2Session => s !== null && !s.closed && !s.destroyed,
  );
  if (sessions.length === 0) return null;

  const pathAndQuery = `${options.parsedUrl.pathname}${options.parsedUrl.search}`;
  const startedAt = performance.now();
  const deadline = Date.now() + options.durationMs;
  const latencies: number[] = [];
  const ttfbSamples: number[] = [];
  const statusCounts: Record<string, number> = {};
  let issued = 0;
  let successCount = 0;
  let errorCount = 0;
  let totalBytes = 0;

  try {
    const workers = Array.from(
      { length: options.concurrency },
      async (_unused, idx) => {
        const session = sessions[idx % sessions.length]!;
        while (
          Date.now() < deadline &&
          issued < options.maxRequests &&
          options.signal?.aborted !== true
        ) {
          if (session.closed || session.destroyed) break;
          issued += 1;
          const sample = await executeH2Stream({
            session,
            pathAndQuery,
            timeoutMs: Math.min(5000, Math.max(400, deadline - Date.now())),
            signal: options.signal,
          });
          latencies.push(sample.totalMs);
          ttfbSamples.push(sample.ttfbMs);
          totalBytes += sample.bytes;
          if (sample.status > 0) {
            const key = String(sample.status);
            statusCounts[key] = (statusCounts[key] ?? 0) + 1;
          } else {
            statusCounts.error = (statusCounts.error ?? 0) + 1;
          }
          if (sample.ok) successCount += 1;
          else errorCount += 1;
        }
      },
    );
    await Promise.all(workers);
  } finally {
    for (const s of sessions) {
      try {
        s.destroy();
      } catch {
        // ignore
      }
    }
  }

  if (options.signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(options.locale, '压测探针已取消', 'Load probe cancelled'),
    );
  }

  const elapsedMs = Math.max(1, Math.round(performance.now() - startedAt));
  const totalRequests = successCount + errorCount;
  return {
    runnerUsed: 'builtin-h2',
    protocol: 'h2',
    totalRequests,
    successCount,
    errorCount,
    elapsedMs,
    rps: Math.round((totalRequests / (elapsedMs / 1000)) * 10) / 10,
    latency: computeLatencyStats(latencies),
    ttfbLatency: computeLatencyStats(ttfbSamples),
    totalBytes,
    throughputBytesPerSec: Math.round(totalBytes / (elapsedMs / 1000)),
    statusCounts,
  };
}

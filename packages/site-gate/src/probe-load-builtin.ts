/**
 * 内置零外依自动协议协商压测引擎 (`probe-load-builtin.ts`):
 * - HTTPS 经 ALPN 协商 `h2` 时优先委托 `probe-load-h2.ts` 运行多路复用流压测 (`builtin-h2`);
 * - HTTP 或仅支持 HTTP/1.1 时启用 SSRF IP 钉选 Keep-Alive `http.Agent`/`https.Agent` 连接池 (`builtin-h1`)。
 */
import {
  Agent as HttpAgent,
  type IncomingMessage,
  request as httpRequest,
} from 'node:http';
import { Agent as HttpsAgent, request as httpsRequest } from 'node:https';
import { isIP } from 'node:net';

import { SiteGateError, isSiteGateError } from './errors.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import {
  type BuiltinLoadOutcome,
  MAX_LOAD_WIRE_BYTES,
  type SingleLoadSample,
  computeLatencyStats,
  probeHttpsAlpn,
  resolveLoadPort,
  runBuiltinH2Load,
} from './probe-load-h2.ts';
import type { ResolvedHostPin } from './security.ts';

export { type BuiltinLoadOutcome, computeLatencyStats, probeHttpsAlpn };

function createPinnedLookup(pin: ResolvedHostPin) {
  return (
    _hostname: string,
    optsOrCb: unknown,
    maybeCb?: (
      err: NodeJS.ErrnoException | null,
      address: string | Array<{ address: string; family: number }>,
      family?: number,
    ) => void,
  ): void => {
    const cb =
      typeof optsOrCb === 'function'
        ? (optsOrCb as NonNullable<typeof maybeCb>)
        : maybeCb;
    if (cb === undefined) return;
    const wantAll =
      typeof optsOrCb === 'object' &&
      optsOrCb !== null &&
      (optsOrCb as { all?: boolean }).all === true;
    if (wantAll) {
      cb(null, [{ address: pin.address, family: pin.family }]);
    } else {
      cb(null, pin.address, pin.family);
    }
  };
}

function executeH1Request(options: {
  readonly parsedUrl: URL;
  readonly cleanHost: string;
  readonly port: number;
  readonly isHttps: boolean;
  readonly agent: HttpAgent | HttpsAgent;
  readonly lookup: ReturnType<typeof createPinnedLookup>;
  readonly ca?: string | Buffer;
  readonly timeoutMs: number;
  readonly signal?: AbortSignal;
}): Promise<SingleLoadSample> {
  const startedAt = performance.now();
  const reqFn = options.isHttps ? httpsRequest : httpRequest;

  return new Promise<SingleLoadSample>((resolvePromise) => {
    let settled = false;
    let ttfbMs = 0;
    let bytes = 0;
    const finish = (sample: SingleLoadSample): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      options.signal?.removeEventListener('abort', onAbort);
      resolvePromise(sample);
    };

    const req = reqFn(
      {
        protocol: options.parsedUrl.protocol,
        hostname: options.cleanHost,
        port: options.port,
        path: `${options.parsedUrl.pathname}${options.parsedUrl.search}`,
        method: 'GET',
        agent: options.agent,
        lookup: options.lookup as never,
        headers: {
          Host: options.parsedUrl.host,
          'Accept-Encoding': 'br, gzip',
          Connection: 'keep-alive',
        },
        ...(options.isHttps && isIP(options.cleanHost) === 0
          ? { servername: options.cleanHost }
          : {}),
        ...(options.isHttps && options.ca !== undefined
          ? { ca: options.ca }
          : {}),
      },
      (res: IncomingMessage) => {
        ttfbMs = performance.now() - startedAt;
        const status = res.statusCode ?? 0;
        res.on('data', (chunk: Buffer | string) => {
          bytes += Buffer.isBuffer(chunk)
            ? chunk.byteLength
            : Buffer.byteLength(chunk);
          if (bytes > MAX_LOAD_WIRE_BYTES) {
            res.destroy();
            const totalMs = performance.now() - startedAt;
            finish({
              status,
              ok: status >= 200 && status < 400,
              ttfbMs,
              totalMs,
              bytes,
            });
          }
        });
        res.once('end', () => {
          const totalMs = performance.now() - startedAt;
          finish({
            status,
            ok: status >= 200 && status < 400,
            ttfbMs,
            totalMs,
            bytes,
          });
        });
        res.once('error', () => {
          const totalMs = performance.now() - startedAt;
          finish({ status: 0, ok: false, ttfbMs, totalMs, bytes });
        });
        res.once('close', () => {
          if (!settled) {
            const totalMs = performance.now() - startedAt;
            finish({ status: 0, ok: false, ttfbMs, totalMs, bytes });
          }
        });
      },
    );

    const abortReq = (): void => {
      req.destroy();
      const totalMs = performance.now() - startedAt;
      finish({
        status: 0,
        ok: false,
        ttfbMs: ttfbMs > 0 ? ttfbMs : totalMs,
        totalMs,
        bytes,
      });
    };
    const onAbort = (): void => abortReq();
    options.signal?.addEventListener('abort', onAbort, { once: true });
    const timer = setTimeout(abortReq, Math.max(300, options.timeoutMs));
    req.once('error', () => {
      const totalMs = performance.now() - startedAt;
      finish({
        status: 0,
        ok: false,
        ttfbMs: ttfbMs > 0 ? ttfbMs : totalMs,
        totalMs,
        bytes,
      });
    });
    req.end();
  });
}

async function runBuiltinH1Load(options: {
  readonly parsedUrl: URL;
  readonly pin: ResolvedHostPin;
  readonly concurrency: number;
  readonly durationMs: number;
  readonly maxRequests: number;
  readonly ca?: string | Buffer;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<BuiltinLoadOutcome> {
  const isHttps = options.parsedUrl.protocol === 'https:';
  const cleanHost = options.parsedUrl.hostname.replace(/^\[|\]$/g, '');
  const port = resolveLoadPort(options.parsedUrl);
  const lookup = createPinnedLookup(options.pin);
  const agent = isHttps
    ? new HttpsAgent({
        keepAlive: true,
        maxSockets: options.concurrency,
        maxFreeSockets: options.concurrency,
        ...(options.ca !== undefined ? { ca: options.ca } : {}),
      })
    : new HttpAgent({
        keepAlive: true,
        maxSockets: options.concurrency,
        maxFreeSockets: options.concurrency,
      });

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
    const workers = Array.from({ length: options.concurrency }, async () => {
      while (
        Date.now() < deadline &&
        issued < options.maxRequests &&
        options.signal?.aborted !== true
      ) {
        issued += 1;
        const sample = await executeH1Request({
          parsedUrl: options.parsedUrl,
          cleanHost,
          port,
          isHttps,
          agent,
          lookup,
          ca: options.ca,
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
    });
    await Promise.all(workers);
  } finally {
    agent.destroy();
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
    runnerUsed: 'builtin-h1',
    protocol: 'http/1.1',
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

/** 执行内置自动协商 HTTP/2 多路复用 + HTTP/1.1 Keep-Alive 连接池压测 */
export async function runBuiltinPooledLoad(options: {
  readonly targetUrl: string;
  readonly pin: ResolvedHostPin;
  readonly concurrency: number;
  readonly durationMs: number;
  readonly maxRequests: number;
  readonly preferProtocol?: 'auto' | 'h2' | 'h1';
  readonly ca?: string | Buffer;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<BuiltinLoadOutcome> {
  const parsedUrl = new URL(options.targetUrl);
  const prefer = options.preferProtocol ?? 'auto';

  try {
    let useH2 = false;
    if (prefer === 'h2') {
      useH2 = true;
    } else if (prefer === 'auto' && parsedUrl.protocol === 'https:') {
      const alpn = await probeHttpsAlpn({
        pin: options.pin,
        parsedUrl,
        ca: options.ca,
        timeoutMs: Math.min(options.durationMs, 3000),
        signal: options.signal,
      });
      useH2 = alpn === 'h2';
    }

    if (useH2) {
      const h2Res = await runBuiltinH2Load({
        parsedUrl,
        pin: options.pin,
        concurrency: options.concurrency,
        durationMs: options.durationMs,
        maxRequests: options.maxRequests,
        ca: options.ca,
        locale: options.locale,
        signal: options.signal,
      });
      if (h2Res !== null && h2Res.totalRequests > 0) return h2Res;
    }
  } catch (error) {
    if (
      isSiteGateError(error) &&
      (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
    ) {
      throw error;
    }
    // HTTP/2 建连异常时平滑回退 HTTP/1.1 keep-alive
  }

  return await runBuiltinH1Load({
    parsedUrl,
    pin: options.pin,
    concurrency: options.concurrency,
    durationMs: options.durationMs,
    maxRequests: options.maxRequests,
    ca: options.ca,
    locale: options.locale,
    signal: options.signal,
  });
}

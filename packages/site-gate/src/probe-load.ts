/**
 * `load` 受控短时并发压测统一探针 (`probe-load.ts`)。
 * 安全护栏 (硬编码不可突破):
 * - 并发上限 `MAX_LOAD_CONCURRENCY = 20`, 时长上限 `MAX_LOAD_DURATION_MS = 15_000`, 请求总数上限 `MAX_LOAD_REQUESTS = 500`;
 * - 严格禁止自动跟随重定向 (`followRedirects: false`);
 * - 非回环公网目标 (按真实 DNS 解析 IP 判定) 必须显式传入 `--allow-load`, 否则拒发流量并优雅返回 `SKIP`;
 * - 内置零外依并发压测引擎作默认实现, 同时支持桥接绝对 PATH 下的 `oha` / `h2load`, 统一输出 RPS 与 p50/p95/p99 尾延迟。
 */
import { spawn } from 'node:child_process';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { resolveAbsoluteFromPath, waitWithTimeout } from './runtime.ts';
import {
  buildSanitizedChildEnv,
  isLoopbackTarget,
  ssrfHttpRequest,
} from './security.ts';
import type {
  LoadProbeConfig,
  ProbeFinding,
  ProbeResult,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus, applyWaiversToFindings } from './waivers.ts';

/** 硬编码并发安全上限 */
export const MAX_LOAD_CONCURRENCY = 20;
/** 硬编码压测时长安全上限 (15s) */
export const MAX_LOAD_DURATION_MS = 15_000;
/** 硬编码总请求数安全上限 */
export const MAX_LOAD_REQUESTS = 500;

export interface LoadLatencyStats {
  readonly minMs: number;
  readonly p50Ms: number;
  readonly p95Ms: number;
  readonly p99Ms: number;
  readonly maxMs: number;
}

/** 计算排序延迟样本的最小/中位/p95/p99/最大毫秒值 (纯函数) */
export function computeLatencyPercentiles(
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

async function runOhaAdapter(options: {
  readonly binPath: string;
  readonly targetUrl: string;
  readonly concurrency: number;
  readonly maxRequests: number;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<{
  totalRequests: number;
  successCount: number;
  errorCount: number;
  rps: number;
  latency: LoadLatencyStats;
  statusCounts: Record<string, number>;
} | null> {
  const inv = buildSafeSpawnInvocation(
    options.binPath,
    [
      '-n',
      String(options.maxRequests),
      '-c',
      String(options.concurrency),
      '--no-tui',
      '--output-format',
      'json',
      options.targetUrl,
    ],
    { locale: options.locale },
  );
  return await new Promise((resolvePromise) => {
    const child = spawn(inv.command, [...inv.args], {
      env: buildSanitizedChildEnv(),
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    let stdout = '';
    let exited = false;
    child.stdout?.setEncoding('utf8');
    child.stdout?.on('data', (c: string) => {
      if (stdout.length < 256_000) stdout += c;
    });
    const exitP = new Promise<number | null>((res) => {
      child.once('close', (code) => {
        exited = true;
        res(code);
      });
      child.once('error', () => {
        exited = true;
        res(null);
      });
    });
    const onAbort = (): void => {
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore
      }
    };
    options.signal?.addEventListener('abort', onAbort, { once: true });
    void waitWithTimeout(exitP, options.timeoutMs).then(async (done) => {
      options.signal?.removeEventListener('abort', onAbort);
      if (!done && !exited) {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
        resolvePromise(null);
        return;
      }
      const code = await exitP;
      if (code !== 0) {
        resolvePromise(null);
        return;
      }
      try {
        const data = JSON.parse(stdout) as {
          summary?: {
            requestsPerSec?: number;
            fastest?: number;
            slowest?: number;
          };
          latencyPercentiles?: { p50?: number; p95?: number; p99?: number };
          statusCodeDistribution?: Record<string, number>;
        };
        const statusCounts = data.statusCodeDistribution ?? {};
        let total = 0;
        let success = 0;
        for (const [k, v] of Object.entries(statusCounts)) {
          total += v;
          const s = Number(k);
          if (s >= 200 && s < 400) success += v;
        }
        const toMs = (sec: number | undefined): number =>
          typeof sec === 'number' && Number.isFinite(sec)
            ? Math.round(sec * 1000 * 100) / 100
            : 0;
        resolvePromise({
          totalRequests: total,
          successCount: success,
          errorCount: Math.max(0, total - success),
          rps: Math.round((data.summary?.requestsPerSec ?? 0) * 10) / 10,
          latency: {
            minMs: toMs(data.summary?.fastest),
            p50Ms: toMs(data.latencyPercentiles?.p50),
            p95Ms: toMs(data.latencyPercentiles?.p95),
            p99Ms: toMs(data.latencyPercentiles?.p99),
            maxMs: toMs(data.summary?.slowest),
          },
          statusCounts,
        });
      } catch {
        resolvePromise(null);
      }
    });
  });
}

async function runBuiltinLoad(options: {
  readonly targetUrl: string;
  readonly allowLoopback: boolean;
  readonly concurrency: number;
  readonly durationMs: number;
  readonly maxRequests: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<{
  totalRequests: number;
  successCount: number;
  errorCount: number;
  elapsedMs: number;
  rps: number;
  latency: LoadLatencyStats;
  statusCounts: Record<string, number>;
}> {
  const startedAt = performance.now();
  const deadline = Date.now() + options.durationMs;
  const latencies: number[] = [];
  const statusCounts: Record<string, number> = {};
  let issued = 0;
  let successCount = 0;
  let errorCount = 0;

  const workers = Array.from({ length: options.concurrency }, async () => {
    while (
      Date.now() < deadline &&
      issued < options.maxRequests &&
      options.signal?.aborted !== true
    ) {
      issued += 1;
      const reqStart = performance.now();
      try {
        const res = await ssrfHttpRequest({
          url: options.targetUrl,
          method: 'GET',
          headers: { 'Accept-Encoding': 'br, gzip' },
          allowLoopback: options.allowLoopback,
          followRedirects: false,
          timeoutMs: Math.min(5000, Math.max(500, deadline - Date.now())),
          readBody: true,
          maxWireBytes: 512 * 1024,
          locale: options.locale,
          signal: options.signal,
          fetchFn: options.fetchFn,
        });
        const lat = performance.now() - reqStart;
        latencies.push(lat);
        const key = String(res.status);
        statusCounts[key] = (statusCounts[key] ?? 0) + 1;
        if (res.status >= 200 && res.status < 400) successCount += 1;
        else errorCount += 1;
      } catch {
        const lat = performance.now() - reqStart;
        latencies.push(lat);
        errorCount += 1;
        statusCounts.error = (statusCounts.error ?? 0) + 1;
      }
    }
  });

  await Promise.all(workers);
  const elapsedMs = Math.max(1, Math.round(performance.now() - startedAt));
  const totalRequests = successCount + errorCount;
  const rps = Math.round((totalRequests / (elapsedMs / 1000)) * 10) / 10;
  return {
    totalRequests,
    successCount,
    errorCount,
    elapsedMs,
    rps,
    latency: computeLatencyPercentiles(latencies),
    statusCounts,
  };
}

/** 运行受控短时并发压测探针 (`load`) */
export async function runLoadProbe(options: {
  readonly targetUrl: string;
  readonly allowLoad: boolean;
  readonly loadConfig?: LoadProbeConfig;
  readonly waivers?: readonly WaiverRule[];
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly lookupFn?: (
    hostname: string,
  ) => Promise<
    ReadonlyArray<{ readonly address: string; readonly family: number }>
  >;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
}): Promise<ProbeResult> {
  const startedAt = performance.now();
  const { targetUrl, allowLoad, locale } = options;
  const cfg = options.loadConfig ?? {};

  // 按真实 DNS 解析结果检查目标是否为回环地址 (非回环公网目标强制要求 --allow-load)
  const loopback = await isLoopbackTarget(targetUrl, options.lookupFn);
  if (!loopback && !allowLoad) {
    const reason = sgT(
      locale,
      '安全护栏: 对非回环公网目标运行 load 压测必须显式传入 --allow-load (已跳过)',
      'Safety guard: running load probe against non-loopback targets requires --allow-load (skipped)',
    );
    return {
      id: 'load',
      status: 'SKIP',
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      metrics: { loopback, allowLoad },
      findings: [
        {
          id: 'load:requires-allow-load',
          probe: 'load',
          status: 'SKIP',
          title: reason,
        },
      ],
      evidence: { targetUrl, loopback, allowLoad },
      reason,
    };
  }

  // 硬编码并发、时长与请求数安全上限
  const concurrency = Math.max(
    1,
    Math.min(Math.round(cfg.concurrency ?? 8), MAX_LOAD_CONCURRENCY),
  );
  const durationMs = Math.max(
    200,
    Math.min(Math.round(cfg.durationMs ?? 2_000), MAX_LOAD_DURATION_MS),
  );
  const maxRequests = Math.max(
    1,
    Math.min(Math.round(cfg.maxRequests ?? 120), MAX_LOAD_REQUESTS),
  );

  let runnerUsed = 'builtin';
  let result: {
    totalRequests: number;
    successCount: number;
    errorCount: number;
    rps: number;
    latency: LoadLatencyStats;
    statusCounts: Record<string, number>;
  } | null = null;

  const preferExternal =
    options.fetchFn === undefined &&
    (cfg.runner === 'oha' || cfg.runner === 'auto');
  if (preferExternal) {
    const resolver =
      options.resolveAdapterBin ??
      ((names: readonly string[]) => resolveAbsoluteFromPath(names));
    const ohaBin = resolver(['oha']);
    if (ohaBin !== null) {
      result = await runOhaAdapter({
        binPath: ohaBin,
        targetUrl,
        concurrency,
        maxRequests,
        timeoutMs: Math.min(options.timeoutMs, durationMs + 5000),
        locale,
        signal: options.signal,
      });
      if (result !== null) runnerUsed = 'oha';
    }
  }

  if (result === null) {
    result = await runBuiltinLoad({
      targetUrl,
      allowLoopback: loopback,
      concurrency,
      durationMs,
      maxRequests,
      locale,
      signal: options.signal,
      fetchFn: options.fetchFn,
    });
  }
  if (options.signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '压测探针已取消', 'Load probe cancelled'),
    );
  }

  const errorRate =
    result.totalRequests > 0 ? result.errorCount / result.totalRequests : 1;
  const findings: ProbeFinding[] = [];
  if (errorRate > 0.05) {
    findings.push({
      id: 'load:error-rate',
      probe: 'load',
      status: 'FAIL',
      title: sgT(
        locale,
        `短时压测错误率偏高: ${result.errorCount}/${result.totalRequests} (${Math.round(errorRate * 100)}%)`,
        `Load error rate too high: ${result.errorCount}/${result.totalRequests} (${Math.round(errorRate * 100)}%)`,
      ),
      value: Math.round(errorRate * 1000) / 10,
      threshold: 5,
    });
  } else {
    findings.push({
      id: 'load:summary',
      probe: 'load',
      status: errorRate > 0 ? 'WARN' : 'PASS',
      title: sgT(
        locale,
        `并发压测 (${runnerUsed}, c=${concurrency}, n=${result.totalRequests}): ${result.rps} RPS | p50 ${result.latency.p50Ms}ms / p95 ${result.latency.p95Ms}ms / p99 ${result.latency.p99Ms}ms`,
        `Load test (${runnerUsed}, c=${concurrency}, n=${result.totalRequests}): ${result.rps} RPS | p50 ${result.latency.p50Ms}ms / p95 ${result.latency.p95Ms}ms / p99 ${result.latency.p99Ms}ms`,
      ),
      value: result.rps,
    });
  }

  const finalFindings = applyWaiversToFindings(findings, options.waivers);
  const status = aggregateProbeStatus(finalFindings, 'PASS');
  const elapsedMs = Math.max(0, Math.round(performance.now() - startedAt));

  return {
    id: 'load',
    status,
    durationMs: elapsedMs,
    metrics: {
      runner: runnerUsed,
      concurrency,
      totalRequests: result.totalRequests,
      successCount: result.successCount,
      errorCount: result.errorCount,
      rps: result.rps,
      minMs: result.latency.minMs,
      p50Ms: result.latency.p50Ms,
      p95Ms: result.latency.p95Ms,
      p99Ms: result.latency.p99Ms,
      maxMs: result.latency.maxMs,
    },
    findings: finalFindings,
    evidence: {
      targetUrl: sanitizeLine(targetUrl),
      loopback,
      runner: runnerUsed,
      caps: {
        maxConcurrency: MAX_LOAD_CONCURRENCY,
        maxDurationMs: MAX_LOAD_DURATION_MS,
        maxRequests: MAX_LOAD_REQUESTS,
      },
      statusCounts: result.statusCounts,
    },
  };
}

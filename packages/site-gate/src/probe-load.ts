/**
 * `load` 受控短时并发压测统一探针 (`probe-load.ts`)。
 * 安全护栏 (硬编码不可突破):
 * - 并发上限 `MAX_LOAD_CONCURRENCY = 20`, 时长上限 `MAX_LOAD_DURATION_MS = 15_000`, 请求总数上限 `MAX_LOAD_REQUESTS = 500`;
 * - 严格禁止自动跟随重定向 (`followRedirects: false`), 强制前置 SSRF IP 校验;
 * - 非回环公网目标 (按真实 DNS 解析 IP 判定) 必须显式传入 `--allow-load`, 否则拒发流量并优雅返回 `SKIP`;
 * - 内置零外依并发压测引擎作默认实现, 同时支持桥接绝对 PATH 下的 `oha` / `h2load`, 统一输出 RPS 与 p50/p95/p99 尾延迟。
 */
import { SiteGateError, isSiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import {
  type LoadLatencyStats,
  type LoadRunMetrics,
  parseH2loadOutput,
  runH2loadAdapter,
  runOhaAdapter,
} from './probe-load-adapters.ts';
import {
  type BuiltinLoadOutcome,
  computeLatencyStats,
  runBuiltinPooledLoad,
} from './probe-load-builtin.ts';
import { resolveAbsoluteFromPath } from './runtime.ts';
import {
  type ResolvedHostPin,
  isLoopbackTarget,
  resolveAndPinHost,
  ssrfHttpRequest,
} from './security.ts';
import type {
  LoadProbeConfig,
  ProbeFinding,
  ProbeResult,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus, applyWaiversToFindings } from './waivers.ts';

export { type LoadLatencyStats, parseH2loadOutput };

/** 硬编码并发安全上限 */
export const MAX_LOAD_CONCURRENCY = 20;
/** 硬编码压测时长安全上限 (15s) */
export const MAX_LOAD_DURATION_MS = 15_000;
/** 硬编码总请求数安全上限 */
export const MAX_LOAD_REQUESTS = 500;

/** 计算排序延迟样本的最小/中位/p95/p99/最大毫秒值 (纯函数) */
export function computeLatencyPercentiles(
  samplesMs: readonly number[],
): LoadLatencyStats {
  return computeLatencyStats(samplesMs);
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
}): Promise<LoadRunMetrics & { readonly elapsedMs: number }> {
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
        latencies.push(performance.now() - reqStart);
        const key = String(res.status);
        statusCounts[key] = (statusCounts[key] ?? 0) + 1;
        if (res.status >= 200 && res.status < 400) successCount += 1;
        else errorCount += 1;
      } catch (error) {
        if (
          isSiteGateError(error) &&
          (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
        ) {
          throw error;
        }
        latencies.push(performance.now() - reqStart);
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

async function dispatchLoadRunner(options: {
  readonly targetUrl: string;
  readonly loopback: boolean;
  readonly pinnedHost: ResolvedHostPin | null;
  readonly runnerCfg: LoadProbeConfig['runner'];
  readonly concurrency: number;
  readonly durationMs: number;
  readonly maxRequests: number;
  readonly extTimeout: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
}): Promise<{
  runnerUsed: string;
  result: LoadRunMetrics;
  builtinDetails: BuiltinLoadOutcome | null;
}> {
  const resolver =
    options.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));
  let runnerUsed = 'builtin';
  let result: LoadRunMetrics | null = null;
  let builtinDetails: BuiltinLoadOutcome | null = null;

  if (
    options.fetchFn === undefined &&
    (options.runnerCfg === 'oha' || options.runnerCfg === 'auto')
  ) {
    const ohaBin = resolver(['oha']);
    if (ohaBin !== null) {
      result = await runOhaAdapter({
        binPath: ohaBin,
        targetUrl: options.targetUrl,
        concurrency: options.concurrency,
        maxRequests: options.maxRequests,
        timeoutMs: options.extTimeout,
        locale: options.locale,
        signal: options.signal,
      });
      if (result !== null) runnerUsed = 'oha';
    }
  }

  if (
    result === null &&
    options.fetchFn === undefined &&
    (options.runnerCfg === 'h2load' || options.runnerCfg === 'auto')
  ) {
    const h2loadBin = resolver(['h2load']);
    if (h2loadBin !== null) {
      result = await runH2loadAdapter({
        binPath: h2loadBin,
        targetUrl: options.targetUrl,
        concurrency: options.concurrency,
        maxRequests: options.maxRequests,
        timeoutMs: options.extTimeout,
        locale: options.locale,
        signal: options.signal,
      });
      if (result !== null) runnerUsed = 'h2load';
    }
  }

  if (result === null) {
    if (options.fetchFn === undefined && options.pinnedHost !== null) {
      builtinDetails = await runBuiltinPooledLoad({
        targetUrl: options.targetUrl,
        pin: options.pinnedHost,
        concurrency: options.concurrency,
        durationMs: options.durationMs,
        maxRequests: options.maxRequests,
        locale: options.locale,
        signal: options.signal,
      });
      result = builtinDetails;
      runnerUsed = builtinDetails.runnerUsed;
    } else {
      result = await runBuiltinLoad({
        targetUrl: options.targetUrl,
        allowLoopback: options.loopback,
        concurrency: options.concurrency,
        durationMs: options.durationMs,
        maxRequests: options.maxRequests,
        locale: options.locale,
        signal: options.signal,
        fetchFn: options.fetchFn,
      });
    }
  }
  return { runnerUsed, result, builtinDetails };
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

  // 即使允许 --allow-load 也必须执行 SSRF IP 护栏, 严禁压测云元数据/私网/链路本地地址
  let pinnedHost: ResolvedHostPin | null = null;
  if (options.fetchFn === undefined) {
    const parsedTarget = new URL(targetUrl);
    pinnedHost = await resolveAndPinHost({
      hostname: parsedTarget.hostname,
      allowLoopback: loopback,
      locale,
      lookupFn: options.lookupFn,
    });
  }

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

  const { runnerUsed, result, builtinDetails } = await dispatchLoadRunner({
    targetUrl,
    loopback,
    pinnedHost,
    runnerCfg: cfg.runner,
    concurrency,
    durationMs,
    maxRequests,
    extTimeout: Math.min(options.timeoutMs, durationMs + 5000),
    locale,
    signal: options.signal,
    fetchFn: options.fetchFn,
    resolveAdapterBin: options.resolveAdapterBin,
  });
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
  return {
    id: 'load',
    status: aggregateProbeStatus(finalFindings, 'PASS'),
    durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
    metrics: {
      runner: runnerUsed,
      ...(builtinDetails !== null
        ? {
            protocol: builtinDetails.protocol,
            ttfbP50Ms: builtinDetails.ttfbLatency.p50Ms,
            ttfbP95Ms: builtinDetails.ttfbLatency.p95Ms,
            totalBytes: builtinDetails.totalBytes,
            throughputBytesPerSec: builtinDetails.throughputBytesPerSec,
          }
        : {}),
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
      ...(builtinDetails !== null
        ? {
            protocol: builtinDetails.protocol,
            ttfbLatency: builtinDetails.ttfbLatency,
            totalBytes: builtinDetails.totalBytes,
            throughputBytesPerSec: builtinDetails.throughputBytesPerSec,
          }
        : {}),
      caps: {
        maxConcurrency: MAX_LOAD_CONCURRENCY,
        maxDurationMs: MAX_LOAD_DURATION_MS,
        maxRequests: MAX_LOAD_REQUESTS,
      },
      statusCounts: result.statusCounts,
    },
  };
}

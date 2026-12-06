/**
 * `load` 探针可选外部压测适配器 (`oha` / `h2load`, 绝对 PATH 解析、无 shell、零 stderr 管道死锁)。
 */
import { spawn } from 'node:child_process';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import type { SiteGateLocale } from './locale.ts';
import { waitWithTimeout } from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';

export interface LoadLatencyStats {
  readonly minMs: number;
  readonly p50Ms: number;
  readonly p95Ms: number;
  readonly p99Ms: number;
  readonly maxMs: number;
}

export interface LoadRunMetrics {
  readonly totalRequests: number;
  readonly successCount: number;
  readonly errorCount: number;
  readonly rps: number;
  readonly latency: LoadLatencyStats;
  readonly statusCounts: Record<string, number>;
}

function parseDurationToMs(valStr: string, unit: string): number {
  const n = Number(valStr);
  if (!Number.isFinite(n)) return 0;
  const u = unit.toLowerCase();
  if (u === 'us') return Math.round((n / 1000) * 100) / 100;
  if (u === 's') return Math.round(n * 1000 * 100) / 100;
  return Math.round(n * 100) / 100;
}

/** 解析 `h2load` 文本输出为统一压测结果 (纯函数, 便于单测校验) */
export function parseH2loadOutput(stdout: string): LoadRunMetrics | null {
  const rpsMatch = /([\d.]+)\s+req\/s/i.exec(stdout);
  const reqMatch =
    /requests:\s*(\d+)\s+total,\s*\d+\s+started,\s*\d+\s+done,\s*(\d+)\s+succeeded,\s*(\d+)\s+failed/i.exec(
      stdout,
    );
  if (rpsMatch === null || reqMatch === null) return null;
  const totalRequests = Number(reqMatch[1]);
  const successCount = Number(reqMatch[2]);
  const errorCount = Math.max(
    Number(reqMatch[3]),
    totalRequests - successCount,
  );
  const rps = Math.round(Number(rpsMatch[1]) * 10) / 10;
  const latMatch =
    /time for request:\s*([\d.]+)(us|ms|s)\s+([\d.]+)(us|ms|s)\s+([\d.]+)(us|ms|s)/i.exec(
      stdout,
    );
  const minMs =
    latMatch !== null ? parseDurationToMs(latMatch[1]!, latMatch[2]!) : 0;
  const maxMs =
    latMatch !== null ? parseDurationToMs(latMatch[3]!, latMatch[4]!) : 0;
  const meanMs =
    latMatch !== null ? parseDurationToMs(latMatch[5]!, latMatch[6]!) : 0;
  const statusCounts: Record<string, number> = {};
  const scMatch =
    /status codes:\s*(\d+)\s+2xx,\s*(\d+)\s+3xx,\s*(\d+)\s+4xx,\s*(\d+)\s+5xx/i.exec(
      stdout,
    );
  if (scMatch !== null) {
    if (Number(scMatch[1]) > 0) statusCounts['2xx'] = Number(scMatch[1]);
    if (Number(scMatch[2]) > 0) statusCounts['3xx'] = Number(scMatch[2]);
    if (Number(scMatch[3]) > 0) statusCounts['4xx'] = Number(scMatch[3]);
    if (Number(scMatch[4]) > 0) statusCounts['5xx'] = Number(scMatch[4]);
  }
  return {
    totalRequests,
    successCount,
    errorCount,
    rps,
    latency: { minMs, p50Ms: meanMs, p95Ms: maxMs, p99Ms: maxMs, maxMs },
    statusCounts,
  };
}

function parseOhaOutput(stdout: string): LoadRunMetrics | null {
  try {
    const data = JSON.parse(stdout) as {
      summary?: {
        requestsPerSec?: number;
        fastest?: number;
        slowest?: number;
      };
      latencyPercentiles?: { p50?: number; p95?: number; p99?: number };
      statusCodeDistribution?: Record<string, number>;
      errorDistribution?: Record<string, number>;
    };
    const statusCounts: Record<string, number> = {
      ...data.statusCodeDistribution,
    };
    let total = 0;
    let success = 0;
    for (const [k, v] of Object.entries(statusCounts)) {
      total += v;
      const s = Number(k);
      if (s >= 200 && s < 400) success += v;
    }
    let netErrors = 0;
    for (const v of Object.values(data.errorDistribution ?? {})) {
      if (typeof v === 'number' && Number.isFinite(v) && v > 0) {
        netErrors += v;
      }
    }
    if (netErrors > 0) {
      total += netErrors;
      statusCounts.error = (statusCounts.error ?? 0) + netErrors;
    }
    const toMs = (sec: number | undefined): number =>
      typeof sec === 'number' && Number.isFinite(sec)
        ? Math.round(sec * 1000 * 100) / 100
        : 0;
    return {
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
    };
  } catch {
    return null;
  }
}

async function runLoadBinary(options: {
  readonly binPath: string;
  readonly args: readonly string[];
  readonly maxStdout: number;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<string | null> {
  const inv = buildSafeSpawnInvocation(options.binPath, options.args, {
    locale: options.locale,
  });
  return await new Promise((resolvePromise) => {
    const child = spawn(inv.command, [...inv.args], {
      env: buildSanitizedChildEnv(),
      stdio: ['ignore', 'pipe', 'ignore'],
      windowsHide: true,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    let stdout = '';
    let exited = false;
    child.stdout?.setEncoding('utf8');
    child.stdout?.on('data', (c: string) => {
      if (stdout.length < options.maxStdout) stdout += c;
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
      resolvePromise(code === 0 ? stdout : null);
    });
  });
}

/** 运行绝对 PATH 下的 `oha` 受控压测适配器 */
export async function runOhaAdapter(options: {
  readonly binPath: string;
  readonly targetUrl: string;
  readonly concurrency: number;
  readonly maxRequests: number;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<LoadRunMetrics | null> {
  const stdout = await runLoadBinary({
    binPath: options.binPath,
    args: [
      '-n',
      String(options.maxRequests),
      '-c',
      String(options.concurrency),
      '--no-tui',
      '--output-format',
      'json',
      options.targetUrl,
    ],
    maxStdout: 256_000,
    timeoutMs: options.timeoutMs,
    locale: options.locale,
    signal: options.signal,
  });
  return stdout !== null ? parseOhaOutput(stdout) : null;
}

/** 运行绝对 PATH 下的 `h2load` 受控压测适配器 */
export async function runH2loadAdapter(options: {
  readonly binPath: string;
  readonly targetUrl: string;
  readonly concurrency: number;
  readonly maxRequests: number;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<LoadRunMetrics | null> {
  const stdout = await runLoadBinary({
    binPath: options.binPath,
    args: [
      '-n',
      String(options.maxRequests),
      '-c',
      String(options.concurrency),
      '-m',
      '1',
      options.targetUrl,
    ],
    maxStdout: 128_000,
    timeoutMs: options.timeoutMs,
    locale: options.locale,
    signal: options.signal,
  });
  return stdout !== null ? parseH2loadOutput(stdout) : null;
}

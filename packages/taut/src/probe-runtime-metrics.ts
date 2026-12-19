/**
 * `runtime` 维度进程指标解析、采样与汇总纯函数 (Linux `/proc` 与跨平台 `ps` 回退)。
 */
import { spawn } from 'node:child_process';

import type { TautExecFn, TautRuntimeMetrics } from './types.ts';

export const DEFAULT_RUNTIME_WINDOW_MS = 5000;
export const MIN_RUNTIME_WINDOW_MS = 1000;
export const MAX_RUNTIME_WINDOW_MS = 30_000;
export const DEFAULT_RUNTIME_INTERVAL_MS = 500;
export const MIN_RUNTIME_INTERVAL_MS = 100;
export const MAX_RUNTIME_INTERVAL_MS = 5000;
export const DEFAULT_MAX_GROWTH_MB = 16;
const LINUX_CLK_TCK = 100;

export interface TautProcessSnapshot {
  readonly rssBytes: number;
  readonly anonBytes: number | null;
  readonly threads: number;
  readonly cpuSeconds: number;
}

export interface TautRuntimeSample extends TautProcessSnapshot {
  readonly tsMs: number;
  readonly rssMb: number;
  readonly anonMb: number | null;
}

export interface TautSpawnedChild {
  readonly pid: number | undefined;
  readonly kill: (signal?: NodeJS.Signals) => boolean;
}

export interface TautRuntimeProbeDeps {
  readonly exec?: TautExecFn;
  readonly readFile?: (path: string) => string;
  readonly sampleProcess?: (pid: number) => TautProcessSnapshot | null;
  readonly spawnChild?: (
    command: string,
    args: readonly string[],
  ) => TautSpawnedChild;
  readonly sleep?: (ms: number) => void;
  readonly now?: () => number;
}

function round2(value: number): number {
  return Math.round(value * 100) / 100;
}

export function bytesToMb(bytes: number): number {
  return round2(bytes / (1024 * 1024));
}

export function clampInt(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, Math.trunc(value)));
}

/** 解析 `/proc/<pid>/status` 中的 VmRSS / RssAnon / Threads (单位 kB 转字节) */
export function parseProcStatusMetrics(text: string): {
  readonly rssBytes: number;
  readonly anonBytes: number | null;
  readonly threads: number;
} | null {
  let rssBytes: number | null = null;
  let anonBytes: number | null = null;
  let threads = 0;
  for (const rawLine of text.split(/\r?\n/)) {
    const m = /^(VmRSS|RssAnon|Threads):\s+(\d+)/.exec(rawLine.trim());
    if (m === null) continue;
    const key = m[1];
    const value = Number(m[2]);
    if (!Number.isFinite(value)) continue;
    if (key === 'VmRSS') rssBytes = value * 1024;
    else if (key === 'RssAnon') anonBytes = value * 1024;
    else if (key === 'Threads') threads = value;
  }
  if (rssBytes === null || rssBytes <= 0) return null;
  return { rssBytes, anonBytes, threads };
}

/** 解析 `/proc/<pid>/stat` 的 utime + stime (字段 14/15, 单位 clock ticks → 秒) */
export function parseProcStatCpuSeconds(statText: string): number | null {
  const closeParen = statText.lastIndexOf(')');
  if (closeParen < 0) return null;
  const fields = statText
    .slice(closeParen + 1)
    .trim()
    .split(/\s+/);
  // fields[0] 为第 3 字段 state; utime(14) 与 stime(15) 分别位于下标 11/12
  const utime = Number(fields[11]);
  const stime = Number(fields[12]);
  if (!Number.isFinite(utime) || !Number.isFinite(stime)) return null;
  return (utime + stime) / LINUX_CLK_TCK;
}

/** 解析 `ps -o time=` 的累计 CPU 时间 ([DD-][HH:]MM:SS[.ss]) 为秒 */
export function parsePsTimeSeconds(raw: string): number | null {
  const trimmed = raw.trim();
  if (trimmed === '') return null;
  let days = 0;
  let rest = trimmed;
  const dashIdx = rest.indexOf('-');
  if (dashIdx !== -1) {
    days = Number(rest.slice(0, dashIdx));
    rest = rest.slice(dashIdx + 1);
  }
  const parts = rest.split(':');
  let hours = 0;
  let minutes = 0;
  let secondsRaw = '';
  if (parts.length === 2) {
    minutes = Number(parts[0]);
    secondsRaw = parts[1]!;
  } else if (parts.length === 3) {
    hours = Number(parts[0]);
    minutes = Number(parts[1]);
    secondsRaw = parts[2]!;
  } else {
    return null;
  }
  const seconds = Number(secondsRaw);
  if (
    !Number.isFinite(days) ||
    !Number.isFinite(hours) ||
    !Number.isFinite(minutes) ||
    !Number.isFinite(seconds)
  ) {
    return null;
  }
  return days * 86_400 + hours * 3600 + minutes * 60 + seconds;
}

/** 解析 `ps -o rss=,time=,thcount= -p <pid>` 的单行输出为统一快照 */
export function parsePsProcessMetrics(
  stdout: string,
): TautProcessSnapshot | null {
  const line = stdout
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l.length > 0);
  if (line === undefined) return null;
  const tokens = line.split(/\s+/);
  if (tokens.length < 2) return null;
  const rssKb = Number(tokens[0]);
  const cpuSeconds = parsePsTimeSeconds(tokens[1]!);
  if (!Number.isFinite(rssKb) || rssKb <= 0 || cpuSeconds === null) {
    return null;
  }
  const rawThreads = tokens.length >= 3 ? Number(tokens[2]) : 1;
  const threads = Number.isFinite(rawThreads)
    ? Math.max(1, Math.trunc(rawThreads))
    : 1;
  return {
    rssBytes: rssKb * 1024,
    anonBytes: null,
    threads,
    cpuSeconds,
  };
}

function readProcSnapshot(
  pid: number,
  readFile: (path: string) => string,
): TautProcessSnapshot | null {
  try {
    const statusText = readFile(`/proc/${String(pid)}/status`);
    const statText = readFile(`/proc/${String(pid)}/stat`);
    const status = parseProcStatusMetrics(statusText);
    const cpuSeconds = parseProcStatCpuSeconds(statText);
    if (status === null || cpuSeconds === null) return null;
    return {
      rssBytes: status.rssBytes,
      anonBytes: status.anonBytes,
      threads: status.threads,
      cpuSeconds,
    };
  } catch {
    return null;
  }
}

export function sampleProcessOnce(params: {
  readonly pid: number;
  readonly platform: NodeJS.Platform;
  readonly exec: TautExecFn;
  readonly readFile: (path: string) => string;
}): TautProcessSnapshot | null {
  if (params.platform === 'linux') {
    const fromProc = readProcSnapshot(params.pid, params.readFile);
    if (fromProc !== null) return fromProc;
  }
  if (params.platform === 'darwin') {
    return sampleDarwinPs(params.pid, params.exec);
  }
  const res = params.exec(
    'ps',
    ['-o', 'rss=,time=,thcount=', '-p', String(params.pid)],
    { timeoutMs: 5000 },
  );
  if (res.status !== 0) return null;
  return parsePsProcessMetrics(res.stdout);
}

function sampleDarwinPs(
  pid: number,
  exec: TautExecFn,
): TautProcessSnapshot | null {
  // BSD ps 不识别 thcount 关键字, RSS/CPU 与线程数分两次零 shell 查询
  const res = exec('ps', ['-o', 'rss=,time=', '-p', String(pid)], {
    timeoutMs: 5000,
  });
  if (res.status !== 0) return null;
  const snap = parsePsProcessMetrics(res.stdout);
  if (snap === null) return null;
  const threadsRes = exec('ps', ['-M', '-p', String(pid)], {
    timeoutMs: 5000,
  });
  if (threadsRes.status !== 0) return snap;
  const threadLines = threadsRes.stdout
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0 && !/^USER\s+PID/i.test(l));
  return {
    ...snap,
    threads: Math.max(1, threadLines.length),
  };
}

/** 汇总多轮采样指标 (纯函数, 便于确定性单测) */
export function computeRuntimeMetrics(params: {
  readonly pid: number;
  readonly platform: NodeJS.Platform;
  readonly samples: readonly TautRuntimeSample[];
}): TautRuntimeMetrics {
  const { pid, platform, samples } = params;
  const first = samples[0]!;
  const last = samples[samples.length - 1]!;
  let rssMbMax = first.rssMb;
  let anonMbMax: number | null = first.anonMb;
  let threadsMax = first.threads;
  for (const sample of samples) {
    if (sample.rssMb > rssMbMax) rssMbMax = sample.rssMb;
    if (sample.anonMb !== null) {
      anonMbMax =
        anonMbMax === null ? sample.anonMb : Math.max(anonMbMax, sample.anonMb);
    }
    if (sample.threads > threadsMax) threadsMax = sample.threads;
  }
  const windowMs = Math.max(0, last.tsMs - first.tsMs);
  const elapsedSec = windowMs / 1000;
  const cpuDeltaSec = Math.max(0, last.cpuSeconds - first.cpuSeconds);
  const cpuPctAvg =
    elapsedSec > 0 ? round2((cpuDeltaSec / elapsedSec) * 100) : 0;
  return {
    pid,
    platform,
    samples: samples.length,
    windowMs,
    rssMbMax: round2(rssMbMax),
    rssMbLast: round2(last.rssMb),
    anonMbMax: anonMbMax === null ? null : round2(anonMbMax),
    growthMb: round2(last.rssMb - first.rssMb),
    cpuPctAvg,
    threadsMax,
  };
}

const sleepBuffer = new Int32Array(new SharedArrayBuffer(4));

export const defaultSleep = (ms: number): void => {
  if (ms > 0) {
    Atomics.wait(sleepBuffer, 0, 0, ms);
  }
};

export function defaultSpawnChild(
  command: string,
  args: readonly string[],
): TautSpawnedChild {
  const child = spawn(command, [...args], {
    stdio: 'ignore',
    windowsHide: true,
  });
  child.unref();
  return {
    pid: child.pid,
    kill: (signal?: NodeJS.Signals) => child.kill(signal),
  };
}

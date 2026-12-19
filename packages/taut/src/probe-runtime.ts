/**
 * `runtime` 维度探针: 对运行中的目标进程做多轮采样, 校验 RSS / RssAnon 预算、
 * 窗口内存增长斜率与平均 CPU 占用, 将「运行态稳态」变成可回放的确定性门禁。
 * - Linux 优先读取 `/proc/<pid>/status` 与 `/proc/<pid>/stat` (零子进程开销);
 * - 其他平台回退 `ps -o rss=,time=,thcount= -p <pid>`;
 * - 支持采样已有 PID (`--runtime-pid`) 或由探针无 shell 启动命令 (`--runtime-cmd`) 并在结束后发送 SIGTERM。
 */
import { readFileSync } from 'node:fs';

import { buildRuntimeFindings } from './probe-runtime-findings.ts';
import {
  DEFAULT_RUNTIME_INTERVAL_MS,
  DEFAULT_RUNTIME_WINDOW_MS,
  MAX_RUNTIME_INTERVAL_MS,
  MAX_RUNTIME_WINDOW_MS,
  MIN_RUNTIME_INTERVAL_MS,
  MIN_RUNTIME_WINDOW_MS,
  bytesToMb,
  clampInt,
  computeRuntimeMetrics,
  defaultSleep,
  defaultSpawnChild,
  sampleProcessOnce,
} from './probe-runtime-metrics.ts';
import type {
  TautRuntimeProbeDeps,
  TautRuntimeSample,
  TautSpawnedChild,
} from './probe-runtime-metrics.ts';
import { defaultExec } from './tools.ts';
import { msg } from './types.ts';
import type {
  TautDimensionResult,
  TautExecFn,
  TautFinding,
  TautLocale,
  TautRuntimeOptions,
} from './types.ts';

export {
  DEFAULT_MAX_GROWTH_MB,
  DEFAULT_RUNTIME_INTERVAL_MS,
  DEFAULT_RUNTIME_WINDOW_MS,
  MAX_RUNTIME_INTERVAL_MS,
  MAX_RUNTIME_WINDOW_MS,
  MIN_RUNTIME_INTERVAL_MS,
  MIN_RUNTIME_WINDOW_MS,
  computeRuntimeMetrics,
  parseProcStatCpuSeconds,
  parseProcStatusMetrics,
  parsePsProcessMetrics,
  parsePsTimeSeconds,
  sampleProcessOnce,
} from './probe-runtime-metrics.ts';
export type {
  TautProcessSnapshot,
  TautRuntimeProbeDeps,
  TautRuntimeSample,
  TautSpawnedChild,
} from './probe-runtime-metrics.ts';

function failRuntime(
  start: number,
  locale: TautLocale,
  rule: string,
  id: string,
  message: string,
  hint?: string,
): TautDimensionResult {
  const finding: TautFinding = {
    id,
    dimension: 'runtime',
    severity: 'error',
    rule,
    message,
    ...(hint !== undefined ? { hint } : {}),
  };
  return {
    dimension: 'runtime',
    status: 'fail',
    durationMs: Date.now() - start,
    toolsUsed: ['taut-runtime-probe'],
    missingTools: [],
    findings: [finding],
  };
}

export function runRuntimeProbe(params: {
  readonly runtime?: TautRuntimeOptions;
  readonly locale: TautLocale;
  readonly platform?: NodeJS.Platform;
  readonly exec?: TautExecFn;
  readonly deps?: TautRuntimeProbeDeps;
}): TautDimensionResult {
  const start = Date.now();
  const { locale } = params;
  const runtime = params.runtime ?? {};
  const platform = params.platform ?? process.platform;
  const exec = params.deps?.exec ?? params.exec ?? defaultExec;
  const readFile =
    params.deps?.readFile ?? ((path: string) => readFileSync(path, 'utf8'));
  const now = params.deps?.now ?? Date.now;
  const sleep = params.deps?.sleep ?? defaultSleep;
  const spawnChild = params.deps?.spawnChild ?? defaultSpawnChild;
  const sampleOnce =
    params.deps?.sampleProcess ??
    ((pid: number) => sampleProcessOnce({ pid, platform, exec, readFile }));

  const hasPid = runtime.pid !== undefined;
  const hasCommand =
    typeof runtime.command === 'string' && runtime.command.trim().length > 0;
  if (!hasPid && !hasCommand) {
    return {
      dimension: 'runtime',
      status: 'skipped',
      durationMs: Date.now() - start,
      toolsUsed: ['taut-runtime-probe'],
      missingTools: [],
      findings: [],
      reason: msg(
        locale,
        '未提供 --runtime-pid 或 --runtime-cmd, 运行态采样已跳过',
        'No --runtime-pid or --runtime-cmd supplied; runtime sampling skipped',
      ),
    };
  }

  let pid: number;
  let spawned: TautSpawnedChild | null = null;
  if (hasPid) {
    if (!Number.isInteger(runtime.pid) || (runtime.pid ?? 0) <= 0) {
      return failRuntime(
        start,
        locale,
        'runtime/invalid-target',
        'runtime:invalid-pid',
        msg(
          locale,
          `--runtime-pid 必须为正整数, 实际: ${String(runtime.pid)}`,
          `--runtime-pid must be a positive integer, got: ${String(runtime.pid)}`,
        ),
      );
    }
    pid = runtime.pid!;
  } else {
    const args = runtime.args ?? [];
    if (args.some((a) => typeof a !== 'string')) {
      return failRuntime(
        start,
        locale,
        'runtime/invalid-target',
        'runtime:invalid-args',
        msg(
          locale,
          '--runtime-arg 必须全部为字符串',
          '--runtime-arg values must all be strings',
        ),
      );
    }
    try {
      spawned = spawnChild(runtime.command!.trim(), args);
    } catch (error) {
      return failRuntime(
        start,
        locale,
        'runtime/process-start-failed',
        'runtime:spawn-failed',
        msg(
          locale,
          `启动采样目标失败: ${error instanceof Error ? error.message : String(error)}`,
          `Failed to start runtime target: ${error instanceof Error ? error.message : String(error)}`,
        ),
      );
    }
    if (spawned.pid === undefined || spawned.pid <= 0) {
      return failRuntime(
        start,
        locale,
        'runtime/process-start-failed',
        'runtime:spawn-no-pid',
        msg(
          locale,
          '启动采样目标后未获得有效 PID',
          'Spawned runtime target returned no valid PID',
        ),
      );
    }
    pid = spawned.pid;
  }

  const windowMs = clampInt(
    runtime.sampleWindowMs ?? DEFAULT_RUNTIME_WINDOW_MS,
    MIN_RUNTIME_WINDOW_MS,
    MAX_RUNTIME_WINDOW_MS,
  );
  const intervalMs = clampInt(
    runtime.sampleIntervalMs ?? DEFAULT_RUNTIME_INTERVAL_MS,
    MIN_RUNTIME_INTERVAL_MS,
    Math.min(MAX_RUNTIME_INTERVAL_MS, windowMs),
  );
  const sampleCount = Math.max(2, Math.floor(windowMs / intervalMs) + 1);

  const samples: TautRuntimeSample[] = [];
  try {
    for (let i = 0; i < sampleCount; i += 1) {
      const snap = sampleOnce(pid);
      if (snap === null) {
        return failRuntime(
          start,
          locale,
          'runtime/process-unreachable',
          'runtime:unreachable',
          msg(
            locale,
            `无法采集进程 ${String(pid)} 运行态指标 (进程已退出或权限不足)`,
            `Unable to sample runtime metrics for pid ${String(pid)} (process exited or permission denied)`,
          ),
        );
      }
      samples.push({
        tsMs: now(),
        rssBytes: snap.rssBytes,
        anonBytes: snap.anonBytes,
        threads: snap.threads,
        cpuSeconds: snap.cpuSeconds,
        rssMb: bytesToMb(snap.rssBytes),
        anonMb: snap.anonBytes === null ? null : bytesToMb(snap.anonBytes),
      });
      if (i < sampleCount - 1) {
        sleep(intervalMs);
      }
    }
  } finally {
    if (spawned !== null) {
      try {
        spawned.kill('SIGTERM');
      } catch {
        // 进程可能已自行退出
      }
    }
  }

  const metrics = computeRuntimeMetrics({ pid, platform, samples });
  const findings = buildRuntimeFindings({ metrics, runtime, locale });

  const hasError = findings.some((f) => f.severity === 'error');
  return {
    dimension: 'runtime',
    status: hasError ? 'fail' : 'pass',
    durationMs: Date.now() - start,
    toolsUsed: ['taut-runtime-probe'],
    missingTools: [],
    findings,
    runtime: metrics,
  };
}

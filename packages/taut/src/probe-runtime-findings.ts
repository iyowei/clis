/**
 * `runtime` 维度预算裁定与稳态摘要 findings 构造器 (纯函数)。
 */
import { DEFAULT_MAX_GROWTH_MB } from './probe-runtime-metrics.ts';
import { msg } from './types.ts';
import type {
  TautFinding,
  TautLocale,
  TautRuntimeMetrics,
  TautRuntimeOptions,
} from './types.ts';

export function buildRuntimeFindings(params: {
  readonly metrics: TautRuntimeMetrics;
  readonly runtime: TautRuntimeOptions;
  readonly locale: TautLocale;
}): TautFinding[] {
  const { metrics, runtime, locale } = params;
  const findings: TautFinding[] = [];

  if (runtime.maxRssMb !== undefined && metrics.rssMbMax > runtime.maxRssMb) {
    findings.push({
      id: 'runtime:memory-budget',
      dimension: 'runtime',
      severity: 'error',
      rule: 'runtime/memory-budget',
      message: msg(
        locale,
        `RSS 峰值 ${String(metrics.rssMbMax)} MiB 超出预算 ${String(runtime.maxRssMb)} MiB`,
        `RSS peak ${String(metrics.rssMbMax)} MiB exceeds budget ${String(runtime.maxRssMb)} MiB`,
      ),
      hint: msg(
        locale,
        '排查常驻缓冲、缓存 TTL 或改用 Arc/Bytes 零拷贝共享',
        'Inspect resident buffers/cache TTL or switch to Arc/Bytes zero-copy sharing',
      ),
    });
  }

  if (runtime.maxAnonMb !== undefined) {
    if (metrics.anonMbMax === null) {
      findings.push({
        id: 'runtime:anon-unavailable',
        dimension: 'runtime',
        severity: 'warn',
        rule: 'runtime/anon-unavailable',
        message: msg(
          locale,
          '当前平台未暴露 RssAnon 指标, 无法校验 --runtime-max-anon-mb 预算',
          'RssAnon metric is unavailable on this platform; cannot verify --runtime-max-anon-mb budget',
        ),
      });
    } else if (metrics.anonMbMax > runtime.maxAnonMb) {
      findings.push({
        id: 'runtime:anon-budget',
        dimension: 'runtime',
        severity: 'error',
        rule: 'runtime/anon-budget',
        message: msg(
          locale,
          `RssAnon 峰值 ${String(metrics.anonMbMax)} MiB 超出预算 ${String(runtime.maxAnonMb)} MiB`,
          `RssAnon peak ${String(metrics.anonMbMax)} MiB exceeds budget ${String(runtime.maxAnonMb)} MiB`,
        ),
      });
    }
  }

  const maxGrowthMb = runtime.maxGrowthMb ?? DEFAULT_MAX_GROWTH_MB;
  if (metrics.growthMb > maxGrowthMb) {
    findings.push({
      id: 'runtime:memory-growth',
      dimension: 'runtime',
      severity: 'error',
      rule: 'runtime/memory-growth',
      message: msg(
        locale,
        `采样窗口内 RSS 增长 ${String(metrics.growthMb)} MiB 超出稳态上限 ${String(maxGrowthMb)} MiB`,
        `RSS grew ${String(metrics.growthMb)} MiB during the sampling window (steady-state limit ${String(maxGrowthMb)} MiB)`,
      ),
      hint: msg(
        locale,
        '检查定时轮询/缓存预热是否持续分配且未释放',
        'Check periodic polls/cache prewarming for unbounded allocations',
      ),
    });
  }

  if (
    runtime.maxCpuPct !== undefined &&
    metrics.cpuPctAvg > runtime.maxCpuPct
  ) {
    findings.push({
      id: 'runtime:cpu-budget',
      dimension: 'runtime',
      severity: 'error',
      rule: 'runtime/cpu-budget',
      message: msg(
        locale,
        `采样窗口平均 CPU ${String(metrics.cpuPctAvg)}% 超出预算 ${String(runtime.maxCpuPct)}%`,
        `Average CPU ${String(metrics.cpuPctAvg)}% exceeds budget ${String(runtime.maxCpuPct)}%`,
      ),
    });
  }

  const anonText =
    metrics.anonMbMax === null ? 'n/a' : `${String(metrics.anonMbMax)} MiB`;
  findings.push({
    id: 'runtime:steady-state',
    dimension: 'runtime',
    severity: 'info',
    rule: 'runtime/steady-state',
    message: msg(
      locale,
      `运行态采样 ${String(metrics.samples)} 次 (${String(metrics.windowMs)}ms): RSS 峰值 ${String(metrics.rssMbMax)} MiB, RssAnon 峰值 ${anonText}, 增长 ${String(metrics.growthMb)} MiB, 平均 CPU ${String(metrics.cpuPctAvg)}%`,
      `Runtime sampled ${String(metrics.samples)}x (${String(metrics.windowMs)}ms): RSS peak ${String(metrics.rssMbMax)} MiB, RssAnon peak ${anonText}, growth ${String(metrics.growthMb)} MiB, avg CPU ${String(metrics.cpuPctAvg)}%`,
    ),
  });
  return findings;
}

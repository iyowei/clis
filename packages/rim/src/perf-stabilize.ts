/**
 * 噪声指标边缘重跑稳定器 (`perf-stabilize.ts`):
 * - 仅针对 Lighthouse 噪声敏感指标 (`performance` 分数、`long-tasks`、`tbt`、`cls`) 的边缘未达标自动触发串行重跑;
 * - 绝不掩盖确定性失败 (`accessibility`/`best-practices`/`seo`、缺失分数、`runtimeError` 或远超阈值的真实性能退化);
 * - 全程严格串行复用单浏览器执行, 透明记录所有样本 (`samples[]`) 与收敛结论 (`stabilized`)。
 */
import { type RimLocale, rimT } from './locale.ts';
import { matchesAnyRule } from './rules.ts';
import type {
  DeviceMode,
  LighthouseFinding,
  LighthousePresetSummary,
  LighthouseThresholds,
  PerfStabilizationInfo,
  PerfStabilizationSample,
  ProbeFinding,
  WaiverRule,
} from './types.ts';
import { applyWaiversToFindings, matchWaiver } from './waivers.ts';

/** 默认边缘噪声重跑次数 (1 次额外串行重跑, 共最多 2 次) */
export const DEFAULT_NOISE_RETRIES = 1;
/** 配置与 CLI 允许的最大噪声重跑次数上限 */
export const MAX_NOISE_RETRIES = 5;

const BORDERLINE_PERF_SCORE_MARGIN = 5;
const BORDERLINE_LONG_TASKS_MARGIN = 2;
const BORDERLINE_TBT_MIN_MARGIN_MS = 50;
const BORDERLINE_CLS_MARGIN = 0.05;

export interface BorderlineAssessment {
  readonly passed: boolean;
  readonly retryable: boolean;
  readonly deterministicFailures: readonly string[];
  readonly borderlineRules: readonly string[];
  readonly nonBorderlineRules: readonly string[];
}

function isPerfMetricWaived(
  waivers: readonly WaiverRule[] | undefined,
  preset: string,
  metricKey: string,
): boolean {
  return (
    matchWaiver(waivers, `lighthouse:${preset}:${metricKey}`, 'perf') !==
      undefined ||
    matchWaiver(waivers, `perf:${preset}:${metricKey}`, 'perf') !== undefined
  );
}

/** 评估单次 Lighthouse 档位结果是否属于可安全重试的噪声边缘失败 (纯函数) */
export function assessBorderlinePerfFailure(
  summary: LighthousePresetSummary,
  thresholds: LighthouseThresholds,
  waivers?: readonly WaiverRule[],
  activeRules?: readonly string[],
): BorderlineAssessment {
  const deterministicFailures: string[] = [];
  const borderlineRules: string[] = [];
  const nonBorderlineRules: string[] = [];
  const p = summary.preset;
  const scoped =
    activeRules !== undefined && activeRules.length > 0 ? activeRules : null;
  const inScope = (metricKey: string): boolean =>
    scoped === null || matchesAnyRule(`perf:${p}:${metricKey}`, scoped);

  if (summary.runtimeError !== undefined) {
    deterministicFailures.push(`perf:${p}:runtime`);
  }

  const detCats: ReadonlyArray<
    readonly [
      string,
      keyof Pick<
        LighthouseThresholds,
        'accessibility' | 'bestPractices' | 'seo'
      >,
    ]
  > = [
    ['accessibility', 'accessibility'],
    ['best-practices', 'bestPractices'],
    ['seo', 'seo'],
  ];

  for (const [lhrKey, thKey] of detCats) {
    if (!inScope(lhrKey)) continue;
    const score = summary.scores[lhrKey];
    const minVal = thresholds[thKey];
    if (score === null || score === undefined || !Number.isFinite(score)) {
      deterministicFailures.push(`perf:${p}:${lhrKey}:missing`);
    } else if (score < minVal && !isPerfMetricWaived(waivers, p, lhrKey)) {
      deterministicFailures.push(`perf:${p}:${lhrKey}`);
    }
  }

  if (inScope('performance')) {
    const perfScore = summary.scores.performance;
    if (
      perfScore === null ||
      perfScore === undefined ||
      !Number.isFinite(perfScore)
    ) {
      deterministicFailures.push(`perf:${p}:performance:missing`);
    } else if (
      perfScore < thresholds.performance &&
      !isPerfMetricWaived(waivers, p, 'performance')
    ) {
      const deficit = thresholds.performance - perfScore;
      if (deficit <= BORDERLINE_PERF_SCORE_MARGIN) {
        borderlineRules.push(`perf:${p}:performance`);
      } else {
        nonBorderlineRules.push(`perf:${p}:performance`);
      }
    }
  }

  if (inScope('long-tasks')) {
    if (!summary.longTasksAuditPresent) {
      deterministicFailures.push(`perf:${p}:long-tasks:missing`);
    } else if (
      summary.longTasks.length > thresholds.maxLongTasks &&
      !isPerfMetricWaived(waivers, p, 'long-tasks')
    ) {
      const excess = summary.longTasks.length - thresholds.maxLongTasks;
      if (excess <= BORDERLINE_LONG_TASKS_MARGIN) {
        borderlineRules.push(`perf:${p}:long-tasks`);
      } else {
        nonBorderlineRules.push(`perf:${p}:long-tasks`);
      }
    }
  }

  if (thresholds.maxTbtMs !== undefined && inScope('tbt')) {
    const tbtMs = summary.metrics.tbtMs;
    if (tbtMs === null) {
      deterministicFailures.push(`perf:${p}:tbt:missing`);
    } else if (
      tbtMs > thresholds.maxTbtMs &&
      !isPerfMetricWaived(waivers, p, 'tbt')
    ) {
      const margin = Math.max(
        BORDERLINE_TBT_MIN_MARGIN_MS,
        Math.round(thresholds.maxTbtMs * 0.25),
      );
      if (tbtMs - thresholds.maxTbtMs <= margin) {
        borderlineRules.push(`perf:${p}:tbt`);
      } else {
        nonBorderlineRules.push(`perf:${p}:tbt`);
      }
    }
  }

  if (thresholds.maxCls !== undefined && inScope('cls')) {
    const cls = summary.metrics.clsValue;
    if (cls === null) {
      deterministicFailures.push(`perf:${p}:cls:missing`);
    } else if (
      cls > thresholds.maxCls &&
      !isPerfMetricWaived(waivers, p, 'cls')
    ) {
      if (cls - thresholds.maxCls <= BORDERLINE_CLS_MARGIN + 1e-9) {
        borderlineRules.push(`perf:${p}:cls`);
      } else {
        nonBorderlineRules.push(`perf:${p}:cls`);
      }
    }
  }

  const passed =
    deterministicFailures.length === 0 &&
    borderlineRules.length === 0 &&
    nonBorderlineRules.length === 0;
  const retryable =
    !passed &&
    deterministicFailures.length === 0 &&
    nonBorderlineRules.length === 0 &&
    borderlineRules.length > 0;

  return {
    passed,
    retryable,
    deterministicFailures,
    borderlineRules,
    nonBorderlineRules,
  };
}

function toSample(
  attempt: number,
  summary: LighthousePresetSummary,
  passed: boolean,
): PerfStabilizationSample {
  return {
    attempt,
    performance: summary.scores.performance ?? null,
    longTasks: summary.longTasks.length,
    tbtMs: summary.metrics.tbtMs,
    clsValue: summary.metrics.clsValue,
    passed,
    elapsedMs: summary.elapsedMs,
  };
}

function pickMedianByPerf(
  candidates: readonly LighthousePresetSummary[],
): LighthousePresetSummary {
  const sorted = [...candidates].sort((a, b) => {
    const ap = a.scores.performance ?? -1;
    const bp = b.scores.performance ?? -1;
    if (ap !== bp) return ap - bp;
    return a.longTasks.length - b.longTasks.length;
  });
  return sorted[Math.floor(sorted.length / 2)]!;
}

/** 串行执行单档位 Lighthouse 并在命中噪声边缘失败时按上限稳定重跑 */
export async function runWithPerfStabilization(options: {
  readonly noiseRetries: number;
  readonly thresholds: LighthouseThresholds;
  readonly waivers?: readonly WaiverRule[];
  readonly activeRules?: readonly string[];
  readonly runAttempt: (attempt: number) => Promise<LighthousePresetSummary>;
  readonly onRetry?: (info: {
    readonly attempt: number;
    readonly maxAttempts: number;
    readonly triggeredRules: readonly string[];
  }) => void;
}): Promise<LighthousePresetSummary> {
  const retries = Math.max(
    0,
    Math.min(Math.round(options.noiseRetries), MAX_NOISE_RETRIES),
  );
  const firstSummary = await options.runAttempt(1);
  const firstCheck = assessBorderlinePerfFailure(
    firstSummary,
    options.thresholds,
    options.waivers,
    options.activeRules,
  );

  if (firstCheck.passed || !firstCheck.retryable || retries === 0) {
    return firstSummary;
  }

  const maxAttempts = 1 + retries;
  // retries === 1: 首跑噪声抖动 + 1 次干净复验即收敛; retries >= 2: 要求严格多数通过防单次碰运气
  const neededPasses = retries === 1 ? 1 : Math.floor(maxAttempts / 2) + 1;
  const triggeredRules = [...firstCheck.borderlineRules];
  const samples: PerfStabilizationSample[] = [toSample(1, firstSummary, false)];
  const passedSummaries: LighthousePresetSummary[] = [];
  const failedSummaries: LighthousePresetSummary[] = [firstSummary];

  for (let attempt = 2; attempt <= maxAttempts; attempt += 1) {
    const remaining = maxAttempts - attempt + 1;
    if (passedSummaries.length + remaining < neededPasses) {
      break;
    }
    options.onRetry?.({ attempt, maxAttempts, triggeredRules });
    const nextSummary = await options.runAttempt(attempt);
    const nextCheck = assessBorderlinePerfFailure(
      nextSummary,
      options.thresholds,
      options.waivers,
      options.activeRules,
    );
    samples.push(toSample(attempt, nextSummary, nextCheck.passed));
    if (nextCheck.passed) {
      passedSummaries.push(nextSummary);
      if (passedSummaries.length >= neededPasses) break;
    } else {
      failedSummaries.push(nextSummary);
    }
  }

  const stabilized = passedSummaries.length >= neededPasses;
  const chosen = stabilized
    ? pickMedianByPerf(passedSummaries)
    : pickMedianByPerf(failedSummaries);
  const stabilization: PerfStabilizationInfo = {
    retriesConfigured: retries,
    attempts: samples.length,
    retried: true,
    stabilized,
    triggeredRules,
    samples,
  };
  return {
    ...chosen,
    stabilization,
  };
}

const CAT_CHECKS: ReadonlyArray<{
  readonly lhrKey: string;
  readonly thresholdKey: keyof Pick<
    LighthouseThresholds,
    'performance' | 'accessibility' | 'bestPractices' | 'seo'
  >;
}> = [
  { lhrKey: 'performance', thresholdKey: 'performance' },
  { lhrKey: 'accessibility', thresholdKey: 'accessibility' },
  { lhrKey: 'best-practices', thresholdKey: 'bestPractices' },
  { lhrKey: 'seo', thresholdKey: 'seo' },
];

function pushThresholdBoundFinding(input: {
  readonly id: string;
  readonly label: string;
  readonly value: number | null;
  readonly limit: number;
  readonly unit: string;
  readonly summary: LighthousePresetSummary;
  readonly out: ProbeFinding[];
}): void {
  const { id, label, value, limit, unit, summary, out } = input;
  if (value === null) {
    out.push({
      id,
      probe: 'perf',
      status: 'SKIP',
      title: `${summary.preset} ${label} is missing`,
      value: null,
      threshold: limit,
      device: summary.preset,
      route: summary.route,
    });
    return;
  }
  const over = value > limit;
  out.push({
    id,
    probe: 'perf',
    status: over ? 'FAIL' : 'PASS',
    title: `${summary.preset} ${label}=${value}${unit} ${over ? '>' : '<='} ${limit}${unit}`,
    value,
    threshold: limit,
    device: summary.preset,
    route: summary.route,
  });
}

function appendWaivedLighthouseFindings(
  summary: LighthousePresetSummary,
  findings: readonly LighthouseFinding[],
  out: ProbeFinding[],
): void {
  for (const lf of findings) {
    if (lf.waived === true) {
      out.push({
        id: lf.id,
        probe: 'perf',
        status: 'WAIVED',
        title: `${summary.preset} ${lf.id}: ${lf.title}`,
        waiverReason: lf.waiverReason,
        device: summary.preset,
        route: summary.route,
      });
    }
  }
}

/** 将 Lighthouse 各档位摘要转换为统一 `ProbeFinding[]` 并应用豁免 */
export function buildPerfFindings(
  summaries: readonly LighthousePresetSummary[],
  thresholds: LighthouseThresholds,
  waivers: readonly WaiverRule[] | undefined,
  locale: RimLocale,
  deviceThresholds?: Readonly<Record<DeviceMode, LighthouseThresholds>>,
): ProbeFinding[] {
  const rawFindings: ProbeFinding[] = [];
  for (const s of summaries) {
    const th = deviceThresholds?.[s.preset] ?? thresholds;
    if (s.runtimeError !== undefined) {
      rawFindings.push({
        id: `perf:${s.preset}:runtime`,
        probe: 'perf',
        status: 'FAIL',
        title: `${s.preset} runtimeError (${s.runtimeError.code ?? 'ERROR'}): ${s.runtimeError.message}`,
        device: s.preset,
        route: s.route,
      });
    }
    for (const cat of CAT_CHECKS) {
      const score = s.scores[cat.lhrKey];
      const minVal = th[cat.thresholdKey];
      if (score === null || score === undefined || !Number.isFinite(score)) {
        rawFindings.push({
          id: `perf:${s.preset}:${cat.lhrKey}`,
          probe: 'perf',
          status: 'SKIP',
          title: rimT(
            locale,
            `${s.preset} ${cat.lhrKey} 得分缺失 (null)`,
            `${s.preset} ${cat.lhrKey} score missing (null)`,
          ),
          value: null,
          threshold: minVal,
          device: s.preset,
          route: s.route,
        });
      } else {
        rawFindings.push({
          id: `perf:${s.preset}:${cat.lhrKey}`,
          probe: 'perf',
          status: score < minVal ? 'FAIL' : 'PASS',
          title: `${s.preset} ${cat.lhrKey}=${score} ${score < minVal ? '<' : '>='} ${minVal}`,
          value: score,
          threshold: minVal,
          device: s.preset,
          route: s.route,
        });
      }
    }
    if (!s.longTasksAuditPresent) {
      rawFindings.push({
        id: `perf:${s.preset}:long-tasks`,
        probe: 'perf',
        status: 'SKIP',
        title: `${s.preset} long-tasks audit missing`,
        device: s.preset,
        route: s.route,
      });
    } else {
      pushThresholdBoundFinding({
        id: `perf:${s.preset}:long-tasks`,
        label: 'long-tasks',
        value: s.longTasks.length,
        limit: th.maxLongTasks,
        unit: '',
        summary: s,
        out: rawFindings,
      });
    }
    if (th.maxTbtMs !== undefined) {
      pushThresholdBoundFinding({
        id: `perf:${s.preset}:tbt`,
        label: 'tbt',
        value: s.metrics.tbtMs,
        limit: th.maxTbtMs,
        unit: 'ms',
        summary: s,
        out: rawFindings,
      });
    }
    if (th.maxCls !== undefined) {
      pushThresholdBoundFinding({
        id: `perf:${s.preset}:cls`,
        label: 'cls',
        value: s.metrics.clsValue,
        limit: th.maxCls,
        unit: '',
        summary: s,
        out: rawFindings,
      });
    }
    appendWaivedLighthouseFindings(s, s.findings, rawFindings);
  }
  return applyWaiversToFindings(rawFindings, waivers);
}

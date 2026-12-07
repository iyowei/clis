/**
 * Lighthouse 细粒度防假绿裁定子模块 (`verdict-lighthouse.ts`)。
 */
import { type RimLocale, rimT } from './locale.ts';
import type {
  DeviceMode,
  GateCheckItem,
  GateCheckStatus,
  LighthousePresetSummary,
  LighthouseThresholds,
  WaiverRule,
} from './types.ts';
import { matchWaiver } from './waivers.ts';

const KEBAB_AUDIT_RE = /^[a-z][a-z0-9-]{1,63}$/;

const CATEGORY_MAP: ReadonlyArray<{
  readonly lhrKey: string;
  readonly thresholdKey: keyof Pick<
    LighthouseThresholds,
    'performance' | 'accessibility' | 'bestPractices' | 'seo'
  >;
  readonly zhLabel: string;
  readonly enLabel: string;
}> = [
  {
    lhrKey: 'performance',
    thresholdKey: 'performance',
    zhLabel: '性能',
    enLabel: 'performance',
  },
  {
    lhrKey: 'accessibility',
    thresholdKey: 'accessibility',
    zhLabel: '无障碍',
    enLabel: 'accessibility',
  },
  {
    lhrKey: 'best-practices',
    thresholdKey: 'bestPractices',
    zhLabel: '最佳实践',
    enLabel: 'best-practices',
  },
  { lhrKey: 'seo', thresholdKey: 'seo', zhLabel: 'SEO', enLabel: 'seo' },
];

function evaluateMetricUpperBound(options: {
  readonly id: string;
  readonly perfId: string;
  readonly label: string;
  readonly value: number | null;
  readonly limit: number;
  readonly unit: string;
  readonly missingCode: string;
  readonly failCode: string;
  readonly waivers: readonly WaiverRule[] | undefined;
  readonly checks: GateCheckItem[];
}): void {
  const {
    id,
    perfId,
    label,
    value,
    limit,
    unit,
    missingCode,
    failCode,
    waivers,
    checks,
  } = options;
  if (value === null) {
    checks.push({
      id,
      gate: 'lighthouse',
      status: 'skip',
      code: missingCode,
      message: `${label} is missing`,
    });
    return;
  }
  const waived =
    matchWaiver(waivers, id, 'perf') ?? matchWaiver(waivers, perfId, 'perf');
  if (value > limit) {
    if (waived !== undefined) {
      checks.push({
        id,
        gate: 'lighthouse',
        status: 'waived',
        code: 'WAIVED',
        waiverReason: waived.reason,
        message: `${label}=${value}${unit} > ${limit}${unit} (WAIVED: ${waived.reason})`,
      });
    } else {
      checks.push({
        id,
        gate: 'lighthouse',
        status: 'fail',
        code: failCode,
        message: `${label}=${value}${unit} > ${limit}${unit}`,
      });
    }
    return;
  }
  checks.push({
    id,
    gate: 'lighthouse',
    status: 'pass',
    message: `${label}=${value}${unit} <= ${limit}${unit}`,
  });
}

function evaluateSingleSummary(
  summary: LighthousePresetSummary,
  thresholds: LighthouseThresholds,
  waivers: readonly WaiverRule[] | undefined,
  rules: readonly string[] | undefined,
  locale: RimLocale,
  checks: GateCheckItem[],
): void {
  const p = summary.preset;
  const routeSuffix =
    summary.route !== undefined && summary.route !== '/'
      ? `(${summary.route})`
      : '';
  if (summary.runtimeError !== undefined) {
    checks.push({
      id: `lighthouse:${p}:runtime`,
      gate: 'lighthouse',
      status: 'fail',
      code: 'LIGHTHOUSE_RUNTIME_ERROR',
      message: `${p}${routeSuffix} runtimeError (${summary.runtimeError.code ?? 'ERROR'}): ${summary.runtimeError.message}`,
    });
  }

  for (const cat of CATEGORY_MAP) {
    const score = summary.scores[cat.lhrKey];
    const minVal = thresholds[cat.thresholdKey];
    const id = `lighthouse:${p}:${cat.lhrKey}`;
    const waived =
      matchWaiver(waivers, id, 'perf') ??
      matchWaiver(waivers, `perf:${p}:${cat.lhrKey}`, 'perf');
    if (score === null || score === undefined || !Number.isFinite(score)) {
      checks.push({
        id,
        gate: 'lighthouse',
        status: 'skip',
        code: 'MISSING_CATEGORY_SCORE',
        message: rimT(
          locale,
          `${p}${routeSuffix} ${cat.zhLabel}得分缺失 (null), 无法通过严格门禁`,
          `${p}${routeSuffix} ${cat.enLabel} score is missing (null)`,
        ),
      });
    } else if (score < minVal) {
      if (waived !== undefined) {
        checks.push({
          id,
          gate: 'lighthouse',
          status: 'waived',
          code: 'WAIVED',
          waiverReason: waived.reason,
          message: `${p}${routeSuffix} ${cat.lhrKey}=${score} < ${minVal} (WAIVED: ${waived.reason})`,
        });
      } else {
        checks.push({
          id,
          gate: 'lighthouse',
          status: 'fail',
          code: 'SCORE_BELOW_THRESHOLD',
          message: `${p}${routeSuffix} ${cat.lhrKey}=${score} < ${minVal}`,
        });
      }
    } else {
      checks.push({
        id,
        gate: 'lighthouse',
        status: 'pass',
        message: `${p}${routeSuffix} ${cat.lhrKey}=${score} >= ${minVal}`,
      });
    }
  }

  const ltId = `lighthouse:${p}:long-tasks`;
  if (!summary.longTasksAuditPresent) {
    checks.push({
      id: ltId,
      gate: 'lighthouse',
      status: 'skip',
      code: 'MISSING_LONG_TASKS_AUDIT',
      message: rimT(
        locale,
        `${p}${routeSuffix} 缺少 long-tasks 审计条目`,
        `${p}${routeSuffix} long-tasks audit is missing from LHR`,
      ),
    });
  } else {
    evaluateMetricUpperBound({
      id: ltId,
      perfId: `perf:${p}:long-tasks`,
      label: `${p}${routeSuffix} long-tasks`,
      value: summary.longTasks.length,
      limit: thresholds.maxLongTasks,
      unit: '',
      missingCode: 'MISSING_LONG_TASKS_AUDIT',
      failCode: 'LONG_TASKS_EXCEEDED',
      waivers,
      checks,
    });
  }

  if (thresholds.maxTbtMs !== undefined) {
    evaluateMetricUpperBound({
      id: `lighthouse:${p}:tbt`,
      perfId: `perf:${p}:tbt`,
      label: `${p}${routeSuffix} tbt`,
      value: summary.metrics.tbtMs,
      limit: thresholds.maxTbtMs,
      unit: 'ms',
      missingCode: 'MISSING_TBT_METRIC',
      failCode: 'TBT_EXCEEDED',
      waivers,
      checks,
    });
  }

  if (thresholds.maxCls !== undefined) {
    evaluateMetricUpperBound({
      id: `lighthouse:${p}:cls`,
      perfId: `perf:${p}:cls`,
      label: `${p}${routeSuffix} cls`,
      value: summary.metrics.clsValue,
      limit: thresholds.maxCls,
      unit: '',
      missingCode: 'MISSING_CLS_METRIC',
      failCode: 'CLS_EXCEEDED',
      waivers,
      checks,
    });
  }

  for (const lf of summary.findings) {
    if (lf.waived === true) {
      checks.push({
        id: `lighthouse:${p}:waived:${lf.id}`,
        gate: 'lighthouse',
        status: 'waived',
        code: 'WAIVED',
        waiverReason: lf.waiverReason,
        message: `${p}${routeSuffix} ${lf.id}: ${lf.title} (WAIVED: ${lf.waiverReason ?? ''})`,
      });
    }
  }

  if (
    rules !== undefined &&
    rules.length > 0 &&
    summary.runtimeError === undefined
  ) {
    for (const rawRule of rules) {
      if (rawRule.includes('*')) continue;
      const lower = rawRule.toLowerCase();
      if (!KEBAB_AUDIT_RE.test(lower)) continue;
      const hit = summary.findings.find((lf) => lf.id.toLowerCase() === lower);
      if (hit !== undefined) {
        if (hit.waived === true) continue;
        checks.push({
          id: hit.id,
          gate: 'lighthouse',
          status: 'fail',
          code: 'AUDIT_FAILED',
          message: `${p}${routeSuffix} ${hit.id}: ${hit.title}${hit.displayValue !== '' ? ` (${hit.displayValue})` : ''}`,
        });
      } else if (
        summary.passedAuditIds?.some((aid) => aid.toLowerCase() === lower) ===
        true
      ) {
        checks.push({
          id: rawRule,
          gate: 'lighthouse',
          status: 'pass',
          message: rimT(
            locale,
            `${p}${routeSuffix} ${rawRule} 靶向复测通过`,
            `${p}${routeSuffix} ${rawRule} targeted audit passed`,
          ),
        });
      }
    }
  }
}

/** 将 Lighthouse 各档位评分、长任务、TBT、CLS 与豁免展开为离散门禁检查项 */
export function evaluateLighthouseChecks(
  input: {
    readonly lighthouseStatus: GateCheckStatus;
    readonly lighthouseReason?: string;
    readonly lighthouseSummaries: readonly LighthousePresetSummary[];
    readonly thresholds: LighthouseThresholds;
    readonly deviceThresholds?: Readonly<
      Record<DeviceMode, LighthouseThresholds>
    >;
    readonly waivers?: readonly WaiverRule[];
    readonly rules?: readonly string[];
    readonly locale: RimLocale;
  },
  checks: GateCheckItem[],
): void {
  const {
    lighthouseStatus,
    lighthouseReason,
    lighthouseSummaries,
    thresholds,
    deviceThresholds,
    waivers,
    rules,
    locale,
  } = input;
  if (lighthouseStatus === 'disabled') {
    checks.push({
      id: 'lighthouse',
      gate: 'lighthouse',
      status: 'disabled',
      message: rimT(
        locale,
        'Lighthouse 门禁已禁用',
        'Lighthouse gate disabled',
      ),
    });
    return;
  }
  if (lighthouseStatus === 'skip' || lighthouseSummaries.length === 0) {
    checks.push({
      id: 'lighthouse',
      gate: 'lighthouse',
      status: 'skip',
      code: 'LIGHTHOUSE_SKIPPED',
      message:
        lighthouseReason ??
        rimT(
          locale,
          'Lighthouse 审计未产出有效档位结果',
          'Lighthouse audit produced no preset results',
        ),
    });
    return;
  }

  for (const summary of lighthouseSummaries) {
    const devThresholds = deviceThresholds?.[summary.preset] ?? thresholds;
    evaluateSingleSummary(
      summary,
      devThresholds,
      waivers,
      rules,
      locale,
      checks,
    );
  }
}

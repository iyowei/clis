/**
 * Lighthouse 细粒度防假绿裁定子模块 (`verdict-lighthouse.ts`)。
 */
import { type SiteGateLocale, sgT } from './locale.ts';
import type {
  GateCheckItem,
  GateCheckStatus,
  LighthousePresetSummary,
  LighthouseThresholds,
  WaiverRule,
} from './types.ts';
import { matchWaiver } from './waivers.ts';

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

function evaluateSingleSummary(
  summary: LighthousePresetSummary,
  thresholds: LighthouseThresholds,
  waivers: readonly WaiverRule[] | undefined,
  locale: SiteGateLocale,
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
        message: sgT(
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
      message: sgT(
        locale,
        `${p}${routeSuffix} 缺少 long-tasks 审计条目`,
        `${p}${routeSuffix} long-tasks audit is missing from LHR`,
      ),
    });
  } else if (summary.longTasks.length > thresholds.maxLongTasks) {
    checks.push({
      id: ltId,
      gate: 'lighthouse',
      status: 'fail',
      code: 'LONG_TASKS_EXCEEDED',
      message: `${p}${routeSuffix} long-tasks=${summary.longTasks.length} > ${thresholds.maxLongTasks}`,
    });
  } else {
    checks.push({
      id: ltId,
      gate: 'lighthouse',
      status: 'pass',
      message: `${p}${routeSuffix} long-tasks=${summary.longTasks.length} <= ${thresholds.maxLongTasks}`,
    });
  }

  if (thresholds.maxTbtMs !== undefined) {
    const tbtId = `lighthouse:${p}:tbt`;
    if (summary.metrics.tbtMs === null) {
      checks.push({
        id: tbtId,
        gate: 'lighthouse',
        status: 'skip',
        code: 'MISSING_TBT_METRIC',
        message: `${p}${routeSuffix} tbtMs is missing`,
      });
    } else if (summary.metrics.tbtMs > thresholds.maxTbtMs) {
      checks.push({
        id: tbtId,
        gate: 'lighthouse',
        status: 'fail',
        code: 'TBT_EXCEEDED',
        message: `${p}${routeSuffix} tbt=${summary.metrics.tbtMs}ms > ${thresholds.maxTbtMs}ms`,
      });
    } else {
      checks.push({
        id: tbtId,
        gate: 'lighthouse',
        status: 'pass',
        message: `${p}${routeSuffix} tbt=${summary.metrics.tbtMs}ms <= ${thresholds.maxTbtMs}ms`,
      });
    }
  }

  if (thresholds.maxCls !== undefined) {
    const clsId = `lighthouse:${p}:cls`;
    if (summary.metrics.clsValue === null) {
      checks.push({
        id: clsId,
        gate: 'lighthouse',
        status: 'skip',
        code: 'MISSING_CLS_METRIC',
        message: `${p}${routeSuffix} cls is missing`,
      });
    } else if (summary.metrics.clsValue > thresholds.maxCls) {
      checks.push({
        id: clsId,
        gate: 'lighthouse',
        status: 'fail',
        code: 'CLS_EXCEEDED',
        message: `${p}${routeSuffix} cls=${summary.metrics.clsValue} > ${thresholds.maxCls}`,
      });
    } else {
      checks.push({
        id: clsId,
        gate: 'lighthouse',
        status: 'pass',
        message: `${p}${routeSuffix} cls=${summary.metrics.clsValue} <= ${thresholds.maxCls}`,
      });
    }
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
}

/** 将 Lighthouse 各档位评分、长任务、TBT、CLS 与豁免展开为离散门禁检查项 */
export function evaluateLighthouseChecks(
  input: {
    readonly lighthouseStatus: GateCheckStatus;
    readonly lighthouseReason?: string;
    readonly lighthouseSummaries: readonly LighthousePresetSummary[];
    readonly thresholds: LighthouseThresholds;
    readonly waivers?: readonly WaiverRule[];
    readonly locale: SiteGateLocale;
  },
  checks: GateCheckItem[],
): void {
  const {
    lighthouseStatus,
    lighthouseReason,
    lighthouseSummaries,
    thresholds,
    waivers,
    locale,
  } = input;
  if (lighthouseStatus === 'disabled') {
    checks.push({
      id: 'lighthouse',
      gate: 'lighthouse',
      status: 'disabled',
      message: sgT(locale, 'Lighthouse 门禁已禁用', 'Lighthouse gate disabled'),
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
        sgT(
          locale,
          'Lighthouse 审计未产出有效档位结果',
          'Lighthouse audit produced no preset results',
        ),
    });
    return;
  }

  for (const summary of lighthouseSummaries) {
    evaluateSingleSummary(summary, thresholds, waivers, locale, checks);
  }
}

/**
 * 确定性门禁裁定引擎与 `--strict` 防假绿 `SKIP` 策略 (`verdict.ts`, ADR 0034)。
 * 严格区分五态 (`pass` | `warn` | `fail` | `skip` | `disabled`):
 * - `--strict` 下任一 `fail` 必红;
 * - `--strict` 下任一未在 `strictAllowSkip` 显式豁免的 `skip` 升级为 `SKIP_IN_STRICT_MODE` 必红;
 * - `--strict` 下实际执行检查数为 0 时以 `NO_CHECKS_EXECUTED` 必红, 彻底杜绝假绿。
 */
import { type SiteGateLocale, sgT } from './locale.ts';
import type {
  GateCheckItem,
  GateVerdict,
  HttpGateResult,
  LighthousePresetSummary,
  LighthouseThresholds,
  SmokeGateResult,
} from './types.ts';

export interface EvaluateVerdictInput {
  readonly strict: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly thresholds: LighthouseThresholds;
  readonly http: HttpGateResult;
  readonly lighthouseStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled';
  readonly lighthouseReason?: string;
  readonly lighthouseSummaries: readonly LighthousePresetSummary[];
  readonly smoke: SmokeGateResult;
  readonly locale: SiteGateLocale;
}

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

function evaluateHttpChecks(
  http: HttpGateResult,
  locale: SiteGateLocale,
  checks: GateCheckItem[],
): void {
  if (http.status === 'disabled') {
    checks.push({
      id: 'http',
      gate: 'http',
      status: 'disabled',
      message: sgT(locale, 'HTTP 门禁已禁用', 'HTTP gate disabled'),
    });
    return;
  }
  if (http.status === 'skip') {
    checks.push({
      id: 'http',
      gate: 'http',
      status: 'skip',
      code: 'HTTP_SKIPPED',
      message:
        http.reason ?? sgT(locale, 'HTTP 门禁被跳过', 'HTTP gate was skipped'),
    });
    return;
  }
  for (const route of http.routes) {
    const id = `http:${route.method}:${route.path}`;
    if (!route.passed) {
      checks.push({
        id,
        gate: 'http',
        status: 'fail',
        code: 'HTTP_ROUTE_FAILED',
        message: `${route.method} ${route.path}: ${route.failureReason ?? 'failed'}`,
      });
    } else if (route.missingWarnHeaders.length > 0) {
      checks.push({
        id,
        gate: 'http',
        status: 'warn',
        code: 'HTTP_SECURITY_HEADER_MISSING',
        message: sgT(
          locale,
          `${route.method} ${route.path} (${route.status}, ${route.ttfbMs}ms) 建议补充安全头: ${route.missingWarnHeaders.join(', ')}`,
          `${route.method} ${route.path} (${route.status}, ${route.ttfbMs}ms) missing recommended headers: ${route.missingWarnHeaders.join(', ')}`,
        ),
      });
    } else {
      checks.push({
        id,
        gate: 'http',
        status: 'pass',
        message: `${route.method} ${route.path} -> ${route.status} (${route.ttfbMs}ms${route.contentEncoding !== null ? `, ${route.contentEncoding}` : ''})`,
      });
    }
  }
}

function evaluateLighthouseChecks(
  input: EvaluateVerdictInput,
  checks: GateCheckItem[],
): void {
  const {
    lighthouseStatus,
    lighthouseReason,
    lighthouseSummaries,
    thresholds,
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
    const p = summary.preset;
    if (summary.runtimeError !== undefined) {
      checks.push({
        id: `lighthouse:${p}:runtime`,
        gate: 'lighthouse',
        status: 'fail',
        code: 'LIGHTHOUSE_RUNTIME_ERROR',
        message: `${p} runtimeError (${summary.runtimeError.code ?? 'ERROR'}): ${summary.runtimeError.message}`,
      });
    }

    for (const cat of CATEGORY_MAP) {
      const score = summary.scores[cat.lhrKey];
      const minVal = thresholds[cat.thresholdKey];
      const id = `lighthouse:${p}:${cat.lhrKey}`;
      if (score === null || score === undefined || !Number.isFinite(score)) {
        checks.push({
          id,
          gate: 'lighthouse',
          status: 'skip',
          code: 'MISSING_CATEGORY_SCORE',
          message: sgT(
            locale,
            `${p} ${cat.zhLabel}得分缺失 (null), 无法通过严格门禁`,
            `${p} ${cat.enLabel} score is missing (null)`,
          ),
        });
      } else if (score < minVal) {
        checks.push({
          id,
          gate: 'lighthouse',
          status: 'fail',
          code: 'SCORE_BELOW_THRESHOLD',
          message: `${p} ${cat.lhrKey}=${score} < ${minVal}`,
        });
      } else {
        checks.push({
          id,
          gate: 'lighthouse',
          status: 'pass',
          message: `${p} ${cat.lhrKey}=${score} >= ${minVal}`,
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
          `${p} 缺少 long-tasks 审计条目`,
          `${p} long-tasks audit is missing from LHR`,
        ),
      });
    } else if (summary.longTasks.length > thresholds.maxLongTasks) {
      checks.push({
        id: ltId,
        gate: 'lighthouse',
        status: 'fail',
        code: 'LONG_TASKS_EXCEEDED',
        message: `${p} long-tasks=${summary.longTasks.length} > ${thresholds.maxLongTasks}`,
      });
    } else {
      checks.push({
        id: ltId,
        gate: 'lighthouse',
        status: 'pass',
        message: `${p} long-tasks=${summary.longTasks.length} <= ${thresholds.maxLongTasks}`,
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
          message: `${p} tbtMs is missing`,
        });
      } else if (summary.metrics.tbtMs > thresholds.maxTbtMs) {
        checks.push({
          id: tbtId,
          gate: 'lighthouse',
          status: 'fail',
          code: 'TBT_EXCEEDED',
          message: `${p} tbt=${summary.metrics.tbtMs}ms > ${thresholds.maxTbtMs}ms`,
        });
      } else {
        checks.push({
          id: tbtId,
          gate: 'lighthouse',
          status: 'pass',
          message: `${p} tbt=${summary.metrics.tbtMs}ms <= ${thresholds.maxTbtMs}ms`,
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
          message: `${p} cls is missing`,
        });
      } else if (summary.metrics.clsValue > thresholds.maxCls) {
        checks.push({
          id: clsId,
          gate: 'lighthouse',
          status: 'fail',
          code: 'CLS_EXCEEDED',
          message: `${p} cls=${summary.metrics.clsValue} > ${thresholds.maxCls}`,
        });
      } else {
        checks.push({
          id: clsId,
          gate: 'lighthouse',
          status: 'pass',
          message: `${p} cls=${summary.metrics.clsValue} <= ${thresholds.maxCls}`,
        });
      }
    }
  }
}

function evaluateSmokeChecks(
  smoke: SmokeGateResult,
  locale: SiteGateLocale,
  checks: GateCheckItem[],
): void {
  if (smoke.status === 'disabled') {
    checks.push({
      id: 'smoke',
      gate: 'smoke',
      status: 'disabled',
      message: sgT(locale, 'CDP 冒烟门禁已禁用', 'CDP smoke gate disabled'),
    });
    return;
  }
  if (smoke.status === 'skip') {
    checks.push({
      id: 'smoke',
      gate: 'smoke',
      status: 'skip',
      code: 'SMOKE_SKIPPED',
      message:
        smoke.reason ??
        sgT(locale, 'CDP 冒烟门禁被跳过', 'CDP smoke gate was skipped'),
    });
    return;
  }
  if (smoke.status === 'fail') {
    checks.push({
      id: 'smoke',
      gate: 'smoke',
      status: 'fail',
      code: 'SMOKE_FAILED',
      message:
        smoke.reason ??
        sgT(locale, 'CDP 冒烟门禁未通过', 'CDP smoke gate failed'),
    });
    return;
  }
  const passMsg =
    smoke.mode === 'command'
      ? sgT(
          locale,
          `外部冒烟命令通过 (${smoke.elapsedMs}ms)`,
          `External smoke command passed (${smoke.elapsedMs}ms)`,
        )
      : sgT(
          locale,
          `CDP 冒烟通过 (${smoke.steps.length} 步, ${smoke.pageExceptions.length} 异常, ${smoke.consoleErrors.length} 控制台错误, ${smoke.failedRequests.length} 失败请求)`,
          `CDP smoke passed (${smoke.steps.length} steps, ${smoke.pageExceptions.length} exceptions, ${smoke.consoleErrors.length} console errors, ${smoke.failedRequests.length} failed requests)`,
        );
  checks.push({
    id: 'smoke',
    gate: 'smoke',
    status: 'pass',
    message: passMsg,
  });
}

/** 汇总所有闸门检查并依据 `--strict` 防假绿策略给出最终裁定 */
export function evaluateGateVerdict(input: EvaluateVerdictInput): GateVerdict {
  const checks: GateCheckItem[] = [];
  evaluateHttpChecks(input.http, input.locale, checks);
  evaluateLighthouseChecks(input, checks);
  evaluateSmokeChecks(input.smoke, input.locale, checks);

  const allowSkip = new Set(input.strictAllowSkip ?? []);
  const failures: GateCheckItem[] = [];
  const warnings: GateCheckItem[] = [];
  const skipped: GateCheckItem[] = [];
  const disabled: GateCheckItem[] = [];
  let executedCount = 0;

  for (const item of checks) {
    if (item.status === 'disabled') {
      disabled.push(item);
      continue;
    }
    if (item.status === 'skip') {
      skipped.push(item);
      if (
        input.strict &&
        !allowSkip.has(item.id) &&
        !allowSkip.has(item.gate)
      ) {
        failures.push({
          ...item,
          status: 'fail',
          code: 'SKIP_IN_STRICT_MODE',
          message: sgT(
            input.locale,
            `严格模式禁止跳过项 [${item.id}]: ${item.message}`,
            `Strict mode rejects skipped check [${item.id}]: ${item.message}`,
          ),
        });
      }
      continue;
    }
    executedCount += 1;
    if (item.status === 'fail') failures.push(item);
    else if (item.status === 'warn') warnings.push(item);
  }

  if (input.strict && executedCount === 0) {
    failures.push({
      id: 'gate:zero-checks',
      gate: 'http',
      status: 'fail',
      code: 'NO_CHECKS_EXECUTED',
      message: sgT(
        input.locale,
        '严格模式拦截空跑: 实际执行检查数为 0',
        'Strict mode rejected empty run: 0 checks were executed',
      ),
    });
  }

  const passed = input.strict ? failures.length === 0 : true;
  return {
    passed,
    strict: input.strict,
    checks,
    failures,
    warnings,
    skipped,
    disabled,
    executedCount,
  };
}

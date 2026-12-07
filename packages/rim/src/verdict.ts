/**
 * 确定性门禁裁定引擎与 `--strict` 防假绿 `SKIP` 策略 (`verdict.ts`, ADR 0034)。
 */
import { type RimLocale, rimT } from './locale.ts';
import {
  inferProbeFromRuleId,
  matchesAnyRule,
  matchesRulePattern,
} from './rules.ts';
import type {
  DeviceMode,
  GateCheckItem,
  GateCheckStatus,
  GateVerdict,
  HttpGateResult,
  LighthousePresetSummary,
  LighthouseThresholds,
  ProbeFinding,
  ProbeId,
  ProbeResult,
  ProbeStatus,
  SmokeGateResult,
  WaiverRule,
} from './types.ts';
import { evaluateLighthouseChecks } from './verdict-lighthouse.ts';

export interface EvaluateVerdictInput {
  readonly strict: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly rules?: readonly string[];
  readonly thresholds: LighthouseThresholds;
  readonly deviceThresholds?: Readonly<
    Record<DeviceMode, LighthouseThresholds>
  >;
  readonly waivers?: readonly WaiverRule[];
  readonly probes?: readonly ProbeResult[];
  readonly disabledProbes?: readonly ProbeId[];
  readonly http: HttpGateResult;
  readonly lighthouseStatus: GateCheckStatus;
  readonly lighthouseReason?: string;
  readonly lighthouseSummaries: readonly LighthousePresetSummary[];
  readonly smoke: SmokeGateResult;
  readonly locale: RimLocale;
}

function probeStatusToCheckStatus(status: ProbeStatus): GateCheckStatus {
  if (status === 'PASS') return 'pass';
  if (status === 'WARN') return 'warn';
  if (status === 'FAIL') return 'fail';
  if (status === 'WAIVED') return 'waived';
  return 'skip';
}

function formatProbeFindingMessage(
  f: ProbeFinding,
  status: GateCheckStatus,
): string {
  if (status === 'waived' && f.waiverReason !== undefined) {
    return `${f.title} (WAIVED: ${f.waiverReason})`;
  }
  if (f.detail !== undefined) return `${f.title}: ${f.detail}`;
  return f.title;
}

function evaluateHttpChecks(
  http: HttpGateResult,
  locale: RimLocale,
  checks: GateCheckItem[],
): void {
  if (http.status === 'disabled') {
    checks.push({
      id: 'http',
      gate: 'http',
      status: 'disabled',
      message: rimT(locale, 'HTTP 门禁已禁用', 'HTTP gate disabled'),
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
        http.reason ?? rimT(locale, 'HTTP 门禁被跳过', 'HTTP gate was skipped'),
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
        message: rimT(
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

function evaluateSmokeChecks(
  smoke: SmokeGateResult,
  locale: RimLocale,
  checks: GateCheckItem[],
): void {
  if (smoke.status === 'disabled') {
    checks.push({
      id: 'smoke',
      gate: 'smoke',
      status: 'disabled',
      message: rimT(locale, 'CDP 冒烟门禁已禁用', 'CDP smoke gate disabled'),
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
        rimT(locale, 'CDP 冒烟门禁被跳过', 'CDP smoke gate was skipped'),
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
        rimT(locale, 'CDP 冒烟门禁未通过', 'CDP smoke gate failed'),
    });
    return;
  }
  const passMsg =
    smoke.mode === 'command'
      ? rimT(
          locale,
          `外部冒烟命令通过 (${smoke.elapsedMs}ms)`,
          `External smoke command passed (${smoke.elapsedMs}ms)`,
        )
      : rimT(
          locale,
          `CDP 冒烟通过 (${smoke.steps.length} 步, ${smoke.pageExceptions.length} 异常, ${smoke.consoleErrors.length} 控制台错误, ${smoke.failedRequests.length} 失败请求)`,
          `CDP smoke passed (${smoke.steps.length} steps, ${smoke.pageExceptions.length} exceptions, ${smoke.consoleErrors.length} console errors, ${smoke.failedRequests.length} failed requests)`,
        );
  checks.push({ id: 'smoke', gate: 'smoke', status: 'pass', message: passMsg });
}

function appendPerfSkippedFindings(
  findings: readonly ProbeFinding[],
  checks: GateCheckItem[],
  startIdx: number,
): void {
  for (const f of findings) {
    if (f.status !== 'SKIP') continue;
    const exists = checks
      .slice(startIdx)
      .some((c) => matchesAnyRule(c.id, [f.id]));
    if (!exists) {
      checks.push({
        id: f.id,
        gate: 'perf',
        status: 'skip',
        code: 'PERF_SKIPPED',
        message: formatProbeFindingMessage(f, 'skip'),
      });
    }
  }
}

function evaluateUnifiedProbes(
  probes: readonly ProbeResult[],
  disabledProbes: readonly ProbeId[] | undefined,
  input: EvaluateVerdictInput,
  checks: GateCheckItem[],
): void {
  const hasRuleFilter = input.rules !== undefined && input.rules.length > 0;
  for (const probe of probes) {
    if (probe.id === 'perf') {
      const beforeLen = checks.length;
      evaluateLighthouseChecks(input, checks);
      if (hasRuleFilter) {
        appendPerfSkippedFindings(probe.findings, checks, beforeLen);
      }
      continue;
    }
    if (probe.status === 'SKIP' && probe.findings.length === 0) {
      checks.push({
        id: probe.id,
        gate: probe.id,
        status: 'skip',
        code: `${probe.id.toUpperCase()}_SKIPPED`,
        message:
          probe.reason ??
          rimT(
            input.locale,
            `探针 ${probe.id} 被跳过`,
            `Probe ${probe.id} was skipped`,
          ),
      });
      continue;
    }
    if (probe.findings.length === 0) {
      if (!hasRuleFilter) {
        checks.push({
          id: probe.id,
          gate: probe.id,
          status: probeStatusToCheckStatus(probe.status),
          message: `${probe.id}: ${probe.status}`,
        });
      }
      continue;
    }
    for (const f of probe.findings) {
      const status = probeStatusToCheckStatus(f.status);
      checks.push({
        id: f.id,
        gate: probe.id,
        status,
        ...(status === 'fail'
          ? { code: `${probe.id.toUpperCase()}_FAILED` }
          : {}),
        ...(status === 'skip'
          ? { code: `${probe.id.toUpperCase()}_SKIPPED` }
          : {}),
        ...(status === 'waived'
          ? { code: 'WAIVED', waiverReason: f.waiverReason }
          : {}),
        message: formatProbeFindingMessage(f, status),
      });
    }
  }

  for (const disabledId of disabledProbes ?? []) {
    checks.push({
      id: disabledId,
      gate: disabledId,
      status: 'disabled',
      message: rimT(
        input.locale,
        `探针 ${disabledId} 已禁用`,
        `Probe ${disabledId} disabled`,
      ),
    });
  }
}

/** 汇总所有闸门检查并依据 `--strict` 防假绿策略给出最终裁定 */
export function evaluateGateVerdict(input: EvaluateVerdictInput): GateVerdict {
  const checks: GateCheckItem[] = [];
  if (input.probes !== undefined) {
    evaluateUnifiedProbes(input.probes, input.disabledProbes, input, checks);
  } else {
    evaluateHttpChecks(input.http, input.locale, checks);
    evaluateLighthouseChecks(input, checks);
    evaluateSmokeChecks(input.smoke, input.locale, checks);
  }

  const activeRules =
    input.rules !== undefined && input.rules.length > 0 ? input.rules : null;
  const effectiveChecks =
    activeRules === null
      ? checks
      : checks.filter((item) => {
          if (item.status === 'disabled') return true;
          if (
            item.id.endsWith(':runtime') ||
            item.id.endsWith(':unreachable') ||
            item.id === 'load:requires-allow-load' ||
            item.code === 'LIGHTHOUSE_SKIPPED'
          ) {
            return true;
          }
          return matchesAnyRule(item.id, activeRules);
        });

  if (activeRules !== null) {
    for (const pat of activeRules) {
      const matchedAny = effectiveChecks.some(
        (item) =>
          item.status !== 'disabled' && matchesRulePattern(item.id, pat),
      );
      if (!matchedAny) {
        effectiveChecks.push({
          id: pat,
          gate: inferProbeFromRuleId(pat) ?? 'proto',
          status: 'skip',
          code: 'RULE_NOT_MATCHED',
          message: rimT(
            input.locale,
            `靶向规则 ${pat} 未命中任何已执行检查 (规则未知、探针未启用或与 --only/--skip 冲突)`,
            `Targeted rule ${pat} matched no executed check (unknown rule, disabled probe, or excluded by --only/--skip)`,
          ),
        });
      }
    }
  }

  const allowSkip = new Set(input.strictAllowSkip ?? []);
  const failures: GateCheckItem[] = [];
  const warnings: GateCheckItem[] = [];
  const waived: GateCheckItem[] = [];
  const skipped: GateCheckItem[] = [];
  const disabled: GateCheckItem[] = [];
  let executedCount = 0;

  for (const item of effectiveChecks) {
    if (item.status === 'disabled') {
      disabled.push(item);
      continue;
    }
    if (item.status === 'skip') {
      skipped.push(item);
      const allowedBySkipList =
        item.code === 'RULE_NOT_MATCHED'
          ? allowSkip.has(item.id)
          : allowSkip.has(item.id) || allowSkip.has(item.gate);
      if (input.strict && !allowedBySkipList) {
        failures.push({
          ...item,
          status: 'fail',
          code: 'SKIP_IN_STRICT_MODE',
          message: rimT(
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
    else if (item.status === 'waived') waived.push(item);
  }

  if (input.strict && executedCount === 0) {
    failures.push({
      id: 'gate:zero-checks',
      gate: 'proto',
      status: 'fail',
      code: 'NO_CHECKS_EXECUTED',
      message: rimT(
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
    checks: effectiveChecks,
    failures,
    warnings,
    waived,
    skipped,
    disabled,
    executedCount,
  };
}

/**
 * 单条靶向复测 (`--rule <id>`) 零假绿过滤与适用性校验子模块 (`rules-filter.ts`)。
 */
import { type RimLocale, rimT } from './locale.ts';
import {
  KEBAB_AUDIT_RE,
  extractDeviceFromRuleId,
  inferProbeFromRuleId,
  isKnownRuleForProbe,
  matchesAnyRule,
  matchesRulePattern,
} from './rules.ts';
import type {
  DeviceMode,
  LighthousePresetSummary,
  LighthouseThresholds,
  ProbeFinding,
  ProbeResult,
  RimConfig,
} from './types.ts';
import { aggregateProbeStatus } from './waivers.ts';

interface SkipCheckContext {
  readonly ruleId: string;
  readonly lower: string;
  readonly probe: ProbeResult;
  readonly targetUrl: string;
  readonly config: RimConfig;
  readonly thresholds: LighthouseThresholds;
  readonly deviceThresholds?: Readonly<
    Record<DeviceMode, LighthouseThresholds>
  >;
  readonly locale: RimLocale;
}

function getProtoSkipReason(ctx: SkipCheckContext): string | null {
  const { ruleId, lower, probe, config, locale } = ctx;
  if (lower.startsWith('proto:h2') || lower.startsWith('proto:h3')) {
    const ev = probe.evidence.h2h3 as
      { status?: string; reason?: string } | undefined;
    if (ev === undefined || ev.status === 'SKIP') {
      return (
        ev?.reason ??
        rimT(
          locale,
          'H2/H3 探针未执行或已跳过',
          'H2/H3 probe did not run (skipped)',
        )
      );
    }
  }
  if (lower === 'proto:ttfb' && config.http?.maxTtfbMs === undefined) {
    return rimT(
      locale,
      '未配置 http.maxTtfbMs 阈值, TTFB 门禁未启用',
      'http.maxTtfbMs threshold not configured; TTFB check skipped',
    );
  }
  if (
    lower === 'proto:encoding-required' &&
    config.http?.requireEncoding === undefined
  ) {
    return rimT(
      locale,
      '未配置 http.requireEncoding, 强制压缩编码检查未启用',
      'http.requireEncoding not configured; encoding check skipped',
    );
  }
  if (
    lower === 'proto:html-br-budget' &&
    config.budgets?.htmlBrBytes === undefined
  ) {
    return rimT(
      locale,
      '未配置 budgets.htmlBrBytes 预算阈值',
      'budgets.htmlBrBytes budget not configured',
    );
  }
  if (
    lower === 'proto:critical-br-budget' &&
    config.budgets?.totalCriticalBrBytes === undefined
  ) {
    return rimT(
      locale,
      '未配置 budgets.totalCriticalBrBytes 预算阈值',
      'budgets.totalCriticalBrBytes budget not configured',
    );
  }
  if (lower.startsWith('proto:route:')) {
    const routePath = ruleId.slice('proto:route:'.length);
    const routeLower = routePath.toLowerCase();
    const configured =
      config.http?.routes?.some(
        (r) => r.path === routePath || r.path.toLowerCase() === routeLower,
      ) === true;
    if (!configured) {
      return rimT(
        locale,
        `路由 ${routePath} 未在 http.routes 中配置`,
        `Route ${routePath} is not configured in http.routes`,
      );
    }
  }
  if (lower === 'proto:etag-304') {
    const reval = probe.evidence.revalidation304 as
      { tested?: boolean } | undefined;
    if (reval?.tested !== true) {
      return rimT(
        locale,
        '响应缺少 ETag, 未执行 304 条件验证 (已跳过)',
        'Response missing ETag; 304 revalidation did not run (skipped)',
      );
    }
  }
  return null;
}

function getSecSkipReason(ctx: SkipCheckContext): string | null {
  const { lower, probe, targetUrl, config, locale } = ctx;
  const isHttps = targetUrl.toLowerCase().startsWith('https://');
  if ((lower === 'sec:hsts' || lower === 'sec:hsts-short') && !isHttps) {
    return rimT(
      locale,
      '非 HTTPS 目标, HSTS 检查不适用 (已跳过)',
      'Non-HTTPS target; HSTS check not applicable (skipped)',
    );
  }
  if (lower.startsWith('sec:tls')) {
    const tlsEv = probe.evidence.tls as
      { status?: string; reason?: string } | undefined;
    if (tlsEv === undefined || tlsEv.status === 'SKIP') {
      return (
        tlsEv?.reason ??
        rimT(
          locale,
          'TLS 检查未执行或已跳过',
          'TLS check did not run (skipped)',
        )
      );
    }
  }
  if (lower.startsWith('sec:testssl')) {
    const tsEv = probe.evidence.testssl as
      { status?: string; reason?: string } | undefined;
    if (tsEv === undefined || tsEv.status === 'SKIP') {
      return (
        tsEv?.reason ??
        rimT(
          locale,
          'testssl.sh 未执行或已跳过',
          'testssl.sh did not run (skipped)',
        )
      );
    }
  }
  if (lower.startsWith('sec:header:')) {
    const hdr = lower.slice('sec:header:'.length);
    const configured =
      config.sec?.requireHeaders?.some((h) => h.toLowerCase() === hdr) ===
        true ||
      config.http?.requireSecurityHeaders?.some(
        (h) => h.toLowerCase() === hdr,
      ) === true;
    if (!configured) {
      return rimT(
        locale,
        `响应头 ${hdr} 未在 requireHeaders 中配置`,
        `Header ${hdr} is not configured in requireHeaders`,
      );
    }
  }
  return null;
}

function getPerfAndQualitySkipReason(ctx: SkipCheckContext): string | null {
  const { ruleId, lower, probe, thresholds, deviceThresholds, locale } = ctx;
  const dev = extractDeviceFromRuleId(ruleId);
  const effTh =
    dev !== null ? (deviceThresholds?.[dev] ?? thresholds) : thresholds;
  if (
    lower.endsWith(':tbt') &&
    (lower.startsWith('perf:') || lower.startsWith('lighthouse:')) &&
    effTh.maxTbtMs === undefined
  ) {
    return rimT(
      locale,
      '未配置 maxTbtMs 阈值',
      'maxTbtMs threshold not configured',
    );
  }
  if (
    lower.endsWith(':cls') &&
    (lower.startsWith('perf:') || lower.startsWith('lighthouse:')) &&
    effTh.maxCls === undefined
  ) {
    return rimT(
      locale,
      '未配置 maxCls 阈值',
      'maxCls threshold not configured',
    );
  }
  if (lower === 'quality:smoke' || lower === 'smoke') {
    const smokeMode = probe.evidence.smokeMode;
    if (smokeMode === 'disabled' || smokeMode === undefined) {
      return rimT(
        locale,
        '运行时冒烟未启用 (已跳过)',
        'Runtime smoke is disabled (skipped)',
      );
    }
  }
  if (
    lower === 'quality:axe' ||
    (probe.id === 'quality' && KEBAB_AUDIT_RE.test(lower))
  ) {
    const axeEv = probe.evidence.axe as
      { status?: string; reason?: string } | undefined;
    if (axeEv === undefined || axeEv.status === 'SKIP') {
      return (
        axeEv?.reason ??
        rimT(
          locale,
          'axe-core 无障碍审计未执行或已跳过',
          'axe-core accessibility audit did not run (skipped)',
        )
      );
    }
  }
  if (lower === 'quality:lychee') {
    const adapters = probe.evidence.adapters as
      | Record<string, { status?: string; reason?: string } | undefined>
      | undefined;
    const lychee = adapters?.lychee;
    if (lychee === undefined || lychee.status === 'SKIP') {
      return (
        lychee?.reason ??
        rimT(
          locale,
          'lychee 外部链接检查未执行或已跳过',
          'lychee external link check did not run (skipped)',
        )
      );
    }
  }
  if (
    lower === 'quality:external-dead-links' ||
    lower === 'quality:external-links'
  ) {
    if (Number(probe.metrics.checkedExternalLinks ?? 0) === 0) {
      return rimT(
        locale,
        '未检测到可测跨源外链',
        'No external links checked on page',
      );
    }
  }
  return null;
}

function getRuleInapplicableSkipReason(ctx: SkipCheckContext): string | null {
  return (
    getProtoSkipReason(ctx) ??
    getSecSkipReason(ctx) ??
    getPerfAndQualitySkipReason(ctx)
  );
}

function isFatalProbeFinding(f: ProbeFinding): boolean {
  return (
    f.id.endsWith(':unreachable') ||
    f.id.endsWith(':runtime') ||
    f.id === 'load:requires-allow-load'
  );
}

function appendPerfSubAuditMatches(options: {
  readonly lhSummaries: readonly LighthousePresetSummary[];
  readonly rules: readonly string[];
  readonly locale: RimLocale;
  readonly matched: ProbeFinding[];
}): void {
  const { lhSummaries, rules, locale, matched } = options;
  for (const rawRule of rules) {
    if (rawRule.includes('*')) continue;
    const lower = rawRule.toLowerCase();
    if (!KEBAB_AUDIT_RE.test(lower)) continue;
    for (const s of lhSummaries) {
      if (s.runtimeError !== undefined) continue;
      const hit = s.findings.find((lf) => lf.id.toLowerCase() === lower);
      if (hit !== undefined && hit.waived !== true) {
        matched.push({
          id: hit.id,
          probe: 'perf',
          status: 'FAIL',
          title: `${s.preset} ${hit.id}: ${hit.title}${hit.displayValue !== '' ? ` (${hit.displayValue})` : ''}`,
          device: s.preset,
          route: s.route,
        });
      } else if (
        hit === undefined &&
        s.passedAuditIds?.some((aid) => aid.toLowerCase() === lower) === true
      ) {
        matched.push({
          id: rawRule,
          probe: 'perf',
          status: 'PASS',
          title: rimT(
            locale,
            `${s.preset} 靶向审计规则 ${rawRule} 通过 (无扣分项)`,
            `${s.preset} targeted audit rule ${rawRule} passed (no deduction)`,
          ),
          device: s.preset,
          route: s.route,
        });
      }
    }
  }
}

/** 按 `--rule` 过滤各探针 findings 并对已验证零违规的已知规则合成确定性 `PASS` (严防假绿) */
export function filterProbeResultsByRules(input: {
  readonly probes: readonly ProbeResult[];
  readonly lhSummaries: readonly LighthousePresetSummary[];
  readonly rules: readonly string[];
  readonly targetUrl: string;
  readonly config: RimConfig;
  readonly thresholds: LighthouseThresholds;
  readonly deviceThresholds?: Readonly<
    Record<DeviceMode, LighthouseThresholds>
  >;
  readonly locale: RimLocale;
}): ProbeResult[] {
  const {
    probes,
    lhSummaries,
    rules,
    targetUrl,
    config,
    thresholds,
    deviceThresholds,
    locale,
  } = input;

  return probes.map((probe) => {
    const matched = probe.findings.filter(
      (f) => matchesAnyRule(f.id, rules) || isFatalProbeFinding(f),
    );
    const hasFatal = matched.some(
      (f) =>
        isFatalProbeFinding(f) && (f.status === 'FAIL' || f.status === 'SKIP'),
    );

    if (probe.id === 'perf' && !hasFatal) {
      appendPerfSubAuditMatches({ lhSummaries, rules, locale, matched });
    }

    if (probe.status !== 'SKIP' && !hasFatal) {
      for (const rawRule of rules) {
        if (rawRule.includes('*')) continue;
        const inferred = inferProbeFromRuleId(rawRule);
        if (inferred !== null && inferred !== probe.id) continue;
        if (inferred === null && probe.id !== 'quality') continue;
        if (!isKnownRuleForProbe(rawRule, probe.id)) continue;
        if (matched.some((f) => matchesRulePattern(f.id, rawRule))) continue;

        const skipReason = getRuleInapplicableSkipReason({
          ruleId: rawRule,
          lower: rawRule.toLowerCase(),
          probe,
          targetUrl,
          config,
          thresholds,
          deviceThresholds,
          locale,
        });
        if (skipReason !== null) {
          matched.push({
            id: rawRule,
            probe: probe.id,
            status: 'SKIP',
            title: skipReason,
          });
          continue;
        }
        if (inferred === null && probe.id === 'quality') {
          const axeEv = probe.evidence.axe as
            { passedRuleIds?: readonly string[] } | undefined;
          const verifiedByAxe =
            Array.isArray(axeEv?.passedRuleIds) &&
            axeEv.passedRuleIds.some(
              (id) => id.toLowerCase() === rawRule.toLowerCase(),
            );
          if (!verifiedByAxe) continue;
        }
        matched.push({
          id: rawRule,
          probe: probe.id,
          status: 'PASS',
          title: rimT(
            locale,
            `靶向规则 ${rawRule} 复测通过 (零违规)`,
            `Targeted rule ${rawRule} passed (0 violations)`,
          ),
        });
      }
    }

    const nextStatus =
      probe.status === 'SKIP' && matched.length === 0
        ? 'SKIP'
        : aggregateProbeStatus(matched, 'PASS');
    return { ...probe, status: nextStatus, findings: matched };
  });
}

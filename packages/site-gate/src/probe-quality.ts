/**
 * `quality` 运行时冒烟、死链/重定向链/页内锚点扫描与可选 `lychee` / `axe` 统一探针 (`probe-quality.ts`)。
 */
import { SiteGateError, isSiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import {
  type LinkCheckRecord,
  runExternalJsonTool,
  scanAndVerifyHtmlLinks,
} from './probe-quality-links.ts';
import { resolveAbsoluteFromPath } from './runtime.ts';
import { decompressBodySafe, ssrfHttpRequest } from './security.ts';
import { runSmokeGate } from './smoke-gate.ts';
import type {
  ProbeFinding,
  ProbeResult,
  QualityProbeConfig,
  SmokeGateConfig,
  SmokeGateResult,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus, applyWaiversToFindings } from './waivers.ts';

export { type LinkCheckRecord };

export interface QualityProbeOutput {
  readonly probe: ProbeResult;
  readonly smoke: SmokeGateResult;
}

async function runAxeAdapter(options: {
  readonly axeBin: string;
  readonly targetUrl: string;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { axeBin, targetUrl, timeoutMs, locale, signal, findings } = options;
  const res = await runExternalJsonTool({
    binPath: axeBin,
    args: [targetUrl, '--stdout'],
    timeoutMs: Math.min(timeoutMs, 30_000),
    locale,
    signal,
  });
  if (signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '质量探针已取消', 'Quality probe cancelled'),
    );
  }
  try {
    const parsed = JSON.parse(res.stdout) as Array<{
      violations?: Array<{ id?: string; impact?: string; help?: string }>;
    }>;
    const violations = parsed?.[0]?.violations ?? [];
    let hasSevere = false;
    for (const v of violations) {
      const ruleId = String(v.id ?? 'axe-violation');
      const severe = v.impact === 'critical' || v.impact === 'serious';
      if (severe) hasSevere = true;
      findings.push({
        id: ruleId,
        probe: 'quality',
        status: severe ? 'FAIL' : 'WARN',
        title: `axe [${v.impact ?? 'issue'}] ${ruleId}: ${sanitizeLine(String(v.help ?? ''))}`,
      });
    }
    let axeStatus: 'PASS' | 'WARN' | 'FAIL' = 'PASS';
    if (hasSevere) axeStatus = 'FAIL';
    else if (violations.length > 0) axeStatus = 'WARN';
    return {
      status: axeStatus,
      binPath: axeBin,
      violationCount: violations.length,
    };
  } catch {
    return {
      status: 'SKIP',
      binPath: axeBin,
      reason: sgT(
        locale,
        'axe 输出不可解析已跳过',
        'axe output was not valid JSON; skipped',
      ),
    };
  }
}

async function runLycheeAdapter(options: {
  readonly lycheeBin: string;
  readonly targetUrl: string;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { lycheeBin, targetUrl, timeoutMs, locale, signal, findings } = options;
  const res = await runExternalJsonTool({
    binPath: lycheeBin,
    args: ['--format', 'json', '--no-progress', targetUrl],
    timeoutMs: Math.min(timeoutMs, 25_000),
    locale,
    signal,
  });
  if (signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '质量探针已取消', 'Quality probe cancelled'),
    );
  }
  let failCount: number | undefined;
  try {
    const parsed = JSON.parse(res.stdout) as {
      errors?: number;
      fail_count?: number;
    };
    if (typeof parsed.errors === 'number') failCount = parsed.errors;
    else if (typeof parsed.fail_count === 'number') {
      failCount = parsed.fail_count;
    }
  } catch {
    // 非 JSON 输出回退退出码判定
  }
  const ok = res.ok && (failCount === undefined || failCount === 0);
  if (!ok) {
    findings.push({
      id: 'quality:lychee',
      probe: 'quality',
      status: 'WARN',
      title: sgT(
        locale,
        `lychee 外部链接检查检出异常 (${failCount !== undefined ? `${failCount} 项失败, ` : ''}exit=${String(res.code)})`,
        `lychee link checker reported issues (${failCount !== undefined ? `${failCount} failed, ` : ''}exit=${String(res.code)})`,
      ),
    });
  }
  return {
    status: ok ? 'PASS' : 'WARN',
    binPath: lycheeBin,
    exitCode: res.code,
    ...(failCount !== undefined ? { failCount } : {}),
  };
}

async function runOptionalQualityAdapters(options: {
  readonly targetUrl: string;
  readonly runLychee: boolean;
  readonly runAxe: boolean;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { targetUrl, locale, signal, findings } = options;
  const adaptersEvidence: Record<string, unknown> = {};
  const resolver =
    options.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));

  if (options.runLychee) {
    const lycheeBin = resolver(['lychee']);
    adaptersEvidence.lychee =
      lycheeBin === null
        ? {
            status: 'SKIP',
            reason: sgT(
              locale,
              '未安装 lychee, 已由内置零外依链接扫描兜底',
              'lychee not installed; covered by built-in link scanner',
            ),
          }
        : await runLycheeAdapter({
            lycheeBin,
            targetUrl,
            timeoutMs: options.timeoutMs,
            locale,
            signal,
            findings,
          });
  }

  if (options.runAxe) {
    const axeBin = resolver(['axe']);
    adaptersEvidence.axe =
      axeBin === null
        ? {
            status: 'SKIP',
            reason: sgT(
              locale,
              '未安装 @axe-core/cli (axe), 可通过 Lighthouse 内置 axe 审计或安装 axe 扩展',
              '@axe-core/cli (axe) not installed; skipped gracefully',
            ),
          }
        : await runAxeAdapter({
            axeBin,
            targetUrl,
            timeoutMs: options.timeoutMs,
            locale,
            signal,
            findings,
          });
  }

  return adaptersEvidence;
}

/** 运行统一 `quality` 探针 (内置 CDP 冒烟 + 内置死链/重定向链/页内锚点 + 可选 lychee / axe) */
export async function runQualityProbe(options: {
  readonly targetUrl: string;
  readonly allowLoopback: boolean;
  readonly html?: string;
  readonly linkHeaders?: readonly string[];
  readonly chromePath: string | null;
  readonly smokeConfig?: SmokeGateConfig;
  readonly qualityConfig?: QualityProbeConfig;
  readonly runSmoke?: boolean;
  readonly runOptionalAdapters?: boolean;
  readonly waivers?: readonly WaiverRule[];
  readonly cwd: string;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly runSmokeFn?: (input: {
    targetUrl: string;
    chromePath: string;
    config: SmokeGateConfig;
    cwd?: string;
    timeoutMs: number;
    locale: SiteGateLocale;
    signal?: AbortSignal;
  }) => Promise<SmokeGateResult>;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
}): Promise<QualityProbeOutput> {
  const startedAt = performance.now();
  const { targetUrl, allowLoopback, locale, signal, fetchFn } = options;
  const qCfg = options.qualityConfig ?? {};
  const smokeCfg = qCfg.smoke ?? options.smokeConfig ?? {};
  const findings: ProbeFinding[] = [];

  let smokeResult: SmokeGateResult = {
    status: 'disabled',
    mode: 'disabled',
    pageExceptions: [],
    consoleErrors: [],
    failedRequests: [],
    steps: [],
    elapsedMs: 0,
  };
  const shouldRunSmoke =
    options.runSmoke !== false &&
    smokeCfg.enabled !== false &&
    ((smokeCfg.argv?.length ?? 0) > 0 ||
      (options.chromePath !== null && options.chromePath !== ''));

  if (shouldRunSmoke) {
    const runner = options.runSmokeFn ?? runSmokeGate;
    smokeResult = await runner({
      targetUrl,
      chromePath: options.chromePath ?? '',
      config: smokeCfg,
      cwd: options.cwd,
      timeoutMs: options.timeoutMs,
      locale,
      signal,
    });
    if (smokeResult.status === 'fail') {
      findings.push({
        id: 'quality:smoke',
        probe: 'quality',
        status: 'FAIL',
        title:
          smokeResult.reason ??
          sgT(locale, 'CDP 运行时冒烟未通过', 'CDP runtime smoke failed'),
      });
    } else if (smokeResult.status === 'pass') {
      findings.push({
        id: 'quality:smoke',
        probe: 'quality',
        status: 'PASS',
        title: sgT(
          locale,
          `运行时冒烟通过 (${smokeResult.steps.length} 步, 0 异常, 0 控制台错误)`,
          `Runtime smoke passed (${smokeResult.steps.length} steps, 0 exceptions, 0 console errors)`,
        ),
      });
    }
  } else if (
    options.runSmoke !== false &&
    smokeCfg.enabled !== false &&
    (options.chromePath === null || options.chromePath === '')
  ) {
    smokeResult = {
      status: 'skip',
      mode: 'cdp',
      pageExceptions: [],
      consoleErrors: [],
      failedRequests: [],
      steps: [],
      elapsedMs: 0,
      reason: sgT(
        locale,
        '未检测到本机 Chrome, 跳过 CDP 运行时冒烟',
        'Chrome not detected; skipping CDP runtime smoke',
      ),
    };
  }

  let html = options.html ?? '';
  let linkHeaders = options.linkHeaders ?? [];
  if (
    html === '' &&
    (qCfg.checkLinks !== false || qCfg.checkAnchors !== false)
  ) {
    try {
      const resp = await ssrfHttpRequest({
        url: targetUrl,
        headers: {
          'Accept-Encoding': 'br, gzip, identity',
          Accept: 'text/html,application/xhtml+xml,*/*;q=0.8',
        },
        allowLoopback,
        timeoutMs: Math.min(options.timeoutMs, 10_000),
        locale,
        signal,
        fetchFn,
      });
      html = decompressBodySafe(resp.rawBody, resp.contentEncoding).toString(
        'utf8',
      );
      linkHeaders = resp.linkHeaders;
    } catch (error) {
      if (
        isSiteGateError(error) &&
        (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
      ) {
        throw error;
      }
      // 忽略网络回退获取失败
    }
  }

  const { linkChecks, brokenAnchors } = await scanAndVerifyHtmlLinks({
    html,
    targetUrl,
    linkHeaders,
    allowLoopback,
    qualityConfig: qCfg,
    timeoutMs: options.timeoutMs,
    locale,
    signal,
    fetchFn,
    findings,
  });

  const adaptersEvidence = await runOptionalQualityAdapters({
    targetUrl,
    runLychee: options.runOptionalAdapters === true || qCfg.runLychee === true,
    runAxe: options.runOptionalAdapters === true || qCfg.runAxe === true,
    timeoutMs: options.timeoutMs,
    locale,
    signal,
    resolveAdapterBin: options.resolveAdapterBin,
    findings,
  });

  const finalFindings = applyWaiversToFindings(findings, options.waivers);
  return {
    probe: {
      id: 'quality',
      status: aggregateProbeStatus(finalFindings, 'PASS'),
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      metrics: {
        smokeStatus: smokeResult.status,
        smokeSteps: smokeResult.steps.length,
        checkedLinks: linkChecks.length,
        deadLinks: linkChecks.filter((l) => !l.ok).length,
        brokenAnchors: brokenAnchors.length,
      },
      findings: finalFindings,
      evidence: {
        smokeMode: smokeResult.mode,
        linkChecks,
        brokenAnchors,
        adapters: adaptersEvidence,
      },
    },
    smoke: smokeResult,
  };
}

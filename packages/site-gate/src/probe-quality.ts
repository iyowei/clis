/**
 * `quality` 运行时冒烟、死链/重定向链/页内锚点扫描与可选 `lychee` / `axe` 统一探针 (`probe-quality.ts`)。
 */
import { type SiteGateLocale, sgT } from './locale.ts';
import {
  type LinkCheckRecord,
  runOptionalQualityAdapters,
  scanAndVerifyHtmlLinks,
} from './probe-quality-links.ts';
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
    } catch {
      // 忽略回退获取失败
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

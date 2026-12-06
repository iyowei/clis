/**
 * `quality` 统一质量探针 (`probe-quality.ts`):
 * - 内置零外依 Chrome CDP 运行时冒烟 & 声明式 `smoke.steps[]` E2E;
 * - 内置零外依同源死链、跨页与页内 `#anchor`、重定向链与跨源外链 (SSRF 钉选) 扫描;
 * - 随包内置 `axe-core@4.14.1` 零额外安装可编程无障碍审计 (复用 smoke CDP 会话 ~85ms);
 * - 保留可选外部 `lychee` / `axe` CLI 显式覆盖入口。
 */
import { isRimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import { runOptionalExternalQualityAdapters } from './probe-quality-adapters.ts';
import {
  appendBuiltinAxeFindings,
  runAxeOnCdpClient,
  runBuiltinAxeAudit,
} from './probe-quality-axe.ts';
import {
  type LinkCheckRecord,
  scanAndVerifyHtmlLinks,
} from './probe-quality-links.ts';
import { resolveAbsoluteFromPath } from './runtime.ts';
import { decompressBodySafe, ssrfHttpRequest } from './security.ts';
import { runSmokeGate } from './smoke-gate.ts';
import type {
  BuiltinAxeAuditResult,
  ChromeSession,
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

async function runSmokeAndBuiltinAxe(options: {
  readonly targetUrl: string;
  readonly chromePath: string | null;
  readonly smokeCfg: SmokeGateConfig;
  readonly qCfg: QualityProbeConfig;
  readonly runSmoke?: boolean;
  readonly wantBuiltinAxe: boolean;
  readonly cwd: string;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly launchChromeFn?: (input: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: RimLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly runSmokeFn?: (input: {
    targetUrl: string;
    chromePath: string;
    config: SmokeGateConfig;
    cwd?: string;
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<SmokeGateResult>;
  readonly axeRunner?: (input: {
    targetUrl: string;
    axeTags?: readonly string[];
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<BuiltinAxeAuditResult>;
  readonly findings: ProbeFinding[];
}): Promise<{
  smokeResult: SmokeGateResult;
  builtinAxeResult?: BuiltinAxeAuditResult;
}> {
  const { targetUrl, smokeCfg, qCfg, locale, signal, findings } = options;
  let smokeResult: SmokeGateResult = {
    status: 'disabled',
    mode: 'disabled',
    pageExceptions: [],
    consoleErrors: [],
    failedRequests: [],
    steps: [],
    elapsedMs: 0,
  };
  const hasExternalSmokeCmd = (smokeCfg.argv?.length ?? 0) > 0;
  const shouldRunSmoke =
    options.runSmoke !== false &&
    smokeCfg.enabled !== false &&
    (hasExternalSmokeCmd ||
      (options.chromePath !== null && options.chromePath !== ''));

  const reuseSmokeSessionForAxe =
    shouldRunSmoke &&
    options.wantBuiltinAxe &&
    !hasExternalSmokeCmd &&
    options.runSmokeFn === undefined &&
    options.axeRunner === undefined &&
    options.launchChromeFn === undefined;

  let builtinAxeResult: BuiltinAxeAuditResult | undefined;

  if (shouldRunSmoke) {
    if (options.runSmokeFn !== undefined) {
      smokeResult = await options.runSmokeFn({
        targetUrl,
        chromePath: options.chromePath ?? '',
        config: smokeCfg,
        cwd: options.cwd,
        timeoutMs: options.timeoutMs,
        locale,
        signal,
      });
    } else {
      smokeResult = await runSmokeGate({
        targetUrl,
        chromePath: options.chromePath ?? '',
        config: smokeCfg,
        cwd: options.cwd,
        timeoutMs: options.timeoutMs,
        locale,
        signal,
        ...(reuseSmokeSessionForAxe
          ? {
              afterSmokeHook: async (cdp) => {
                try {
                  builtinAxeResult = await runAxeOnCdpClient({
                    cdp,
                    cwd: options.cwd,
                    axeTags: qCfg.axeTags,
                    timeoutMs: options.timeoutMs,
                    locale,
                    signal,
                  });
                } catch (error) {
                  if (isRimError(error) && error.code === 'CANCELLED') {
                    throw error;
                  }
                  builtinAxeResult = {
                    status: 'SKIP',
                    engine: 'bundled-axe-core',
                    violationCount: 0,
                    incompleteCount: 0,
                    passCount: 0,
                    violations: [],
                    durationMs: 0,
                    reason: sanitizeLine(
                      error instanceof Error ? error.message : String(error),
                    ),
                  };
                }
              },
            }
          : {}),
      });
    }

    if (smokeResult.status === 'fail') {
      findings.push({
        id: 'quality:smoke',
        probe: 'quality',
        status: 'FAIL',
        title:
          smokeResult.reason ??
          rimT(locale, 'CDP 运行时冒烟未通过', 'CDP runtime smoke failed'),
      });
    } else if (smokeResult.status === 'pass') {
      findings.push({
        id: 'quality:smoke',
        probe: 'quality',
        status: 'PASS',
        title: rimT(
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
    const skipReason = rimT(
      locale,
      '未检测到本机 Chrome, 跳过 CDP 运行时冒烟',
      'Chrome not detected; skipping CDP runtime smoke',
    );
    smokeResult = {
      status: 'skip',
      mode: 'cdp',
      pageExceptions: [],
      consoleErrors: [],
      failedRequests: [],
      steps: [],
      elapsedMs: 0,
      reason: skipReason,
    };
    findings.push({
      id: 'quality:smoke',
      probe: 'quality',
      status: 'SKIP',
      title: skipReason,
    });
  }

  if (options.wantBuiltinAxe && builtinAxeResult === undefined) {
    builtinAxeResult = await runBuiltinAxeAudit({
      targetUrl,
      chromePath: options.chromePath,
      cwd: options.cwd,
      axeTags: qCfg.axeTags,
      timeoutMs: options.timeoutMs,
      locale,
      signal,
      launchChromeFn: options.launchChromeFn,
      axeRunner: options.axeRunner,
    });
  }
  if (builtinAxeResult !== undefined) {
    appendBuiltinAxeFindings(builtinAxeResult, locale, findings);
  }
  return { smokeResult, builtinAxeResult };
}

/** 运行统一 `quality` 探针 (内置 CDP 冒烟 + 死链/外链/锚点 + 随包 `axe-core` + 可选外部覆盖) */
export async function runQualityProbe(options: {
  readonly targetUrl: string;
  readonly allowLoopback: boolean;
  readonly html?: string;
  readonly linkHeaders?: readonly string[];
  readonly chromePath: string | null;
  readonly smokeConfig?: SmokeGateConfig;
  readonly qualityConfig?: QualityProbeConfig;
  readonly runSmoke?: boolean;
  readonly checkExternalLinks?: boolean;
  readonly checkAxe?: boolean;
  readonly runOptionalAdapters?: boolean;
  readonly waivers?: readonly WaiverRule[];
  readonly cwd: string;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly launchChromeFn?: (input: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: RimLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly runSmokeFn?: (input: {
    targetUrl: string;
    chromePath: string;
    config: SmokeGateConfig;
    cwd?: string;
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<SmokeGateResult>;
  readonly axeRunner?: (input: {
    targetUrl: string;
    axeTags?: readonly string[];
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<BuiltinAxeAuditResult>;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
}): Promise<QualityProbeOutput> {
  const startedAt = performance.now();
  const { targetUrl, allowLoopback, locale, signal, fetchFn } = options;
  const qCfg = options.qualityConfig ?? {};
  const smokeCfg = qCfg.smoke ?? options.smokeConfig ?? {};
  const findings: ProbeFinding[] = [];

  const wantExternalAxeCli =
    qCfg.runAxe === true ||
    (qCfg.checkAxe === false && options.runOptionalAdapters === true);
  const adapterResolver =
    options.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));
  const resolvedAxeBin = wantExternalAxeCli ? adapterResolver(['axe']) : null;
  // 显式开启外部 axe CLI 且本机已安装时优先走外部覆盖, 避免重复跑两遍 axe; 仅在外部缺失或同时显式 checkAxe: true 时回退/并行随包引擎
  const wantBuiltinAxe =
    qCfg.checkAxe !== false &&
    (qCfg.checkAxe === true ||
      (resolvedAxeBin === null && options.checkAxe === true));

  const { smokeResult, builtinAxeResult } = await runSmokeAndBuiltinAxe({
    targetUrl,
    chromePath: options.chromePath,
    smokeCfg,
    qCfg,
    runSmoke: options.runSmoke,
    wantBuiltinAxe,
    cwd: options.cwd,
    timeoutMs: options.timeoutMs,
    locale,
    signal,
    launchChromeFn: options.launchChromeFn,
    runSmokeFn: options.runSmokeFn,
    axeRunner: options.axeRunner,
    findings,
  });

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
        isRimError(error) &&
        (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
      ) {
        throw error;
      }
      // 忽略网络回退获取失败
    }
  }

  const { linkChecks, externalLinkChecks, brokenAnchors } =
    await scanAndVerifyHtmlLinks({
      html,
      targetUrl,
      linkHeaders,
      allowLoopback,
      qualityConfig: qCfg,
      checkExternalLinks: options.checkExternalLinks,
      timeoutMs: options.timeoutMs,
      locale,
      signal,
      fetchFn,
      findings,
    });

  const adaptersEvidence = await runOptionalExternalQualityAdapters({
    targetUrl,
    runLychee: qCfg.runLychee === true || options.runOptionalAdapters === true,
    runExternalAxeCli: wantExternalAxeCli,
    ...(wantExternalAxeCli ? { resolvedAxeBin } : {}),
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
        checkedExternalLinks: externalLinkChecks.length,
        deadExternalLinks: externalLinkChecks.filter((l) => !l.ok).length,
        brokenAnchors: brokenAnchors.length,
        ...(builtinAxeResult !== undefined && builtinAxeResult.status !== 'SKIP'
          ? {
              axeViolations: builtinAxeResult.violationCount,
              axeIncomplete: builtinAxeResult.incompleteCount,
              axePasses: builtinAxeResult.passCount,
              axeVersion: builtinAxeResult.axeVersion ?? null,
            }
          : {}),
      },
      findings: finalFindings,
      evidence: {
        smokeMode: smokeResult.mode,
        linkChecks,
        ...(externalLinkChecks.length > 0 ? { externalLinkChecks } : {}),
        brokenAnchors,
        ...(builtinAxeResult !== undefined ? { axe: builtinAxeResult } : {}),
        adapters: adaptersEvidence,
      },
    },
    smoke: smokeResult,
  };
}

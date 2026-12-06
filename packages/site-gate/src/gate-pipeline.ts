/**
 * `@iyowei/site-gate` 五大探针并发执行管线与基线/HTML 收口辅助模块 (`gate-pipeline.ts`)。
 */
import { resolve } from 'node:path';

import {
  computeBaselineDiff,
  extractBaselineEntry,
  loadBaselineHistory,
  saveBaselineEntry,
} from './baseline.ts';
import { SiteGateError } from './errors.ts';
import { renderHtmlReport } from './html-report.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import { runLoadProbe } from './probe-load.ts';
import { runPerfProbe } from './probe-perf.ts';
import { type ProtoProbeOutput, runProtoProbe } from './probe-proto.ts';
import { runQualityProbe } from './probe-quality.ts';
import { runSecProbe } from './probe-sec.ts';
import { writeTextFile } from './runtime.ts';
import { decompressBodySafe, ssrfHttpRequest } from './security.ts';
import type {
  AuditPreset,
  DeviceMode,
  HttpGateResult,
  LighthousePresetSummary,
  LighthouseThresholds,
  ProbeId,
  ProbeResult,
  RunSiteGateOptions,
  RunningTarget,
  SiteGateConfig,
  SiteGateDeps,
  SiteGateReport,
  SmokeGateResult,
} from './types.ts';

export function checkAborted(
  signal: AbortSignal | undefined,
  locale: SiteGateLocale,
): void {
  if (signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '门禁执行已取消', 'Site gate execution cancelled'),
    );
  }
}

export interface ProbePipelineOutput {
  readonly probeResults: ProbeResult[];
  readonly httpResult: HttpGateResult;
  readonly lhStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled';
  readonly lhReason?: string;
  readonly lhSummaries: readonly LighthousePresetSummary[];
  readonly smokeResult: SmokeGateResult;
}

function buildHttpGateResult(protoOut: ProtoProbeOutput): HttpGateResult {
  const routeFailed = protoOut.routeProbeResults.some((r) => !r.passed);
  const routeWarned = protoOut.routeProbeResults.some(
    (r) => r.missingWarnHeaders.length > 0,
  );
  let status: 'pass' | 'warn' | 'fail' = 'pass';
  if (routeFailed) status = 'fail';
  else if (routeWarned) status = 'warn';
  return {
    status,
    routes: protoOut.routeProbeResults,
    elapsedMs: protoOut.probe.durationMs,
    ...(protoOut.probe.reason !== undefined
      ? { reason: protoOut.probe.reason }
      : {}),
  };
}

async function runSecStage(input: {
  readonly targetUrl: string;
  readonly allowLoopback: boolean;
  readonly hasProtoOutput: boolean;
  readonly primaryHeaders: Readonly<Record<string, string>>;
  readonly primaryHtml: string;
  readonly primaryLinkHeaders: readonly string[];
  readonly preset: AuditPreset;
  readonly config: SiteGateConfig;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly options: RunSiteGateOptions;
  readonly deps: SiteGateDeps;
}): Promise<{
  probe: ProbeResult;
  primaryHeaders: Readonly<Record<string, string>>;
  primaryHtml: string;
  primaryLinkHeaders: readonly string[];
}> {
  const { locale, options, deps, config, timeoutMs } = input;
  checkAborted(options.signal, locale);
  options.onProgress?.({
    phase: 'sec',
    detail: sgT(
      locale,
      '执行安全响应头与 CSP3 探针',
      'Running security headers & CSP3 probe',
    ),
  });
  let { primaryHeaders, primaryHtml, primaryLinkHeaders } = input;
  if (!input.hasProtoOutput) {
    try {
      const res = await ssrfHttpRequest({
        url: input.targetUrl,
        headers: {
          'Accept-Encoding': 'br, gzip, identity',
          Accept: 'text/html,application/xhtml+xml,*/*;q=0.8',
        },
        allowLoopback: input.allowLoopback,
        timeoutMs: Math.min(timeoutMs, 15_000),
        locale,
        signal: options.signal,
        fetchFn: deps.fetchFn,
      });
      primaryHeaders = res.headers;
      primaryLinkHeaders = res.linkHeaders;
      primaryHtml = decompressBodySafe(
        res.rawBody,
        res.contentEncoding,
      ).toString('utf8');
    } catch {
      // 交由 sec 缺失头报错
    }
  }
  const probe = await runSecProbe({
    targetUrl: input.targetUrl,
    headers: primaryHeaders,
    httpConfig: config.http,
    secConfig: config.sec,
    waivers: config.waivers,
    runTestssl: input.preset === 'full',
    timeoutMs,
    locale,
    signal: options.signal,
    resolveAdapterBin: deps.resolveAdapterBin,
  });
  return { probe, primaryHeaders, primaryHtml, primaryLinkHeaders };
}

async function runLoadStage(input: {
  readonly targetUrl: string;
  readonly config: SiteGateConfig;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly options: RunSiteGateOptions;
  readonly deps: SiteGateDeps;
}): Promise<ProbeResult> {
  const { locale, options, deps, config, timeoutMs } = input;
  checkAborted(options.signal, locale);
  options.onProgress?.({
    phase: 'load',
    detail: sgT(
      locale,
      '执行受控短时并发压测探针',
      'Running bounded load probe',
    ),
  });
  return await runLoadProbe({
    targetUrl: input.targetUrl,
    allowLoad: options.allowLoad === true,
    loadConfig: config.load,
    waivers: config.waivers,
    timeoutMs,
    locale,
    signal: options.signal,
    fetchFn: deps.fetchFn,
    resolveAdapterBin: deps.resolveAdapterBin,
  });
}

/** 并发推进 `proto` + `perf` 并零冗余串行复用响应头执行 `sec` / `quality` / `load` */
export async function executeProbePipeline(input: {
  readonly target: RunningTarget;
  readonly preset: AuditPreset;
  readonly enabled: ReadonlySet<ProbeId>;
  readonly routes: readonly string[];
  readonly devices: readonly DeviceMode[];
  readonly projectRoot: string;
  readonly chromePath: string | null;
  readonly coldGpu: boolean;
  readonly cpuSlowdown: number | null;
  readonly outDir: string;
  readonly writeReports: boolean;
  readonly thresholds: LighthouseThresholds;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly config: SiteGateConfig;
  readonly options: RunSiteGateOptions;
  readonly deps: SiteGateDeps;
}): Promise<ProbePipelineOutput> {
  const { target, preset, enabled, config, options, deps, locale, timeoutMs } =
    input;
  const allowLoopback = target.isLocal;
  const probeResults: ProbeResult[] = [];
  let httpResult: HttpGateResult = {
    status: 'disabled',
    routes: [],
    elapsedMs: 0,
  };
  let lhStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled' = 'disabled';
  let lhReason: string | undefined;
  let lhSummaries: readonly LighthousePresetSummary[] = [];
  let smokeResult: SmokeGateResult = {
    status: 'disabled',
    mode: 'disabled',
    pageExceptions: [],
    consoleErrors: [],
    failedRequests: [],
    steps: [],
    elapsedMs: 0,
  };

  let protoOut: ProtoProbeOutput | null = null;
  let primaryHeaders: Readonly<Record<string, string>> = {};
  let primaryHtml = '';
  let primaryLinkHeaders: readonly string[] = [];

  const protoPromise = enabled.has('proto')
    ? (() => {
        options.onProgress?.({
          phase: 'proto',
          detail: sgT(
            locale,
            `执行协议与首包预算探针 (${target.url})`,
            `Running proto probe (${target.url})`,
          ),
        });
        const p = runProtoProbe({
          targetUrl: target.url,
          allowLoopback,
          httpConfig: config.http,
          protoConfig: config.proto,
          budgets: config.budgets,
          waivers: config.waivers,
          runH2H3: preset !== 'quick' && target.url.startsWith('https://'),
          chromePath: input.chromePath,
          timeoutMs: Math.min(timeoutMs, 20_000),
          locale,
          signal: options.signal,
          fetchFn: deps.fetchFn,
          launchChromeFn: deps.launchChromeFn,
        });
        p.catch(() => {});
        return p;
      })()
    : null;

  let protoConsumed = false;
  try {
    if (enabled.has('perf')) {
      const perfRoutes =
        options.url !== undefined &&
        options.paths === undefined &&
        options.path === undefined
          ? [new URL(target.url).pathname]
          : input.routes;
      const perfOut = await runPerfProbe({
        targetUrl: target.url,
        routes: perfRoutes,
        devices: input.devices,
        projectRoot: input.projectRoot,
        chromePath: input.chromePath!,
        coldGpu: input.coldGpu,
        cpuSlowdown: input.cpuSlowdown,
        outDir: input.outDir,
        writeReports: input.writeReports,
        thresholds: input.thresholds,
        waivers: config.waivers,
        timeoutMs,
        locale,
        signal: options.signal,
        onProgress: options.onProgress,
        launchChromeFn: deps.launchChromeFn,
        lighthouseRunner: deps.lighthouseRunner,
        perfAdapter: deps.perfAdapter,
      });
      lhStatus = perfOut.status;
      lhReason = perfOut.reason;
      lhSummaries = perfOut.summaries;
      probeResults.push(perfOut.probe);
    }

    if (protoPromise !== null) {
      protoConsumed = true;
      protoOut = await protoPromise;
      primaryHeaders = protoOut.primaryHeaders;
      primaryHtml = protoOut.primaryHtml;
      primaryLinkHeaders = protoOut.primaryLinkHeaders;
      probeResults.push(protoOut.probe);
      httpResult = buildHttpGateResult(protoOut);
    }
  } finally {
    if (protoPromise !== null && !protoConsumed) {
      await protoPromise.catch(() => {});
    }
  }

  if (enabled.has('sec')) {
    const secOut = await runSecStage({
      targetUrl: target.url,
      allowLoopback,
      hasProtoOutput: protoOut !== null,
      primaryHeaders,
      primaryHtml,
      primaryLinkHeaders,
      preset,
      config,
      timeoutMs,
      locale,
      options,
      deps,
    });
    primaryHeaders = secOut.primaryHeaders;
    primaryHtml = secOut.primaryHtml;
    primaryLinkHeaders = secOut.primaryLinkHeaders;
    probeResults.push(secOut.probe);
  }

  if (enabled.has('quality')) {
    checkAborted(options.signal, locale);
    options.onProgress?.({
      phase: 'quality',
      detail: sgT(
        locale,
        '执行质量探针 (CDP 冒烟 / 死链 / 锚点)',
        'Running quality probe (CDP smoke / links / anchors)',
      ),
    });
    const qOut = await runQualityProbe({
      targetUrl: target.url,
      allowLoopback,
      html: primaryHtml,
      linkHeaders: primaryLinkHeaders,
      chromePath: input.chromePath,
      smokeConfig: config.smoke,
      qualityConfig: config.quality,
      runSmoke: true,
      runOptionalAdapters: preset === 'full',
      waivers: config.waivers,
      cwd: input.projectRoot,
      timeoutMs,
      locale,
      signal: options.signal,
      fetchFn: deps.fetchFn,
      runSmokeFn: deps.runSmokeFn,
      resolveAdapterBin: deps.resolveAdapterBin,
    });
    smokeResult = qOut.smoke;
    probeResults.push(qOut.probe);
  }

  if (enabled.has('load')) {
    const loadProbe = await runLoadStage({
      targetUrl: target.url,
      config,
      timeoutMs,
      locale,
      options,
      deps,
    });
    probeResults.push(loadProbe);
  }

  return {
    probeResults,
    httpResult,
    lhStatus,
    ...(lhReason !== undefined ? { lhReason } : {}),
    lhSummaries,
    smokeResult,
  };
}

/** 处理基线历史水位线比对/存档以及自包含 HTML 摘要报告落盘 */
export async function finalizeBaselineAndHtml(input: {
  readonly baseReport: SiteGateReport;
  readonly targetUrl: string;
  readonly cwd: string;
  readonly locale: SiteGateLocale;
  readonly options: RunSiteGateOptions;
}): Promise<SiteGateReport> {
  const { baseReport, targetUrl, cwd, locale, options } = input;
  let baselineDiff = baseReport.baselineDiff;
  let baselineSavedPath: string | undefined;

  if (options.diffBaseline === true || options.saveBaseline === true) {
    options.onProgress?.({
      phase: 'baseline',
      detail: sgT(locale, '处理历史水位线基线', 'Processing baseline history'),
    });
    const entry = extractBaselineEntry(baseReport);
    if (options.diffBaseline === true) {
      const history = loadBaselineHistory(targetUrl, {
        cacheDir: options.baselineCacheDir,
        locale,
      });
      const prev = history.length > 0 ? history[history.length - 1]! : null;
      baselineDiff = computeBaselineDiff(prev, entry);
    }
    if (options.saveBaseline === true) {
      baselineSavedPath = saveBaselineEntry(entry, {
        cacheDir: options.baselineCacheDir,
        locale,
      });
    }
  }

  let reportWithMeta: SiteGateReport = {
    ...baseReport,
    ...(baselineSavedPath !== undefined ? { baselineSavedPath } : {}),
    ...(baselineDiff !== undefined ? { baselineDiff } : {}),
  };

  if (
    options.htmlReportPath !== undefined &&
    options.htmlReportPath.trim() !== ''
  ) {
    const rawHtmlPath = options.htmlReportPath;
    for (let i = 0; i < rawHtmlPath.length; i += 1) {
      const code = rawHtmlPath.charCodeAt(i);
      if (code === 0 || code === 10 || code === 13) {
        throw new SiteGateError(
          'INVALID_ARGUMENT',
          sgT(
            locale,
            'HTML 报告路径包含非法控制字符',
            'HTML report path contains forbidden control characters',
          ),
        );
      }
    }
    options.onProgress?.({
      phase: 'html',
      detail: sgT(
        locale,
        '生成自包含 HTML 摘要报告',
        'Writing HTML summary report',
      ),
    });
    const absHtml = resolve(cwd, rawHtmlPath.trim());
    const htmlContent = renderHtmlReport(reportWithMeta, locale);
    await writeTextFile(absHtml, htmlContent);
    reportWithMeta = { ...reportWithMeta, htmlReportPath: absHtml };
  }

  return reportWithMeta;
}

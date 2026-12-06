/**
 * `@iyowei/site-gate` 五大探针并发执行管线 (`gate-pipeline.ts`)。
 */
import { SiteGateError, isSiteGateError } from './errors.ts';
import { finalizeBaselineAndHtml } from './html-report.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { runLoadProbe } from './probe-load.ts';
import { runPerfProbe } from './probe-perf.ts';
import {
  type ProtoProbeOutput,
  attachH2H3ToProtoOutput,
  runProtoProbe,
} from './probe-proto.ts';
import { runQualityProbe } from './probe-quality.ts';
import { runSecProbe } from './probe-sec.ts';
import {
  decompressBodySafe,
  resolveAndPinHost,
  ssrfHttpRequest,
} from './security.ts';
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
  SmokeGateResult,
} from './types.ts';

export { finalizeBaselineAndHtml };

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

export interface ProbePipelineInput {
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

async function runProtoAndPerfStage(input: ProbePipelineInput): Promise<{
  protoOut: ProtoProbeOutput | null;
  perfProbe: ProbeResult | null;
  lhStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled';
  lhReason?: string;
  lhSummaries: readonly LighthousePresetSummary[];
}> {
  const { target, preset, enabled, config, options, deps, locale, timeoutMs } =
    input;
  const allowLoopback = target.isLocal;
  const wantH2H3 =
    config.proto?.checkH2H3 !== false &&
    ((preset !== 'quick' && target.url.toLowerCase().startsWith('https://')) ||
      config.proto?.checkH2H3 === true);
  // 同时跑 perf 与 H2/H3 时, 将 H2/H3 Chrome 延后至 perf 之后执行, 避免双无头浏览器争抢 CPU/GPU 污染长任务
  const deferH2H3 = wantH2H3 && enabled.has('perf');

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
          protoConfig: deferH2H3
            ? { ...config.proto, checkH2H3: false }
            : config.proto,
          budgets: config.budgets,
          waivers: config.waivers,
          runH2H3: wantH2H3 && !deferH2H3,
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
  let protoOut: ProtoProbeOutput | null = null;
  let perfProbe: ProbeResult | null = null;
  let lhStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled' = 'disabled';
  let lhReason: string | undefined;
  let lhSummaries: readonly LighthousePresetSummary[] = [];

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
      perfProbe = perfOut.probe;
    }

    if (protoPromise !== null) {
      protoConsumed = true;
      protoOut = await protoPromise;
      if (deferH2H3 && protoOut.probe.metrics.status !== 0) {
        options.onProgress?.({
          phase: 'proto',
          detail: sgT(
            locale,
            '执行 HTTP/2 vs HTTP/3 (QUIC) 路径 MTU 探针',
            'Running HTTP/2 vs HTTP/3 (QUIC) Path MTU probe',
          ),
        });
        protoOut = await attachH2H3ToProtoOutput({
          protoOut,
          targetUrl: target.url,
          chromePath: input.chromePath,
          timeoutMs: config.proto?.h2h3TimeoutMs ?? Math.min(timeoutMs, 15_000),
          waivers: config.waivers,
          locale,
          signal: options.signal,
          launchChromeFn: deps.launchChromeFn,
        });
      }
    }
  } finally {
    if (protoPromise !== null && !protoConsumed) {
      await protoPromise.catch(() => {});
    }
  }

  return { protoOut, perfProbe, lhStatus, lhReason, lhSummaries };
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
    } catch (error) {
      if (
        isSiteGateError(error) &&
        (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
      ) {
        throw error;
      }
      const errText = sanitizeLine(
        error instanceof Error ? error.message : String(error),
      );
      return {
        probe: {
          id: 'sec',
          status: 'FAIL',
          durationMs: 0,
          metrics: { reachable: false, failures: 1, warnings: 0 },
          findings: [
            {
              id: 'sec:unreachable',
              probe: 'sec',
              status: 'FAIL',
              title: sgT(locale, '目标不可达', 'Target unreachable'),
              detail: errText,
            },
          ],
          evidence: { targetUrl: input.targetUrl, error: errText },
          reason: errText,
        },
        primaryHeaders,
        primaryHtml,
        primaryLinkHeaders,
      };
    }
  }
  const wantTls =
    config.sec?.checkTls !== false &&
    (deps.tlsAuditFn !== undefined || deps.fetchFn === undefined) &&
    (input.preset === 'full' || config.sec?.checkTls === true);
  const probe = await runSecProbe({
    targetUrl: input.targetUrl,
    allowLoopback: input.allowLoopback,
    headers: primaryHeaders,
    httpConfig: config.http,
    secConfig: config.sec,
    waivers: config.waivers,
    runTls: wantTls,
    runTestssl: config.sec?.runTestssl === true,
    timeoutMs,
    locale,
    signal: options.signal,
    resolveAdapterBin: deps.resolveAdapterBin,
    tlsAuditFn: deps.tlsAuditFn,
  });
  return { probe, primaryHeaders, primaryHtml, primaryLinkHeaders };
}

/** 并发推进 `proto` + `perf` 并零冗余串行复用响应头执行 `sec` / `quality` / `load` */
export async function executeProbePipeline(
  input: ProbePipelineInput,
): Promise<ProbePipelineOutput> {
  const { target, preset, enabled, config, options, deps, locale, timeoutMs } =
    input;
  const allowLoopback = target.isLocal;

  // 前置 SSRF 钉选守卫: 外网直连 URL 在启动任何浏览器 (perf/quality/h2h3) 或外部工具前先过 IP 策略校验
  if (target.mode === 'url' && !allowLoopback && deps.fetchFn === undefined) {
    await resolveAndPinHost({
      hostname: new URL(target.url).hostname,
      allowLoopback: false,
      locale,
    });
  }

  const probeResults: ProbeResult[] = [];
  const stage1 = await runProtoAndPerfStage(input);
  let httpResult: HttpGateResult = {
    status: 'disabled',
    routes: [],
    elapsedMs: 0,
  };
  let primaryHeaders: Readonly<Record<string, string>> = {};
  let primaryHtml = '';
  let primaryLinkHeaders: readonly string[] = [];

  if (stage1.perfProbe !== null) probeResults.push(stage1.perfProbe);
  if (stage1.protoOut !== null) {
    primaryHeaders = stage1.protoOut.primaryHeaders;
    primaryHtml = stage1.protoOut.primaryHtml;
    primaryLinkHeaders = stage1.protoOut.primaryLinkHeaders;
    probeResults.push(stage1.protoOut.probe);
    httpResult = buildHttpGateResult(stage1.protoOut);
  }

  if (enabled.has('sec')) {
    const secOut = await runSecStage({
      targetUrl: target.url,
      allowLoopback,
      hasProtoOutput: stage1.protoOut !== null,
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

  let smokeResult: SmokeGateResult = {
    status: 'disabled',
    mode: 'disabled',
    pageExceptions: [],
    consoleErrors: [],
    failedRequests: [],
    steps: [],
    elapsedMs: 0,
  };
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
      checkExternalLinks:
        config.quality?.checkExternalLinks !== false &&
        (preset === 'full' || config.quality?.checkExternalLinks === true),
      checkAxe:
        config.quality?.checkAxe !== false &&
        (preset === 'full' ||
          config.quality?.checkAxe === true ||
          config.quality?.runAxe === true),
      runOptionalAdapters: false,
      waivers: config.waivers,
      cwd: input.projectRoot,
      timeoutMs,
      locale,
      signal: options.signal,
      fetchFn: deps.fetchFn,
      launchChromeFn: deps.launchChromeFn,
      runSmokeFn: deps.runSmokeFn,
      axeRunner: deps.axeRunner,
      resolveAdapterBin: deps.resolveAdapterBin,
    });
    smokeResult = qOut.smoke;
    probeResults.push(qOut.probe);
  }

  if (enabled.has('load')) {
    checkAborted(options.signal, locale);
    options.onProgress?.({
      phase: 'load',
      detail: sgT(
        locale,
        '执行受控短时并发压测探针',
        'Running bounded load probe',
      ),
    });
    probeResults.push(
      await runLoadProbe({
        targetUrl: target.url,
        allowLoad: options.allowLoad === true,
        loadConfig: config.load,
        waivers: config.waivers,
        timeoutMs,
        locale,
        signal: options.signal,
        fetchFn: deps.fetchFn,
        resolveAdapterBin: deps.resolveAdapterBin,
      }),
    );
  }

  return {
    probeResults,
    httpResult,
    lhStatus: stage1.lhStatus,
    ...(stage1.lhReason !== undefined ? { lhReason: stage1.lhReason } : {}),
    lhSummaries: stage1.lhSummaries,
    smokeResult,
  };
}

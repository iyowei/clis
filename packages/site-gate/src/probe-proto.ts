/**
 * `proto` 传输协议、压缩编码、缓存与首包预算统一探针 (`probe-proto.ts`)。
 */
import { type SiteGateLocale, sgT } from './locale.ts';
import type { H2H3ComparisonResult } from './probe-h2h3.ts';
import {
  checkCachingAnd304,
  evaluatePrimaryStatusAndCompression,
  runH2H3Stage,
} from './probe-proto-checks.ts';
import {
  type EncodingSample,
  type PreloadAssetMeasure,
  QUIC_FIRST_PACKET_BYTES,
  TCP_IW10_FIRST_PACKET_BYTES,
  evaluateFirstPacketBudget,
  measurePreloadedAssets,
  probeExtraHttpRoutes,
  safeProtoRequest,
} from './probe-proto-helpers.ts';
import { decompressBodySafe } from './security.ts';
import type {
  BudgetsConfig,
  ChromeSession,
  HttpGateConfig,
  HttpRouteProbeResult,
  ProbeFinding,
  ProbeResult,
  ProtoProbeConfig,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus, applyWaiversToFindings } from './waivers.ts';

export {
  type EncodingSample,
  type PreloadAssetMeasure,
  QUIC_FIRST_PACKET_BYTES,
  TCP_IW10_FIRST_PACKET_BYTES,
};

const EDGE_CACHE_HEADERS = [
  'x-edge-cache',
  'x-cache',
  'cf-cache-status',
  'x-vercel-cache',
  'age',
  'via',
] as const;

export interface ProtoProbeOutput {
  readonly probe: ProbeResult;
  readonly primaryHeaders: Readonly<Record<string, string>>;
  readonly primaryHtml: string;
  readonly primaryLinkHeaders: readonly string[];
  readonly routeProbeResults: readonly HttpRouteProbeResult[];
}

function buildUnreachableOutput(input: {
  readonly targetUrl: string;
  readonly pathname: string;
  readonly error: string;
  readonly startedAt: number;
  readonly waivers?: readonly WaiverRule[];
  readonly locale: SiteGateLocale;
  readonly findings: ProbeFinding[];
}): ProtoProbeOutput {
  const { targetUrl, pathname, error, startedAt, waivers, locale, findings } =
    input;
  findings.push({
    id: 'proto:unreachable',
    probe: 'proto',
    status: 'FAIL',
    title: sgT(locale, '目标不可达', 'Target unreachable'),
    detail: error,
    route: pathname,
  });
  const finalFindings = applyWaiversToFindings(findings, waivers);
  const elapsedMs = Math.max(0, Math.round(performance.now() - startedAt));
  return {
    probe: {
      id: 'proto',
      status: aggregateProbeStatus(finalFindings, 'FAIL'),
      durationMs: elapsedMs,
      metrics: { status: 0 },
      findings: finalFindings,
      evidence: { targetUrl, error },
      reason: error,
    },
    primaryHeaders: {},
    primaryHtml: '',
    primaryLinkHeaders: [],
    routeProbeResults: [
      {
        url: targetUrl,
        path: pathname,
        method: 'GET',
        status: 0,
        ttfbMs: elapsedMs,
        contentEncoding: null,
        headers: {},
        missingRequiredHeaders: [],
        missingWarnHeaders: [],
        passed: false,
        failureReason: error,
      },
    ],
  };
}

function toEncodingSample(
  encodingRequested: 'identity' | 'gzip' | 'br',
  res: Awaited<ReturnType<typeof safeProtoRequest>>,
): EncodingSample | null {
  if (!res.ok) return null;
  return {
    encodingRequested,
    contentEncoding: res.res.contentEncoding,
    status: res.res.status,
    wireBytes: res.res.wireBytes,
    ttfbMs: res.res.ttfbMs,
  };
}

function buildProtoProbeOutput(input: {
  readonly targetUrl: string;
  readonly primary: Awaited<ReturnType<typeof safeProtoRequest>> & { ok: true };
  readonly primaryHtml: string;
  readonly encodings: Record<'br' | 'gzip' | 'raw', EncodingSample | null>;
  readonly htmlBrBytes: number;
  readonly preloadOut: {
    assets: PreloadAssetMeasure[];
    totalCriticalBrBytes: number;
  };
  readonly cacheInfo: Awaited<ReturnType<typeof checkCachingAnd304>>;
  readonly altSvc: string | null;
  readonly edgeCache: Record<string, string>;
  readonly h2h3: H2H3ComparisonResult | undefined;
  readonly routeProbeResults: readonly HttpRouteProbeResult[];
  readonly findings: readonly ProbeFinding[];
  readonly waivers?: readonly WaiverRule[];
  readonly startedAt: number;
}): ProtoProbeOutput {
  const {
    targetUrl,
    primary: { res: primary },
    primaryHtml,
    encodings,
    htmlBrBytes,
    preloadOut,
    cacheInfo,
    altSvc,
    edgeCache,
    h2h3,
    routeProbeResults,
    findings,
    waivers,
    startedAt,
  } = input;
  const finalFindings = applyWaiversToFindings(findings, waivers);
  return {
    probe: {
      id: 'proto',
      status: aggregateProbeStatus(finalFindings, 'PASS'),
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      metrics: {
        status: primary.status,
        ttfbMs: primary.ttfbMs,
        htmlRawBytes: encodings.raw?.wireBytes ?? null,
        htmlGzipBytes: encodings.gzip?.wireBytes ?? null,
        htmlBrBytes,
        totalCriticalBrBytes: preloadOut.totalCriticalBrBytes,
        totalFirstLoadBrBytes: htmlBrBytes + preloadOut.totalCriticalBrBytes,
        preloadCount: preloadOut.assets.length,
        etagPresent: cacheInfo.etag !== null,
        lastModifiedPresent: cacheInfo.lastModified !== null,
        varyAcceptEncoding: cacheInfo.hasVaryAcceptEncoding,
        revalidation304: cacheInfo.revalidation304.tested
          ? cacheInfo.revalidation304.passed
          : null,
        altSvcPresent: altSvc !== null,
        h3Negotiated: h2h3?.h3Negotiated ?? null,
        h2DurationMs: h2h3?.h2?.durationMs ?? null,
        h3DurationMs: h2h3?.h3?.durationMs ?? null,
      },
      findings: finalFindings,
      evidence: {
        targetUrl,
        finalUrl: primary.finalUrl,
        redirectChain: primary.redirectChain,
        encodings,
        vary: cacheInfo.vary || null,
        etag: cacheInfo.etag,
        lastModified: cacheInfo.lastModified,
        cacheControl: cacheInfo.htmlCacheControl,
        revalidation304: cacheInfo.revalidation304,
        altSvc,
        edgeCache,
        preloads: preloadOut.assets,
        ...(h2h3 !== undefined ? { h2h3 } : {}),
      },
    },
    primaryHeaders: primary.headers,
    primaryHtml,
    primaryLinkHeaders: primary.linkHeaders,
    routeProbeResults,
  };
}

/** 运行统一 `proto` 探针 (零外部依赖 + 可选 HTTPS CDP H2/H3 对比) */
export async function runProtoProbe(options: {
  readonly targetUrl: string;
  readonly allowLoopback: boolean;
  readonly httpConfig?: HttpGateConfig;
  readonly protoConfig?: ProtoProbeConfig;
  readonly budgets?: BudgetsConfig;
  readonly waivers?: readonly WaiverRule[];
  readonly runH2H3?: boolean;
  readonly chromePath?: string | null;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: SiteGateLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
}): Promise<ProtoProbeOutput> {
  const startedAt = performance.now();
  const { targetUrl, allowLoopback, locale, signal, fetchFn } = options;
  const httpCfg = options.httpConfig ?? {};
  const protoCfg = options.protoConfig ?? {};
  const findings: ProbeFinding[] = [];
  const parsedTarget = new URL(targetUrl);

  const reqBase = {
    url: targetUrl,
    allowLoopback,
    timeoutMs: options.timeoutMs,
    locale,
    signal,
    fetchFn,
  };
  const acceptHtml = 'text/html,application/xhtml+xml,*/*;q=0.8';
  const [brReq, gzipReq, rawReq] = await Promise.all([
    safeProtoRequest({
      ...reqBase,
      headers: { 'Accept-Encoding': 'br', Accept: acceptHtml },
    }),
    safeProtoRequest({
      ...reqBase,
      headers: { 'Accept-Encoding': 'gzip', Accept: acceptHtml },
    }),
    safeProtoRequest({
      ...reqBase,
      headers: { 'Accept-Encoding': 'identity', Accept: acceptHtml },
    }),
  ]);

  if (!brReq.ok) {
    return buildUnreachableOutput({
      targetUrl,
      pathname: parsedTarget.pathname,
      error: brReq.error,
      startedAt,
      waivers: options.waivers,
      locale,
      findings,
    });
  }

  const primary = brReq.res;
  const encodings: Record<'br' | 'gzip' | 'raw', EncodingSample | null> = {
    br: toEncodingSample('br', brReq),
    gzip: toEncodingSample('gzip', gzipReq),
    raw: toEncodingSample('identity', rawReq),
  };

  const primaryHtml = decompressBodySafe(
    primary.rawBody,
    primary.contentEncoding,
  ).toString('utf8');

  const { primaryReasons, effectiveEnc } = evaluatePrimaryStatusAndCompression({
    primary,
    encodings,
    httpCfg,
    pathname: parsedTarget.pathname,
    locale,
    findings,
  });

  const cacheInfo = await checkCachingAnd304({
    targetUrl,
    primary,
    effectiveEnc,
    allowLoopback,
    check304: protoCfg.check304 !== false,
    timeoutMs: options.timeoutMs,
    locale,
    signal,
    fetchFn,
    findings,
  });

  const htmlBrBytes = primary.wireBytes;
  evaluateFirstPacketBudget({
    htmlBrBytes,
    budgets: options.budgets,
    locale,
    findings,
  });

  const preloadOut =
    protoCfg.checkPreloads !== false
      ? await measurePreloadedAssets({
          primaryHtml,
          finalUrl: primary.finalUrl,
          targetOrigin: parsedTarget.origin,
          linkHeaders: primary.linkHeaders,
          allowLoopback,
          budgets: options.budgets,
          timeoutMs: options.timeoutMs,
          locale,
          signal,
          fetchFn,
          findings,
        })
      : { assets: [] as PreloadAssetMeasure[], totalCriticalBrBytes: 0 };

  const routeProbeResults: HttpRouteProbeResult[] = [
    {
      url: targetUrl,
      path: parsedTarget.pathname,
      method: 'GET',
      status: primary.status,
      ttfbMs: primary.ttfbMs,
      contentEncoding: primary.contentEncoding,
      headers: primary.headers,
      missingRequiredHeaders: [],
      missingWarnHeaders: [],
      passed: primaryReasons.length === 0,
      ...(primaryReasons.length > 0
        ? { failureReason: primaryReasons.join('; ') }
        : {}),
    },
  ];
  if (httpCfg.routes !== undefined && httpCfg.routes.length > 0) {
    const extra = await probeExtraHttpRoutes({
      targetUrl,
      targetOrigin: parsedTarget.origin,
      routes: httpCfg.routes,
      allowLoopback,
      timeoutMs: options.timeoutMs,
      locale,
      signal,
      fetchFn,
      findings,
    });
    routeProbeResults.push(...extra);
  }

  const altSvc = primary.headers['alt-svc'] ?? null;
  const edgeCache: Record<string, string> = {};
  for (const h of EDGE_CACHE_HEADERS) {
    if (primary.headers[h] !== undefined) edgeCache[h] = primary.headers[h];
  }

  let h2h3: H2H3ComparisonResult | undefined;
  if (
    protoCfg.checkH2H3 !== false &&
    (options.runH2H3 === true || protoCfg.checkH2H3 === true)
  ) {
    h2h3 = await runH2H3Stage({
      targetUrl,
      chromePath: options.chromePath ?? null,
      timeoutMs: protoCfg.h2h3TimeoutMs ?? Math.min(options.timeoutMs, 15_000),
      locale,
      signal,
      launchChromeFn: options.launchChromeFn,
      findings,
    });
  }

  return buildProtoProbeOutput({
    targetUrl,
    primary: brReq,
    primaryHtml,
    encodings,
    htmlBrBytes,
    preloadOut,
    cacheInfo,
    altSvc,
    edgeCache,
    h2h3,
    routeProbeResults,
    findings,
    waivers: options.waivers,
    startedAt,
  });
}

/** 在无并发浏览器争抢后独立追加 H2/H3 对比阶段至已有 `proto` 探针结果 */
export async function attachH2H3ToProtoOutput(options: {
  readonly protoOut: ProtoProbeOutput;
  readonly targetUrl: string;
  readonly chromePath: string | null;
  readonly timeoutMs: number;
  readonly waivers?: readonly WaiverRule[];
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: SiteGateLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
}): Promise<ProtoProbeOutput> {
  const startedAt = performance.now();
  const h2h3Findings: ProbeFinding[] = [];
  const h2h3 = await runH2H3Stage({
    targetUrl: options.targetUrl,
    chromePath: options.chromePath,
    timeoutMs: options.timeoutMs,
    locale: options.locale,
    signal: options.signal,
    launchChromeFn: options.launchChromeFn,
    findings: h2h3Findings,
  });
  const waivedH2H3 = applyWaiversToFindings(h2h3Findings, options.waivers);
  const mergedFindings = [...options.protoOut.probe.findings, ...waivedH2H3];
  const extraMs = Math.max(0, Math.round(performance.now() - startedAt));
  return {
    ...options.protoOut,
    probe: {
      ...options.protoOut.probe,
      status: aggregateProbeStatus(mergedFindings, 'PASS'),
      durationMs: options.protoOut.probe.durationMs + extraMs,
      metrics: {
        ...options.protoOut.probe.metrics,
        h3Negotiated: h2h3.h3Negotiated ?? null,
        h2DurationMs: h2h3.h2?.durationMs ?? null,
        h3DurationMs: h2h3.h3?.durationMs ?? null,
      },
      findings: mergedFindings,
      evidence: {
        ...options.protoOut.probe.evidence,
        h2h3,
      },
    },
  };
}

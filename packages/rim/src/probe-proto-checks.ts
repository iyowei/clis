/**
 * `proto` 探针主响应状态/压缩校验、缓存与 304 验证及 H2/H3 阶段收集器 (`probe-proto-checks.ts`)。
 */
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import { type H2H3ComparisonResult, runH2H3MtuProbe } from './probe-h2h3.ts';
import {
  type EncodingSample,
  checkEncodingMatch,
  safeProtoRequest,
} from './probe-proto-helpers.ts';
import type { PinnedHttpResponse } from './security.ts';
import type { ChromeSession, HttpGateConfig, ProbeFinding } from './types.ts';

export function evaluatePrimaryStatusAndCompression(options: {
  readonly primary: PinnedHttpResponse;
  readonly encodings: Record<'br' | 'gzip' | 'raw', EncodingSample | null>;
  readonly httpCfg: HttpGateConfig;
  readonly pathname: string;
  readonly locale: RimLocale;
  readonly findings: ProbeFinding[];
}): { primaryReasons: string[]; effectiveEnc: string | null } {
  const { primary, encodings, httpCfg, pathname, locale, findings } = options;
  const primaryReasons: string[] = [];

  if (primary.status !== 200) {
    const msg = rimT(
      locale,
      `入口状态码 ${primary.status} (期望 200)`,
      `Entry HTTP status ${primary.status} (expected 200)`,
    );
    primaryReasons.push(msg);
    findings.push({
      id: 'proto:status',
      probe: 'proto',
      status: 'FAIL',
      title: msg,
      value: primary.status,
      threshold: 200,
      route: pathname,
    });
  } else {
    findings.push({
      id: 'proto:status',
      probe: 'proto',
      status: 'PASS',
      title: rimT(
        locale,
        `HTTP 200 正常响应 (${primary.ttfbMs}ms)`,
        `HTTP 200 OK (${primary.ttfbMs}ms)`,
      ),
      value: primary.status,
      route: pathname,
    });
  }

  if (httpCfg.maxTtfbMs !== undefined && primary.ttfbMs > httpCfg.maxTtfbMs) {
    const msg = `TTFB ${primary.ttfbMs}ms > ${httpCfg.maxTtfbMs}ms`;
    primaryReasons.push(msg);
    findings.push({
      id: 'proto:ttfb',
      probe: 'proto',
      status: 'FAIL',
      title: msg,
      value: primary.ttfbMs,
      threshold: httpCfg.maxTtfbMs,
      route: pathname,
    });
  }

  const effectiveEnc =
    primary.contentEncoding ?? encodings.gzip?.contentEncoding ?? null;
  if (!checkEncodingMatch(effectiveEnc, httpCfg.requireEncoding)) {
    const msg = rimT(
      locale,
      `期望压缩编码 ${httpCfg.requireEncoding}, 实际 ${effectiveEnc ?? '无'}`,
      `Expected compression ${httpCfg.requireEncoding}, got ${effectiveEnc ?? 'none'}`,
    );
    primaryReasons.push(msg);
    findings.push({
      id: 'proto:encoding-required',
      probe: 'proto',
      status: 'FAIL',
      title: msg,
      value: effectiveEnc ?? 'none',
      threshold: httpCfg.requireEncoding,
      route: pathname,
    });
  } else if (primary.contentEncoding === 'br') {
    findings.push({
      id: 'proto:compression',
      probe: 'proto',
      status: 'PASS',
      title: rimT(
        locale,
        `压缩协商完整: br ${primary.wireBytes}B / gzip ${encodings.gzip?.wireBytes ?? '-'}B / raw ${encodings.raw?.wireBytes ?? '-'}B`,
        `Compression verified: br ${primary.wireBytes}B / gzip ${encodings.gzip?.wireBytes ?? '-'}B / raw ${encodings.raw?.wireBytes ?? '-'}B`,
      ),
      value: primary.wireBytes,
      route: pathname,
    });
  } else if (
    encodings.gzip?.contentEncoding === 'gzip' &&
    primary.wireBytes > 1024
  ) {
    findings.push({
      id: 'proto:compression-no-br',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        `支持 gzip (${encodings.gzip.wireBytes}B) 但未启用 Brotli (br)`,
        `gzip supported (${encodings.gzip.wireBytes}B) but Brotli (br) is not enabled`,
      ),
      value: encodings.gzip.wireBytes,
      route: pathname,
    });
  } else if (primary.wireBytes > 1024 && effectiveEnc === null) {
    findings.push({
      id: 'proto:compression-none',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        `响应未压缩 (${primary.wireBytes}B), 建议启用 br / gzip`,
        `Uncompressed response (${primary.wireBytes}B); enable br / gzip`,
      ),
      value: primary.wireBytes,
      route: pathname,
    });
  }

  return { primaryReasons, effectiveEnc };
}

export async function checkCachingAnd304(options: {
  readonly targetUrl: string;
  readonly primary: PinnedHttpResponse;
  readonly effectiveEnc: string | null;
  readonly allowLoopback: boolean;
  readonly check304: boolean;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly findings: ProbeFinding[];
}): Promise<{
  vary: string;
  hasVaryAcceptEncoding: boolean;
  etag: string | null;
  lastModified: string | null;
  htmlCacheControl: string | null;
  revalidation304: { tested: boolean; status: number | null; passed: boolean };
}> {
  const { primary, locale, findings } = options;
  const h = primary.headers;
  const vary = sanitizeLine(h.vary ?? '');
  const hasVaryAcceptEncoding = /\baccept-encoding\b/i.test(vary);
  if (options.effectiveEnc !== null && !hasVaryAcceptEncoding) {
    findings.push({
      id: 'proto:vary-accept-encoding',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        '压缩响应缺少 Vary: Accept-Encoding 响应头',
        'Compressed response is missing Vary: Accept-Encoding header',
      ),
      value: vary || 'missing',
    });
  }

  const etag = h.etag?.trim() ?? null;
  const lastModified = h['last-modified']?.trim() ?? null;
  let revalidation304 = {
    tested: false,
    status: null as number | null,
    passed: false,
  };
  if (options.check304 && etag !== null && etag !== '') {
    const cond = await safeProtoRequest({
      url: options.targetUrl,
      headers: {
        'Accept-Encoding': primary.contentEncoding ?? 'identity',
        'If-None-Match': etag,
      },
      allowLoopback: options.allowLoopback,
      timeoutMs: Math.min(options.timeoutMs, 10_000),
      readBody: false,
      locale,
      signal: options.signal,
      fetchFn: options.fetchFn,
    });
    if (cond.ok) {
      const ok304 = cond.res.status === 304;
      revalidation304 = {
        tested: true,
        status: cond.res.status,
        passed: ok304,
      };
      findings.push({
        id: 'proto:etag-304',
        probe: 'proto',
        status: ok304 ? 'PASS' : 'WARN',
        title: ok304
          ? rimT(
              locale,
              'ETag 条件验证返回 304 Not Modified',
              'ETag revalidation returned 304 Not Modified',
            )
          : rimT(
              locale,
              `带 If-None-Match 返回 HTTP ${cond.res.status} (期望 304)`,
              `Conditional If-None-Match returned HTTP ${cond.res.status} (expected 304)`,
            ),
        value: cond.res.status,
        threshold: 304,
      });
    }
  } else if (etag === null && lastModified === null) {
    findings.push({
      id: 'proto:validators-missing',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        '响应缺少 ETag 与 Last-Modified 缓存验证器',
        'Response missing ETag and Last-Modified cache validators',
      ),
    });
  }

  const htmlCacheControl =
    h['cache-control'] !== undefined ? sanitizeLine(h['cache-control']) : null;
  if (htmlCacheControl !== null && /\bimmutable\b/i.test(htmlCacheControl)) {
    findings.push({
      id: 'proto:html-cache-immutable',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        `HTML 入口不应设置 immutable 强缓存 (${htmlCacheControl})`,
        `HTML entry should not use immutable caching (${htmlCacheControl})`,
      ),
      value: htmlCacheControl,
    });
  } else if (htmlCacheControl === null) {
    findings.push({
      id: 'proto:html-cache-missing',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        'HTML 入口缺少 Cache-Control 响应头 (推荐 no-cache)',
        'HTML entry is missing Cache-Control header (recommend no-cache)',
      ),
    });
  }

  return {
    vary,
    hasVaryAcceptEncoding,
    etag,
    lastModified,
    htmlCacheControl,
    revalidation304,
  };
}

export async function runH2H3Stage(options: {
  readonly targetUrl: string;
  readonly chromePath: string | null;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: RimLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly findings: ProbeFinding[];
}): Promise<H2H3ComparisonResult> {
  const { locale, findings } = options;
  const h2h3 = await runH2H3MtuProbe({
    targetUrl: options.targetUrl,
    chromePath: options.chromePath,
    timeoutMs: options.timeoutMs,
    locale,
    signal: options.signal,
    launchChromeFn: options.launchChromeFn,
  });
  if (h2h3.status === 'FAIL') {
    findings.push({
      id:
        h2h3.mtuBlackholeSuspected === true
          ? 'proto:h3-mtu-blackhole'
          : 'proto:h2-h3-failed',
      probe: 'proto',
      status: 'FAIL',
      title:
        h2h3.reason ??
        rimT(
          locale,
          '检测到 QUIC/H3 路径 MTU 黑洞',
          'QUIC/H3 Path MTU blackhole detected',
        ),
    });
  } else if (h2h3.status === 'WARN') {
    findings.push({
      id: 'proto:h3-negotiation',
      probe: 'proto',
      status: 'WARN',
      title:
        h2h3.reason ??
        rimT(
          locale,
          'HTTP/3 (QUIC) 未协商生效',
          'HTTP/3 (QUIC) not negotiated',
        ),
    });
  } else if (h2h3.status === 'PASS') {
    findings.push({
      id: 'proto:h2-h3-mtu',
      probe: 'proto',
      status: 'PASS',
      title:
        h2h3.reason ??
        rimT(locale, 'H2 与 H3 (QUIC) 加载正常', 'H2 and H3 (QUIC) verified'),
    });
  }
  return h2h3;
}

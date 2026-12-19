/**
 * `proto` 探针拆分辅助函数 (`probe-proto-helpers.ts`):
 * 预加载关键资产测量、附加路由检查、首包预算与三编码校验。
 */
import { scanHtmlResources } from './html-scan.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import { resolveSameOriginUrl } from './runtime.ts';
import { type PinnedHttpResponse, ssrfHttpRequest } from './security.ts';
import type {
  BudgetsConfig,
  HttpGateConfig,
  HttpRouteProbeResult,
  ProbeFinding,
} from './types.ts';

/** QUIC 首趟初始窗口建议上限 (12 KB) */
export const QUIC_FIRST_PACKET_BYTES = 12 * 1024;
/** TCP IW10 首趟初始窗口建议上限 (~14.6 KB) */
export const TCP_IW10_FIRST_PACKET_BYTES = 14_950;

const FINGERPRINTED_ASSET_RE =
  /[.-][a-f0-9]{6,32}\.(?:js|mjs|css|wasm|png|webp|avif|svg|woff2?)$/i;

export interface EncodingSample {
  readonly encodingRequested: 'identity' | 'gzip' | 'br';
  readonly contentEncoding: string | null;
  readonly status: number;
  readonly wireBytes: number;
  readonly ttfbMs: number;
}

export interface PreloadAssetMeasure {
  readonly url: string;
  readonly rawHref: string;
  readonly source: 'html' | 'header';
  readonly status: number;
  readonly contentEncoding: string | null;
  readonly wireBytes: number;
  readonly cacheControl: string | null;
  readonly fingerprinted: boolean;
  readonly immutable: boolean;
}

export function checkEncodingMatch(
  actual: string | null,
  expected: 'br' | 'gzip' | 'any' | undefined,
): boolean {
  if (expected === undefined) return true;
  const norm = (actual ?? '').trim().toLowerCase();
  if (expected === 'any') return norm === 'br' || norm === 'gzip';
  return norm === expected;
}

export async function safeProtoRequest(options: {
  readonly url: string;
  readonly method?: 'GET' | 'HEAD';
  readonly headers?: Readonly<Record<string, string>>;
  readonly allowLoopback: boolean;
  readonly followRedirects?: boolean;
  readonly timeoutMs: number;
  readonly readBody?: boolean;
  readonly maxWireBytes?: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<
  { ok: true; res: PinnedHttpResponse } | { ok: false; error: string }
> {
  try {
    const res = await ssrfHttpRequest(options);
    return { ok: true, res };
  } catch (error) {
    if (
      error instanceof Error &&
      'code' in error &&
      (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
    ) {
      throw error;
    }
    return {
      ok: false,
      error: sanitizeLine(
        error instanceof Error ? error.message : String(error),
      ),
    };
  }
}

export function evaluateFirstPacketBudget(options: {
  readonly htmlBrBytes: number;
  readonly budgets?: BudgetsConfig;
  readonly locale: RimLocale;
  readonly findings: ProbeFinding[];
}): void {
  const { htmlBrBytes, budgets, locale, findings } = options;
  if (budgets?.htmlBrBytes !== undefined) {
    const ok = htmlBrBytes <= budgets.htmlBrBytes;
    findings.push({
      id: 'proto:html-br-budget',
      probe: 'proto',
      status: ok ? 'PASS' : 'FAIL',
      title: ok
        ? rimT(
            locale,
            `首屏 HTML 压缩体积 ${htmlBrBytes}B <= 预算 ${budgets.htmlBrBytes}B`,
            `Entry HTML wire size ${htmlBrBytes}B <= budget ${budgets.htmlBrBytes}B`,
          )
        : rimT(
            locale,
            `首屏 HTML 压缩体积 ${htmlBrBytes}B 超出预算 ${budgets.htmlBrBytes}B`,
            `Entry HTML wire size ${htmlBrBytes}B exceeds budget ${budgets.htmlBrBytes}B`,
          ),
      value: htmlBrBytes,
      threshold: budgets.htmlBrBytes,
    });
    return;
  }
  if (htmlBrBytes > TCP_IW10_FIRST_PACKET_BYTES) {
    findings.push({
      id: 'proto:first-packet-iw10',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        `首屏 HTML (${htmlBrBytes}B) 超出 TCP IW10 (14.6 KB) 与 QUIC (12 KB) 单趟首包预算`,
        `Entry HTML (${htmlBrBytes}B) exceeds TCP IW10 (14.6 KB) and QUIC (12 KB) initial packet budgets`,
      ),
      value: htmlBrBytes,
      threshold: TCP_IW10_FIRST_PACKET_BYTES,
    });
  } else if (htmlBrBytes > QUIC_FIRST_PACKET_BYTES) {
    findings.push({
      id: 'proto:first-packet-quic',
      probe: 'proto',
      status: 'WARN',
      title: rimT(
        locale,
        `首屏 HTML (${htmlBrBytes}B) 超出 QUIC 12 KB 首包预算 (仍在 TCP IW10 14.6 KB 内)`,
        `Entry HTML (${htmlBrBytes}B) exceeds QUIC 12 KB budget (within TCP IW10 14.6 KB)`,
      ),
      value: htmlBrBytes,
      threshold: QUIC_FIRST_PACKET_BYTES,
    });
  } else {
    findings.push({
      id: 'proto:first-packet-quic',
      probe: 'proto',
      status: 'PASS',
      title: rimT(
        locale,
        `首屏 HTML (${htmlBrBytes}B) 满足 QUIC 12 KB / TCP IW10 首包预算`,
        `Entry HTML (${htmlBrBytes}B) fits within QUIC 12 KB / TCP IW10 initial window`,
      ),
      value: htmlBrBytes,
      threshold: QUIC_FIRST_PACKET_BYTES,
    });
  }
}

export async function measurePreloadedAssets(options: {
  readonly primaryHtml: string;
  readonly finalUrl: string;
  readonly targetOrigin: string;
  readonly linkHeaders: readonly string[];
  readonly allowLoopback: boolean;
  readonly budgets?: BudgetsConfig;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly findings: ProbeFinding[];
}): Promise<{ assets: PreloadAssetMeasure[]; totalCriticalBrBytes: number }> {
  const { locale, findings, budgets } = options;
  const scan = scanHtmlResources(
    options.primaryHtml,
    options.finalUrl,
    options.linkHeaders,
  );
  const seenUrls = new Set<string>();
  const sameOriginPreloads = scan.preloads.filter((entry) => {
    if (seenUrls.has(entry.resolvedUrl)) return false;
    try {
      if (new URL(entry.resolvedUrl).origin !== options.targetOrigin) {
        return false;
      }
    } catch {
      return false;
    }
    seenUrls.add(entry.resolvedUrl);
    return true;
  });

  const measured = await Promise.all(
    sameOriginPreloads
      .slice(0, 16)
      .map(async (entry): Promise<PreloadAssetMeasure> => {
        const res = await safeProtoRequest({
          url: entry.resolvedUrl,
          headers: { 'Accept-Encoding': 'br, gzip' },
          allowLoopback: options.allowLoopback,
          timeoutMs: Math.min(options.timeoutMs, 10_000),
          locale,
          signal: options.signal,
          fetchFn: options.fetchFn,
        });
        const pathname = new URL(entry.resolvedUrl).pathname;
        const fingerprinted = FINGERPRINTED_ASSET_RE.test(pathname);
        if (!res.ok) {
          return {
            url: entry.resolvedUrl,
            rawHref: sanitizeLine(entry.rawHref),
            source: entry.source,
            status: 0,
            contentEncoding: null,
            wireBytes: 0,
            cacheControl: null,
            fingerprinted,
            immutable: false,
          };
        }
        const cc =
          res.res.headers['cache-control'] !== undefined
            ? sanitizeLine(res.res.headers['cache-control'])
            : null;
        return {
          url: entry.resolvedUrl,
          rawHref: sanitizeLine(entry.rawHref),
          source: entry.source,
          status: res.res.status,
          contentEncoding: res.res.contentEncoding,
          wireBytes: res.res.wireBytes,
          cacheControl: cc,
          fingerprinted,
          immutable: cc !== null && /\bimmutable\b/i.test(cc),
        };
      }),
  );

  let totalCriticalBrBytes = 0;
  for (const asset of measured) {
    if (asset.status >= 200 && asset.status < 300) {
      totalCriticalBrBytes += asset.wireBytes;
      if (asset.fingerprinted && !asset.immutable) {
        findings.push({
          id: 'proto:asset-immutable',
          probe: 'proto',
          status: 'WARN',
          title: rimT(
            locale,
            `指纹静态资产缺少 immutable 强缓存: ${asset.rawHref} (${asset.cacheControl ?? 'missing'})`,
            `Fingerprinted asset missing immutable Cache-Control: ${asset.rawHref} (${asset.cacheControl ?? 'missing'})`,
          ),
          value: asset.cacheControl ?? 'missing',
        });
      }
    } else {
      findings.push({
        id: 'proto:preload-broken',
        probe: 'proto',
        status: 'FAIL',
        title: rimT(
          locale,
          `预加载资源不可用 (${asset.status}): ${asset.rawHref}`,
          `Preloaded critical asset failed (${asset.status}): ${asset.rawHref}`,
        ),
        value: asset.status,
      });
    }
  }

  if (budgets?.totalCriticalBrBytes !== undefined) {
    const okCrit = totalCriticalBrBytes <= budgets.totalCriticalBrBytes;
    findings.push({
      id: 'proto:critical-br-budget',
      probe: 'proto',
      status: okCrit ? 'PASS' : 'FAIL',
      title: okCrit
        ? rimT(
            locale,
            `关键预加载资产合计 ${totalCriticalBrBytes}B <= 预算 ${budgets.totalCriticalBrBytes}B`,
            `Preloaded critical assets total ${totalCriticalBrBytes}B <= budget ${budgets.totalCriticalBrBytes}B`,
          )
        : rimT(
            locale,
            `关键预加载资产合计 ${totalCriticalBrBytes}B 超出预算 ${budgets.totalCriticalBrBytes}B`,
            `Preloaded critical assets total ${totalCriticalBrBytes}B exceeds budget ${budgets.totalCriticalBrBytes}B`,
          ),
      value: totalCriticalBrBytes,
      threshold: budgets.totalCriticalBrBytes,
    });
  }

  return { assets: measured, totalCriticalBrBytes };
}

export async function probeExtraHttpRoutes(options: {
  readonly targetUrl: string;
  readonly targetOrigin: string;
  readonly routes: NonNullable<HttpGateConfig['routes']>;
  readonly allowLoopback: boolean;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly findings: ProbeFinding[];
}): Promise<HttpRouteProbeResult[]> {
  const { targetUrl, targetOrigin, locale, findings } = options;
  return await Promise.all(
    options.routes.map(async (route) => {
      const method = route.method ?? 'GET';
      const resolvedUrl =
        route.path === '' || route.path === '.'
          ? targetUrl
          : resolveSameOriginUrl(
              targetOrigin,
              route.path,
              locale,
              'HTTP route',
            );
      const expectStatus = route.expectStatus ?? 200;
      const followRedirects = !(expectStatus >= 300 && expectStatus < 400);
      const measureWireBytes = route.maxWireBytes !== undefined;
      const resp = await safeProtoRequest({
        url: resolvedUrl,
        method,
        headers: { 'Accept-Encoding': 'br, gzip, deflate' },
        allowLoopback: options.allowLoopback,
        followRedirects,
        timeoutMs: options.timeoutMs,
        readBody: measureWireBytes,
        ...(measureWireBytes
          ? {
              maxWireBytes: Math.min(
                4 * 1024 * 1024,
                Math.max(256 * 1024, route.maxWireBytes! * 2),
              ),
            }
          : {}),
        locale,
        signal: options.signal,
        fetchFn: options.fetchFn,
      });
      if (!resp.ok) {
        findings.push({
          id: `proto:route:${route.path}`,
          probe: 'proto',
          status: 'FAIL',
          title: `${method} ${route.path}: ${resp.error}`,
          route: route.path,
        });
        return {
          url: resolvedUrl,
          path: route.path,
          method,
          status: 0,
          ttfbMs: 0,
          contentEncoding: null,
          headers: {},
          missingRequiredHeaders: route.requireHeaders ?? [],
          missingWarnHeaders: [],
          passed: false,
          failureReason: resp.error,
        };
      }
      const r = resp.res;
      const reasons: string[] = [];
      if (r.status !== expectStatus) {
        reasons.push(
          rimT(
            locale,
            `期望状态码 ${expectStatus}, 实际 ${r.status}`,
            `expected HTTP ${expectStatus}, got ${r.status}`,
          ),
        );
      }
      if (route.maxTtfbMs !== undefined && r.ttfbMs > route.maxTtfbMs) {
        reasons.push(`TTFB ${r.ttfbMs}ms > ${route.maxTtfbMs}ms`);
      }
      if (
        route.maxWireBytes !== undefined &&
        r.wireBytes > route.maxWireBytes
      ) {
        reasons.push(`wire ${r.wireBytes} B > ${route.maxWireBytes} B`);
      }
      if (!checkEncodingMatch(r.contentEncoding, route.expectEncoding)) {
        reasons.push(
          rimT(
            locale,
            `期望压缩编码 ${route.expectEncoding}, 实际 ${r.contentEncoding ?? '无'}`,
            `expected encoding ${route.expectEncoding}, got ${r.contentEncoding ?? 'none'}`,
          ),
        );
      }
      const reqHdrs = (route.requireHeaders ?? []).map((h) => h.toLowerCase());
      const missingHdrs = reqHdrs.filter(
        (h) => r.headers[h] === undefined || r.headers[h].trim() === '',
      );
      if (missingHdrs.length > 0) {
        reasons.push(
          rimT(
            locale,
            `缺少必需响应头: ${missingHdrs.join(', ')}`,
            `missing required headers: ${missingHdrs.join(', ')}`,
          ),
        );
      }
      findings.push({
        id: `proto:route:${route.path}`,
        probe: 'proto',
        status: reasons.length === 0 ? 'PASS' : 'FAIL',
        title:
          reasons.length === 0
            ? `${method} ${route.path} -> ${r.status} (${r.ttfbMs}ms${r.contentEncoding !== null ? `, ${r.contentEncoding}` : ''})`
            : `${method} ${route.path}: ${reasons.join('; ')}`,
        value: r.status,
        route: route.path,
      });
      return {
        url: resolvedUrl,
        path: route.path,
        method,
        status: r.status,
        ttfbMs: r.ttfbMs,
        contentEncoding: r.contentEncoding,
        ...(measureWireBytes ? { wireBytes: r.wireBytes } : {}),
        headers: r.headers,
        missingRequiredHeaders: missingHdrs,
        missingWarnHeaders: [],
        passed: reasons.length === 0,
        ...(reasons.length > 0 ? { failureReason: reasons.join('; ') } : {}),
      };
    }),
  );
}

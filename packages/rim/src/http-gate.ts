/**
 * HTTP 可用性、压缩协商、TTFB 与安全响应头质量闸门 (`http-gate.ts`)。
 * 在流水线中与无头 Chrome 冷启动并发执行, 净增墙钟耗时趋近 0ms。
 */
import { RimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import { resolveSameOriginUrl } from './runtime.ts';
import type {
  HttpGateConfig,
  HttpGateResult,
  HttpRouteCheck,
  HttpRouteProbeResult,
} from './types.ts';

const DEFAULT_WARN_SECURITY_HEADERS: readonly string[] = [
  'x-content-type-options',
  'content-security-policy',
  'referrer-policy',
];

function collectHeaderMap(headers: Headers): Record<string, string> {
  const map: Record<string, string> = {};
  for (const [key, value] of headers.entries()) {
    map[key.toLowerCase()] = value;
  }
  return map;
}

function resolveRouteUrl(
  targetUrl: string,
  routePath: string,
  locale: RimLocale,
): string {
  const base = new URL(targetUrl);
  if (routePath === '' || routePath === '.') return base.href;
  return resolveSameOriginUrl(base.origin, routePath, locale, 'HTTP route');
}

function checkEncodingMatch(
  actual: string | null,
  expected: 'br' | 'gzip' | 'any' | undefined,
): boolean {
  if (expected === undefined) return true;
  const norm = (actual ?? '').trim().toLowerCase();
  if (expected === 'any') return norm === 'br' || norm === 'gzip';
  return norm === expected;
}

async function measureWireBytes(
  response: Response,
  maxBytes: number,
): Promise<number> {
  const body = response.body;
  if (body === null) return 0;
  let total = 0;
  const reader = body.getReader();
  try {
    while (total <= maxBytes) {
      const chunk = await reader.read();
      if (chunk.done) break;
      total += chunk.value.byteLength;
    }
    if (total > maxBytes) await reader.cancel().catch(() => {});
  } finally {
    reader.releaseLock();
  }
  return total;
}

async function probeSingleRoute(options: {
  targetUrl: string;
  route: HttpRouteCheck;
  defaultRequireHeaders: readonly string[];
  defaultWarnHeaders: readonly string[];
  defaultMaxTtfbMs?: number;
  defaultRequireEncoding?: 'br' | 'gzip' | 'any';
  timeoutMs: number;
  locale: RimLocale;
  signal?: AbortSignal;
  fetchFn: typeof fetch;
}): Promise<HttpRouteProbeResult> {
  const { route, locale, fetchFn } = options;
  const method = route.method ?? 'GET';
  const url = resolveRouteUrl(options.targetUrl, route.path, locale);
  const expectStatus = route.expectStatus ?? 200;
  const maxTtfbMs = route.maxTtfbMs ?? options.defaultMaxTtfbMs;
  const expectEncoding = route.expectEncoding ?? options.defaultRequireEncoding;
  const reqHeaders = (
    route.requireHeaders ?? options.defaultRequireHeaders
  ).map((h) => h.toLowerCase());
  const warnHeaders =
    route.path === '' || route.path === new URL(options.targetUrl).pathname
      ? options.defaultWarnHeaders.map((h) => h.toLowerCase())
      : [];

  const controller = new AbortController();
  const onParentAbort = (): void => controller.abort();
  options.signal?.addEventListener('abort', onParentAbort, { once: true });
  const timer = setTimeout(() => controller.abort(), options.timeoutMs);

  const startedAt = performance.now();
  const redirectMode =
    expectStatus >= 300 && expectStatus < 400 ? 'manual' : 'follow';
  try {
    const response = await fetchFn(url, {
      method,
      redirect: redirectMode,
      headers: {
        'Accept-Encoding': 'br, gzip, deflate',
        Accept: 'text/html,application/xhtml+xml,*/*;q=0.8',
      },
      signal: controller.signal,
    });
    const ttfbMs = Math.max(0, Math.round(performance.now() - startedAt));

    let wireBytes: number | undefined;
    if (route.maxWireBytes !== undefined) {
      wireBytes = await measureWireBytes(response, route.maxWireBytes);
    } else {
      // 取消流式响应体防止大响应缓冲 OOM 与连接池句柄泄漏
      await response.body?.cancel().catch(() => {});
    }

    const headerMap = collectHeaderMap(response.headers);
    const contentEncoding = headerMap['content-encoding'] ?? null;
    const missingRequiredHeaders = reqHeaders.filter(
      (name) => headerMap[name] === undefined || headerMap[name].trim() === '',
    );
    const missingWarnHeaders = warnHeaders.filter(
      (name) =>
        !reqHeaders.includes(name) &&
        (headerMap[name] === undefined || headerMap[name].trim() === ''),
    );

    const reasons: string[] = [];
    if (response.status !== expectStatus) {
      reasons.push(
        rimT(
          locale,
          `期望状态码 ${expectStatus}, 实际 ${response.status}`,
          `expected HTTP ${expectStatus}, got ${response.status}`,
        ),
      );
    }
    if (maxTtfbMs !== undefined && ttfbMs > maxTtfbMs) {
      reasons.push(`TTFB ${ttfbMs}ms > ${maxTtfbMs}ms`);
    }
    if (
      route.maxWireBytes !== undefined &&
      wireBytes !== undefined &&
      wireBytes > route.maxWireBytes
    ) {
      reasons.push(`wire ${wireBytes} B > ${route.maxWireBytes} B`);
    }
    if (!checkEncodingMatch(contentEncoding, expectEncoding)) {
      reasons.push(
        rimT(
          locale,
          `期望压缩编码 ${expectEncoding}, 实际 ${contentEncoding ?? '无'}`,
          `expected encoding ${expectEncoding}, got ${contentEncoding ?? 'none'}`,
        ),
      );
    }
    if (missingRequiredHeaders.length > 0) {
      reasons.push(
        rimT(
          locale,
          `缺少必需响应头: ${missingRequiredHeaders.join(', ')}`,
          `missing required headers: ${missingRequiredHeaders.join(', ')}`,
        ),
      );
    }

    return {
      url,
      path: route.path === '' ? new URL(url).pathname : route.path,
      method,
      status: response.status,
      ttfbMs,
      contentEncoding,
      ...(wireBytes !== undefined ? { wireBytes } : {}),
      headers: headerMap,
      missingRequiredHeaders,
      missingWarnHeaders,
      passed: reasons.length === 0,
      ...(reasons.length > 0 ? { failureReason: reasons.join('; ') } : {}),
    };
  } catch (error) {
    if (options.signal?.aborted === true) {
      throw new RimError(
        'CANCELLED',
        rimT(locale, 'HTTP 探测已取消', 'HTTP probe cancelled'),
      );
    }
    const ttfbMs = Math.max(0, Math.round(performance.now() - startedAt));
    const detail = sanitizeLine(
      error instanceof Error ? error.message : String(error),
    );
    return {
      url,
      path: route.path === '' ? new URL(url).pathname : route.path,
      method,
      status: 0,
      ttfbMs,
      contentEncoding: null,
      headers: {},
      missingRequiredHeaders: reqHeaders,
      missingWarnHeaders: warnHeaders,
      passed: false,
      failureReason: rimT(
        locale,
        `请求失败: ${detail}`,
        `request failed: ${detail}`,
      ),
    };
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener('abort', onParentAbort);
  }
}

/** 执行 HTTP 可用性、压缩协商、TTFB 与安全响应头门禁 */
export async function runHttpGate(options: {
  targetUrl: string;
  config: HttpGateConfig;
  timeoutMs: number;
  locale: RimLocale;
  signal?: AbortSignal;
  fetchFn?: typeof fetch;
}): Promise<HttpGateResult> {
  const startedAt = performance.now();
  const fetchFn = options.fetchFn ?? fetch;
  const cfg = options.config;
  const defaultRequire = cfg.requireSecurityHeaders ?? [];
  const defaultWarn = cfg.warnSecurityHeaders ?? DEFAULT_WARN_SECURITY_HEADERS;

  const primaryRoute: HttpRouteCheck = {
    path: '',
    method: 'GET',
    expectStatus: 200,
    ...(cfg.requireEncoding !== undefined
      ? { expectEncoding: cfg.requireEncoding }
      : {}),
    ...(cfg.maxTtfbMs !== undefined ? { maxTtfbMs: cfg.maxTtfbMs } : {}),
    ...(defaultRequire.length > 0 ? { requireHeaders: defaultRequire } : {}),
  };

  const extraRoutes = cfg.routes ?? [];
  const routesToCheck = [primaryRoute, ...extraRoutes];

  const results = await Promise.all(
    routesToCheck.map((route, idx) =>
      probeSingleRoute({
        targetUrl: options.targetUrl,
        route,
        defaultRequireHeaders: idx === 0 ? defaultRequire : [],
        defaultWarnHeaders: idx === 0 ? defaultWarn : [],
        defaultMaxTtfbMs: idx === 0 ? cfg.maxTtfbMs : undefined,
        defaultRequireEncoding: idx === 0 ? cfg.requireEncoding : undefined,
        timeoutMs: options.timeoutMs,
        locale: options.locale,
        signal: options.signal,
        fetchFn,
      }),
    ),
  );

  const elapsedMs = Math.max(0, Math.round(performance.now() - startedAt));
  const failed = results.filter((r) => !r.passed);
  const warned = results.filter((r) => r.missingWarnHeaders.length > 0);

  if (failed.length > 0) {
    return {
      status: 'fail',
      routes: results,
      elapsedMs,
      reason: failed
        .map((r) => `${r.path}: ${r.failureReason ?? 'failed'}`)
        .join(' | '),
    };
  }
  if (warned.length > 0) {
    return {
      status: 'warn',
      routes: results,
      elapsedMs,
    };
  }
  return {
    status: 'pass',
    routes: results,
    elapsedMs,
  };
}

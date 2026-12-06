/**
 * HTTP 可用性、压缩协商、TTFB 与安全响应头质量闸门 (`http-gate.ts`)。
 * 在流水线中与无头 Chrome 冷启动并发执行, 净增墙钟耗时趋近 0ms。
 */
import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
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
  locale: SiteGateLocale,
): string {
  const base = new URL(targetUrl);
  if (routePath === '' || routePath === '.') return base.href;
  if (
    /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(routePath) ||
    routePath.startsWith('//')
  ) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `安全拦截: HTTP 路由路径不可指定外部协议或跨源地址 (${routePath})`,
        `Security error: HTTP route path must be same-origin relative (${routePath})`,
      ),
    );
  }
  const resolved = new URL(routePath, base.origin);
  if (resolved.origin !== base.origin) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `安全拦截: HTTP 路由解析结果逃出目标源 (${routePath})`,
        `Security error: HTTP route resolved outside target origin (${routePath})`,
      ),
    );
  }
  return resolved.href;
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

async function probeSingleRoute(options: {
  targetUrl: string;
  route: HttpRouteCheck;
  defaultRequireHeaders: readonly string[];
  defaultWarnHeaders: readonly string[];
  defaultMaxTtfbMs?: number;
  defaultRequireEncoding?: 'br' | 'gzip' | 'any';
  timeoutMs: number;
  locale: SiteGateLocale;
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
  try {
    const response = await fetchFn(url, {
      method,
      redirect: 'follow',
      headers: {
        'Accept-Encoding': 'br, gzip, deflate',
        Accept: 'text/html,application/xhtml+xml,*/*;q=0.8',
      },
      signal: controller.signal,
    });
    const ttfbMs = Math.max(0, Math.round(performance.now() - startedAt));
    // 排空响应体防止连接池句柄泄漏
    await response.arrayBuffer().catch(() => {});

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
        sgT(
          locale,
          `期望状态码 ${expectStatus}, 实际 ${response.status}`,
          `expected HTTP ${expectStatus}, got ${response.status}`,
        ),
      );
    }
    if (maxTtfbMs !== undefined && ttfbMs > maxTtfbMs) {
      reasons.push(`TTFB ${ttfbMs}ms > ${maxTtfbMs}ms`);
    }
    if (!checkEncodingMatch(contentEncoding, expectEncoding)) {
      reasons.push(
        sgT(
          locale,
          `期望压缩编码 ${expectEncoding}, 实际 ${contentEncoding ?? '无'}`,
          `expected encoding ${expectEncoding}, got ${contentEncoding ?? 'none'}`,
        ),
      );
    }
    if (missingRequiredHeaders.length > 0) {
      reasons.push(
        sgT(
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
      headers: headerMap,
      missingRequiredHeaders,
      missingWarnHeaders,
      passed: reasons.length === 0,
      ...(reasons.length > 0 ? { failureReason: reasons.join('; ') } : {}),
    };
  } catch (error) {
    if (options.signal?.aborted === true) {
      throw new SiteGateError(
        'CANCELLED',
        sgT(locale, 'HTTP 探测已取消', 'HTTP probe cancelled'),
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
      failureReason: sgT(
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
  locale: SiteGateLocale;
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

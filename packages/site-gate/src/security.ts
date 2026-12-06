/**
 * `@iyowei/site-gate` 带 SSRF IP 钉选与线缆字节计量的安全 HTTP 客户端 (`security.ts`)。
 */
import {
  type IncomingHttpHeaders,
  type IncomingMessage,
  request as httpRequest,
} from 'node:http';
import { request as httpsRequest } from 'node:https';
import { isIP } from 'node:net';
import { brotliDecompressSync, gunzipSync, inflateSync } from 'node:zlib';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import { assertSafeHttpUrl } from './runtime.ts';
import { type ResolvedHostPin, resolveAndPinHost } from './security-ip.ts';

export {
  type IpClass,
  LifecycleGuard,
  type ResolvedHostPin,
  buildSanitizedChildEnv,
  classifyIpAddress,
  escapeHtml,
  isLoopbackIp,
  isLoopbackTarget,
  isPrivateOrReservedIp,
  resolveAndPinHost,
  toSafeHostSlug,
} from './security-ip.ts';

/** 解压响应体硬上限 (4 MiB, 防 zip-bomb 内存耗尽) */
export const MAX_DECOMPRESSED_BODY_BYTES = 4 * 1024 * 1024;
/** 单次 HTTP 探测接收线缆字节硬上限 (4 MiB) */
export const MAX_WIRE_BODY_BYTES = 4 * 1024 * 1024;
/** 手动重定向最大跳数 */
export const MAX_REDIRECT_HOPS = 5;

export interface PinnedHttpResponse {
  readonly url: string;
  readonly finalUrl: string;
  readonly redirectChain: readonly string[];
  readonly status: number;
  readonly headers: Readonly<Record<string, string>>;
  readonly linkHeaders: readonly string[];
  readonly wireBytes: number;
  readonly contentEncoding: string | null;
  readonly ttfbMs: number;
  readonly rawBody: Buffer;
}

function normalizeNodeHeaders(raw: IncomingHttpHeaders): {
  headers: Record<string, string>;
  linkHeaders: string[];
} {
  const headers: Record<string, string> = {};
  const linkHeaders: string[] = [];
  for (const [key, val] of Object.entries(raw)) {
    if (val === undefined) continue;
    const lower = key.toLowerCase();
    if (Array.isArray(val)) {
      headers[lower] = val.join(', ');
      if (lower === 'link') linkHeaders.push(...val);
    } else {
      headers[lower] = val;
      if (lower === 'link') linkHeaders.push(val);
    }
  }
  return { headers, linkHeaders };
}

/** 解压 HTTP 响应体 (带严格 4 MiB 解压上限防 zip-bomb OOM) */
export function decompressBodySafe(
  rawBody: Buffer,
  contentEncoding: string | null,
  maxBytes: number = MAX_DECOMPRESSED_BODY_BYTES,
): Buffer {
  if (rawBody.length === 0) return rawBody;
  const enc = (contentEncoding ?? '').trim().toLowerCase();
  try {
    if (enc === 'br') {
      return brotliDecompressSync(rawBody, { maxOutputLength: maxBytes });
    }
    if (enc === 'gzip' || enc === 'x-gzip') {
      return gunzipSync(rawBody, { maxOutputLength: maxBytes });
    }
    if (enc === 'deflate') {
      return inflateSync(rawBody, { maxOutputLength: maxBytes });
    }
    return rawBody.subarray(0, maxBytes);
  } catch {
    return rawBody.subarray(0, maxBytes);
  }
}

function resolveUrlPort(parsedUrl: URL, isHttps: boolean): number {
  if (parsedUrl.port !== '') return Number(parsedUrl.port);
  return isHttps ? 443 : 80;
}

async function singlePinnedRequest(options: {
  readonly parsedUrl: URL;
  readonly pin: ResolvedHostPin;
  readonly method: 'GET' | 'HEAD';
  readonly headers: Readonly<Record<string, string>>;
  readonly timeoutMs: number;
  readonly readBody: boolean;
  readonly maxWireBytes: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<PinnedHttpResponse> {
  const { parsedUrl, pin, method, headers, timeoutMs, readBody, maxWireBytes } =
    options;
  const isHttps = parsedUrl.protocol === 'https:';
  const reqFn = isHttps ? httpsRequest : httpRequest;
  const cleanHost = parsedUrl.hostname.replace(/^\[|\]$/g, '');
  const startedAt = performance.now();

  return await new Promise<PinnedHttpResponse>(
    (resolvePromise, rejectPromise) => {
      let settled = false;
      const finish = (fn: () => void): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        options.signal?.removeEventListener('abort', onAbort);
        fn();
      };

      const customLookup = (
        _hostname: string,
        opts: unknown,
        cb: (
          err: NodeJS.ErrnoException | null,
          address: string | Array<{ address: string; family: number }>,
          family?: number,
        ) => void,
      ): void => {
        const wantAll =
          typeof opts === 'object' &&
          opts !== null &&
          (opts as { all?: boolean }).all === true;
        if (wantAll) {
          cb(null, [{ address: pin.address, family: pin.family }]);
        } else {
          cb(null, pin.address, pin.family);
        }
      };

      const req = reqFn(
        {
          protocol: parsedUrl.protocol,
          hostname: cleanHost,
          port: resolveUrlPort(parsedUrl, isHttps),
          path: `${parsedUrl.pathname}${parsedUrl.search}`,
          method,
          headers: { Host: parsedUrl.host, ...headers },
          lookup: customLookup as never,
          ...(isHttps && isIP(cleanHost) === 0
            ? { servername: cleanHost }
            : {}),
        },
        (res: IncomingMessage) => {
          const ttfbMs = Math.max(0, Math.round(performance.now() - startedAt));
          const { headers: normHeaders, linkHeaders } = normalizeNodeHeaders(
            res.headers,
          );
          const contentEncoding = normHeaders['content-encoding'] ?? null;
          const status = res.statusCode ?? 0;
          const isRedirectResp =
            status >= 300 &&
            status < 400 &&
            typeof normHeaders.location === 'string' &&
            normHeaders.location.trim() !== '';
          const makeResp = (
            wireBytes: number,
            rawBody: Buffer,
          ): PinnedHttpResponse => ({
            url: parsedUrl.href,
            finalUrl: parsedUrl.href,
            redirectChain: [],
            status,
            headers: normHeaders,
            linkHeaders,
            wireBytes,
            contentEncoding,
            ttfbMs,
            rawBody,
          });
          if (
            !readBody ||
            method === 'HEAD' ||
            status === 304 ||
            isRedirectResp
          ) {
            res.resume();
            res.once('end', () =>
              finish(() => resolvePromise(makeResp(0, Buffer.alloc(0)))),
            );
            res.once('error', (err) => finish(() => rejectPromise(err)));
            return;
          }

          const chunks: Buffer[] = [];
          let wireBytes = 0;
          let storedBytes = 0;
          const hardWireAbortBytes = Math.max(maxWireBytes * 2, 1024 * 1024);
          let abortedForSize = false;
          const concatChunks = (): Buffer =>
            chunks.length > 0 ? Buffer.concat(chunks) : Buffer.alloc(0);
          res.on('data', (chunk: Buffer | string) => {
            if (abortedForSize) return;
            const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
            wireBytes += buf.byteLength;
            if (storedBytes < maxWireBytes) {
              const room = maxWireBytes - storedBytes;
              chunks.push(buf.byteLength <= room ? buf : buf.subarray(0, room));
              storedBytes += Math.min(buf.byteLength, room);
            }
            if (wireBytes > hardWireAbortBytes) {
              abortedForSize = true;
              res.destroy();
              finish(() => resolvePromise(makeResp(wireBytes, concatChunks())));
            }
          });
          res.once('end', () =>
            finish(() => resolvePromise(makeResp(wireBytes, concatChunks()))),
          );
          res.once('error', (err) => {
            if (!abortedForSize) finish(() => rejectPromise(err));
          });
        },
      );

      const onAbort = (): void => {
        req.destroy();
        finish(() =>
          rejectPromise(
            new SiteGateError(
              'CANCELLED',
              sgT(options.locale, 'HTTP 探测已取消', 'HTTP probe cancelled'),
            ),
          ),
        );
      };
      if (options.signal?.aborted === true) {
        onAbort();
        return;
      }
      options.signal?.addEventListener('abort', onAbort, { once: true });

      const timer = setTimeout(() => {
        req.destroy();
        finish(() =>
          rejectPromise(new Error(`Request timed out after ${timeoutMs}ms`)),
        );
      }, timeoutMs);

      req.once('error', (err) => finish(() => rejectPromise(err)));
      req.end();
    },
  );
}

async function readCappedFetchBody(
  res: Response,
  maxWireBytes: number,
): Promise<Buffer> {
  if (res.body === null) {
    const ab = await res.arrayBuffer();
    return Buffer.from(ab.slice(0, maxWireBytes));
  }
  const reader = res.body.getReader();
  const chunks: Uint8Array[] = [];
  let collected = 0;
  try {
    while (collected < maxWireBytes) {
      const { done, value } = await reader.read();
      if (done || value === undefined) break;
      const room = maxWireBytes - collected;
      chunks.push(value.byteLength <= room ? value : value.subarray(0, room));
      collected += Math.min(value.byteLength, room);
    }
  } finally {
    await reader.cancel().catch(() => {});
  }
  return chunks.length > 0 ? Buffer.concat(chunks) : Buffer.alloc(0);
}

async function singleFetchStubRequest(options: {
  readonly fetchFn: typeof fetch;
  readonly originalUrl: string;
  readonly currentUrl: URL;
  readonly redirectChain: readonly string[];
  readonly method: 'GET' | 'HEAD';
  readonly headers: Readonly<Record<string, string>>;
  readonly timeoutMs: number;
  readonly readBody: boolean;
  readonly maxWireBytes: number;
  readonly signal?: AbortSignal;
}): Promise<PinnedHttpResponse> {
  const ctrl = new AbortController();
  const onParent = (): void => ctrl.abort();
  options.signal?.addEventListener('abort', onParent, { once: true });
  const timer = setTimeout(() => ctrl.abort(), options.timeoutMs);
  const started = performance.now();
  try {
    const res = await options.fetchFn(options.currentUrl.href, {
      method: options.method,
      headers: options.headers,
      redirect: 'manual',
      signal: ctrl.signal,
    });
    const ttfbMs = Math.max(0, Math.round(performance.now() - started));
    const headerMap: Record<string, string> = {};
    const linkHeaders: string[] = [];
    for (const [k, v] of res.headers.entries()) {
      const lk = k.toLowerCase();
      headerMap[lk] = v;
      if (lk === 'link') linkHeaders.push(v);
    }
    let buf: Buffer = Buffer.alloc(0);
    const isRedir =
      res.status >= 300 &&
      res.status < 400 &&
      typeof headerMap.location === 'string' &&
      headerMap.location.trim() !== '';
    if (
      options.readBody &&
      options.method !== 'HEAD' &&
      res.status !== 304 &&
      !isRedir
    ) {
      buf = await readCappedFetchBody(res, options.maxWireBytes);
    } else {
      await res.body?.cancel().catch(() => {});
    }
    const clHeader = headerMap['content-length'];
    const clNum = clHeader !== undefined ? Number(clHeader) : Number.NaN;
    const wireBytes =
      Number.isFinite(clNum) && clNum >= 0 ? clNum : buf.byteLength;
    return {
      url: options.originalUrl,
      finalUrl: options.currentUrl.href,
      redirectChain: [...options.redirectChain],
      status: res.status,
      headers: headerMap,
      linkHeaders,
      wireBytes,
      contentEncoding: headerMap['content-encoding'] ?? null,
      ttfbMs,
      rawBody: buf,
    };
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener('abort', onParent);
  }
}

/**
 * 带 SSRF 防护、DNS IP 钉选、逐跳手动重定向校验与精确线缆字节统计的 HTTP 客户端。
 */
export async function ssrfHttpRequest(options: {
  readonly url: string;
  readonly method?: 'GET' | 'HEAD';
  readonly headers?: Readonly<Record<string, string>>;
  readonly allowLoopback: boolean;
  readonly followRedirects?: boolean;
  readonly maxRedirects?: number;
  readonly timeoutMs?: number;
  readonly readBody?: boolean;
  readonly maxWireBytes?: number;
  readonly locale?: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly lookupFn?: (
    hostname: string,
  ) => Promise<
    ReadonlyArray<{ readonly address: string; readonly family: number }>
  >;
}): Promise<PinnedHttpResponse> {
  const locale = options.locale ?? 'zh';
  const method = options.method ?? 'GET';
  const headers = options.headers ?? {};
  const followRedirects = options.followRedirects !== false;
  const maxRedirects = options.maxRedirects ?? MAX_REDIRECT_HOPS;
  const timeoutMs = options.timeoutMs ?? 15_000;
  const readBody = options.readBody !== false;
  const maxWireBytes = options.maxWireBytes ?? MAX_WIRE_BODY_BYTES;

  const initialParsed = assertSafeHttpUrl(options.url, locale);
  const redirectChain: string[] = [];
  let currentUrl = initialParsed;

  for (let hop = 0; hop <= maxRedirects; hop += 1) {
    if (options.signal?.aborted === true) {
      throw new SiteGateError(
        'CANCELLED',
        sgT(locale, 'HTTP 探测已取消', 'HTTP probe cancelled'),
      );
    }

    let response: PinnedHttpResponse;
    if (options.fetchFn !== undefined) {
      response = await singleFetchStubRequest({
        fetchFn: options.fetchFn,
        originalUrl: options.url,
        currentUrl,
        redirectChain,
        method,
        headers,
        timeoutMs,
        readBody,
        maxWireBytes,
        signal: options.signal,
      });
    } else {
      const pin = await resolveAndPinHost({
        hostname: currentUrl.hostname,
        allowLoopback: options.allowLoopback,
        locale,
        lookupFn: options.lookupFn,
      });
      response = await singlePinnedRequest({
        parsedUrl: currentUrl,
        pin,
        method,
        headers,
        timeoutMs,
        readBody,
        maxWireBytes,
        locale,
        signal: options.signal,
      });
    }

    const isRedirect =
      response.status >= 300 &&
      response.status < 400 &&
      typeof response.headers.location === 'string' &&
      response.headers.location.trim() !== '';

    if (!followRedirects || !isRedirect) {
      return {
        ...response,
        url: options.url,
        finalUrl: currentUrl.href,
        redirectChain: [...redirectChain],
      };
    }

    if (hop === maxRedirects) {
      throw new SiteGateError(
        'TARGET_UNREACHABLE',
        sgT(
          locale,
          `超过最大重定向跳数 (${maxRedirects})`,
          `Maximum redirect hops exceeded (${maxRedirects})`,
        ),
      );
    }

    let nextUrl: URL;
    try {
      nextUrl = new URL(response.headers.location!, currentUrl);
    } catch {
      throw new SiteGateError(
        'SSRF_BLOCKED',
        sgT(
          locale,
          `重定向 Location 非法: ${response.headers.location}`,
          `Invalid redirect Location: ${response.headers.location}`,
        ),
      );
    }
    assertSafeHttpUrl(nextUrl.href, locale);
    redirectChain.push(nextUrl.href);
    currentUrl = nextUrl;
  }

  throw new SiteGateError(
    'TARGET_UNREACHABLE',
    sgT(locale, '超过最大重定向跳数', 'Maximum redirect hops exceeded'),
  );
}

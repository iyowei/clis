/**
 * `quality` 探针内置全量链接/重定向链/跨页与页内 `#anchor` 及外链并发探测引擎 (`probe-quality-links.ts`)。
 * 零外部二进制依赖 (无需安装 `lychee`), 跨源外链强制 `allowLoopback: false` SSRF 钉选 + 每域名限并发 2。
 */
import { SiteGateError, isSiteGateError } from './errors.ts';
import { scanHtmlResources } from './html-scan.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { runExternalJsonTool } from './probe-quality-adapters.ts';
import {
  type LinkCheckRecord,
  appendLinkSummaries,
  hasDomAnchor,
  partitionScannedLinks,
} from './probe-quality-link-eval.ts';
import { decompressBodySafe, ssrfHttpRequest } from './security.ts';
import type { ProbeFinding, QualityProbeConfig } from './types.ts';

export { type LinkCheckRecord, runExternalJsonTool };

const BOT_GUARD_STATUSES = new Set([403, 429, 999]);

function hostKeyOf(rawUrl: string): string {
  try {
    return new URL(rawUrl).host.toLowerCase();
  } catch {
    return 'unknown';
  }
}

async function runHostBoundedPool<T, R>(
  items: readonly T[],
  limit: number,
  perHostLimit: number,
  hostOf: (item: T) => string,
  worker: (item: T) => Promise<R>,
): Promise<R[]> {
  const results: R[] = Array.from({ length: items.length });
  const pending = items.map((item, idx) => ({ item, idx, host: hostOf(item) }));
  const inFlightByHost = new Map<string, number>();

  const takeNext = (): { item: T; idx: number; host: string } | undefined => {
    for (let i = 0; i < pending.length; i += 1) {
      const entry = pending[i]!;
      const active = inFlightByHost.get(entry.host) ?? 0;
      if (active < perHostLimit) {
        pending.splice(i, 1);
        inFlightByHost.set(entry.host, active + 1);
        return entry;
      }
    }
    return undefined;
  };

  const waiters: Array<() => void> = [];
  const notify = (): void => {
    while (waiters.length > 0) waiters.shift()?.();
  };

  const runners = Array.from(
    { length: Math.min(limit, items.length) },
    async () => {
      while (pending.length > 0) {
        const next = takeNext();
        if (next === undefined) {
          await new Promise<void>((res) => waiters.push(res));
          continue;
        }
        try {
          results[next.idx] = await worker(next.item);
        } finally {
          const prev = inFlightByHost.get(next.host) ?? 1;
          if (prev <= 1) inFlightByHost.delete(next.host);
          else inFlightByHost.set(next.host, prev - 1);
          notify();
        }
      }
    },
  );
  await Promise.all(runners);
  return results;
}

function collectMissingCrossPageAnchors(options: {
  readonly itemUrl: string;
  readonly finalUrl: string;
  readonly contentType: string;
  readonly rawBody: Buffer;
  readonly contentEncoding: string | null;
  readonly hashes: readonly string[];
}): string[] {
  const ct = options.contentType.toLowerCase();
  if (ct !== '' && !ct.includes('html') && !ct.includes('xml')) return [];
  const pageHtml = decompressBodySafe(
    options.rawBody,
    options.contentEncoding,
  ).toString('utf8');
  const targetScan = scanHtmlResources(pageHtml, options.finalUrl);
  const pathLabel = new URL(options.itemUrl).pathname;
  const missing: string[] = [];
  for (const h of options.hashes) {
    if (!hasDomAnchor(targetScan.domIds, h)) missing.push(`${pathLabel}#${h}`);
  }
  return missing;
}

async function checkSingleUrl(options: {
  readonly item: { url: string; kind: string; hashes?: readonly string[] };
  readonly scope: 'same-origin' | 'external';
  readonly allowLoopback: boolean;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<{ record: LinkCheckRecord; missingAnchors: string[] }> {
  const { item, scope, timeoutMs, locale, signal, fetchFn } = options;
  const allowLoopback = scope === 'same-origin' ? options.allowLoopback : false;
  const needHtmlForHashes =
    scope === 'same-origin' && (item.hashes?.length ?? 0) > 0;
  const baseHeaders: Record<string, string> = {
    'Accept-Encoding': 'br, gzip',
    'User-Agent': 'site-gate-link-check/0.1',
  };

  try {
    let res = await ssrfHttpRequest({
      url: item.url,
      method: needHtmlForHashes ? 'GET' : 'HEAD',
      headers: baseHeaders,
      allowLoopback,
      followRedirects: true,
      timeoutMs,
      readBody: needHtmlForHashes,
      locale,
      signal,
      fetchFn,
    });
    if (
      !needHtmlForHashes &&
      (res.status === 405 ||
        res.status === 501 ||
        (scope === 'external' && res.status === 403))
    ) {
      res = await ssrfHttpRequest({
        url: item.url,
        method: 'GET',
        headers: baseHeaders,
        allowLoopback,
        followRedirects: true,
        timeoutMs,
        readBody: false,
        locale,
        signal,
        fetchFn,
      });
    }

    const ok = res.status >= 200 && res.status < 300;
    const rateLimited =
      scope === 'external' && BOT_GUARD_STATUSES.has(res.status);
    const missingAnchors =
      ok && needHtmlForHashes && item.hashes !== undefined
        ? collectMissingCrossPageAnchors({
            itemUrl: item.url,
            finalUrl: res.finalUrl,
            contentType: res.headers['content-type'] ?? '',
            rawBody: res.rawBody,
            contentEncoding: res.contentEncoding,
            hashes: item.hashes,
          })
        : [];

    return {
      record: {
        url: item.url,
        kind: item.kind,
        scope,
        status: res.status,
        redirectHops: res.redirectChain.length,
        ok: ok || rateLimited,
        ...(rateLimited
          ? {
              rateLimited: true,
              reason: `HTTP ${res.status} (bot-guard/rate-limit)`,
            }
          : {}),
        ...(!ok && !rateLimited ? { reason: `HTTP ${res.status}` } : {}),
      },
      missingAnchors,
    };
  } catch (error) {
    if (
      signal?.aborted === true ||
      (isSiteGateError(error) && error.code === 'CANCELLED')
    ) {
      throw new SiteGateError(
        'CANCELLED',
        sgT(locale, '链接扫描已取消', 'Link scan cancelled'),
      );
    }
    return {
      record: {
        url: item.url,
        kind: item.kind,
        scope,
        status: 0,
        redirectHops: 0,
        ok: false,
        reason: sanitizeLine(
          error instanceof Error ? error.message : String(error),
        ),
      },
      missingAnchors: [],
    };
  }
}

/** 扫描 HTML 中的页内/跨页锚点、同源资源与可选跨源外链可用性 (零外依内置引擎) */
export async function scanAndVerifyHtmlLinks(options: {
  readonly html: string;
  readonly targetUrl: string;
  readonly linkHeaders: readonly string[];
  readonly allowLoopback: boolean;
  readonly qualityConfig: QualityProbeConfig;
  readonly checkExternalLinks?: boolean;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly findings: ProbeFinding[];
}): Promise<{
  linkChecks: LinkCheckRecord[];
  externalLinkChecks: LinkCheckRecord[];
  brokenAnchors: string[];
}> {
  const { html, targetUrl, linkHeaders, qualityConfig, locale, findings } =
    options;
  const linkChecks: LinkCheckRecord[] = [];
  const externalLinkChecks: LinkCheckRecord[] = [];
  const brokenAnchors: string[] = [];
  if (html === '') {
    return { linkChecks, externalLinkChecks, brokenAnchors };
  }

  const scan = scanHtmlResources(html, targetUrl, linkHeaders);
  const seenInPageAnchors = new Set<string>();
  if (qualityConfig.checkAnchors !== false) {
    for (const anchor of scan.hashAnchors) {
      if (seenInPageAnchors.has(anchor)) continue;
      seenInPageAnchors.add(anchor);
      if (!hasDomAnchor(scan.domIds, anchor)) brokenAnchors.push(`#${anchor}`);
    }
  }

  const { sameOriginTargets, externalTargets } = partitionScannedLinks({
    scan,
    targetUrl,
    qualityConfig,
    seenInPageAnchors,
    brokenAnchors,
  });

  let checkedCrossPageAnchorCount = 0;
  const perReqTimeout = Math.min(options.timeoutMs, 8_000);
  if (qualityConfig.checkLinks !== false) {
    for (const t of sameOriginTargets) {
      checkedCrossPageAnchorCount += t.hashes.length;
    }
    const checkedSameOrigin = await runHostBoundedPool(
      sameOriginTargets,
      6,
      6,
      (item) => hostKeyOf(item.url),
      (item) =>
        checkSingleUrl({
          item,
          scope: 'same-origin',
          allowLoopback: options.allowLoopback,
          timeoutMs: perReqTimeout,
          locale,
          signal: options.signal,
          fetchFn: options.fetchFn,
        }),
    );
    for (const r of checkedSameOrigin) {
      linkChecks.push(r.record);
      for (const ma of r.missingAnchors) brokenAnchors.push(ma);
    }
  }

  const wantExternal =
    qualityConfig.checkLinks !== false &&
    qualityConfig.checkExternalLinks !== false &&
    (options.checkExternalLinks === true ||
      qualityConfig.checkExternalLinks === true);
  if (wantExternal && externalTargets.length > 0) {
    const checkedExternal = await runHostBoundedPool(
      externalTargets,
      6,
      2,
      (item) => hostKeyOf(item.url),
      (item) =>
        checkSingleUrl({
          item,
          scope: 'external',
          allowLoopback: false,
          timeoutMs: perReqTimeout,
          locale,
          signal: options.signal,
          fetchFn: options.fetchFn,
        }),
    );
    for (const r of checkedExternal) externalLinkChecks.push(r.record);
  }

  appendLinkSummaries({
    linkChecks,
    externalLinkChecks,
    brokenAnchors,
    seenInPageAnchorCount: seenInPageAnchors.size,
    checkedCrossPageAnchorCount,
    checkLinks: qualityConfig.checkLinks !== false,
    checkAnchors: qualityConfig.checkAnchors !== false,
    locale,
    findings,
  });

  return { linkChecks, externalLinkChecks, brokenAnchors };
}

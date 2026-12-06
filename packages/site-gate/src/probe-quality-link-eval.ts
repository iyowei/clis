/**
 * 链接扫描纯函数分区与结果摘要模块 (`probe-quality-link-eval.ts`)。
 */
import type { HtmlScanResult } from './html-scan.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import type { ProbeFinding, QualityProbeConfig } from './types.ts';

export interface LinkCheckRecord {
  readonly url: string;
  readonly kind: string;
  readonly scope: 'same-origin' | 'external';
  readonly status: number;
  readonly redirectHops: number;
  readonly ok: boolean;
  readonly rateLimited?: boolean;
  readonly reason?: string;
}

export interface SameOriginTarget {
  readonly url: string;
  readonly kind: string;
  readonly hashes: string[];
}

export function hasDomAnchor(
  domIds: ReadonlySet<string>,
  anchor: string,
): boolean {
  if (domIds.has(anchor)) return true;
  try {
    return domIds.has(decodeURIComponent(anchor));
  } catch {
    return false;
  }
}

export function partitionScannedLinks(options: {
  readonly scan: HtmlScanResult;
  readonly targetUrl: string;
  readonly qualityConfig: QualityProbeConfig;
  readonly seenInPageAnchors: Set<string>;
  readonly brokenAnchors: string[];
}): {
  sameOriginTargets: SameOriginTarget[];
  externalTargets: Array<{ url: string; kind: string }>;
} {
  const { scan, qualityConfig, seenInPageAnchors, brokenAnchors } = options;
  const parsedTarget = new URL(options.targetUrl);
  parsedTarget.hash = '';
  const targetCleanUrl = parsedTarget.href;
  const origin = parsedTarget.origin;
  const checkAnchors = qualityConfig.checkAnchors !== false;
  const maxSameOrigin = Math.min(qualityConfig.maxLinks ?? 40, 200);
  const maxExternal = Math.min(qualityConfig.maxExternalLinks ?? 30, 100);

  const sameOriginTargets: SameOriginTarget[] = [];
  const sameOriginMap = new Map<string, SameOriginTarget>();
  const externalTargets: Array<{ url: string; kind: string }> = [];
  const seenExternal = new Set<string>();

  for (const item of scan.links) {
    const cleanUrl = item.resolvedUrl.split('#')[0]!;
    let parsed: URL;
    try {
      parsed = new URL(cleanUrl);
    } catch {
      continue;
    }
    const validHash =
      checkAnchors &&
      item.hash !== undefined &&
      item.hash !== '' &&
      item.hash.toLowerCase() !== 'top'
        ? item.hash
        : null;

    if (parsed.origin !== origin) {
      if (!seenExternal.has(cleanUrl) && externalTargets.length < maxExternal) {
        seenExternal.add(cleanUrl);
        externalTargets.push({ url: cleanUrl, kind: item.kind });
      }
      continue;
    }
    if (cleanUrl === targetCleanUrl) {
      if (validHash !== null && !seenInPageAnchors.has(validHash)) {
        seenInPageAnchors.add(validHash);
        if (!hasDomAnchor(scan.domIds, validHash)) {
          brokenAnchors.push(`#${validHash}`);
        }
      }
      continue;
    }
    const existing = sameOriginMap.get(cleanUrl);
    if (existing !== undefined) {
      if (validHash !== null && !existing.hashes.includes(validHash)) {
        existing.hashes.push(validHash);
      }
      continue;
    }
    if (sameOriginTargets.length >= maxSameOrigin) continue;
    const entry: SameOriginTarget = {
      url: cleanUrl,
      kind: item.kind,
      hashes: validHash !== null ? [validHash] : [],
    };
    sameOriginMap.set(cleanUrl, entry);
    sameOriginTargets.push(entry);
  }

  return { sameOriginTargets, externalTargets };
}

export function appendLinkSummaries(options: {
  readonly linkChecks: readonly LinkCheckRecord[];
  readonly externalLinkChecks: readonly LinkCheckRecord[];
  readonly brokenAnchors: readonly string[];
  readonly seenInPageAnchorCount: number;
  readonly checkedCrossPageAnchorCount?: number;
  readonly checkLinks: boolean;
  readonly checkAnchors: boolean;
  readonly locale: SiteGateLocale;
  readonly findings: ProbeFinding[];
}): void {
  const {
    linkChecks,
    externalLinkChecks,
    brokenAnchors,
    seenInPageAnchorCount,
    checkedCrossPageAnchorCount = 0,
    locale,
    findings,
  } = options;
  const totalCheckedAnchors =
    seenInPageAnchorCount + checkedCrossPageAnchorCount;

  if (options.checkLinks) {
    const deadLinks = linkChecks.filter((l) => !l.ok);
    const longRedirects = linkChecks.filter((l) => l.redirectHops > 2);
    if (deadLinks.length > 0) {
      findings.push({
        id: 'quality:dead-links',
        probe: 'quality',
        status: 'FAIL',
        title: sgT(
          locale,
          `检出 ${deadLinks.length} 条死链/不可用同源资源`,
          `Detected ${deadLinks.length} dead same-origin link(s)/asset(s)`,
        ),
        detail: deadLinks
          .slice(0, 5)
          .map((d) => `${d.url} (${d.reason ?? d.status})`)
          .join('; '),
        value: deadLinks.length,
      });
    } else {
      findings.push({
        id: 'quality:links',
        probe: 'quality',
        status: 'PASS',
        title: sgT(
          locale,
          `同源链接与资源健康 (${linkChecks.length} 项零死链)`,
          `Same-origin links & assets healthy (${linkChecks.length} checked, 0 dead)`,
        ),
        value: linkChecks.length,
      });
    }
    if (longRedirects.length > 0) {
      findings.push({
        id: 'quality:redirect-chain',
        probe: 'quality',
        status: 'WARN',
        title: sgT(
          locale,
          `发现 ${longRedirects.length} 条过长重定向链 (>2 跳)`,
          `Detected ${longRedirects.length} long redirect chain(s) (>2 hops)`,
        ),
        value: longRedirects.length,
      });
    }
  }

  if (options.checkAnchors) {
    if (brokenAnchors.length > 0) {
      findings.push({
        id: 'quality:broken-anchors',
        probe: 'quality',
        status: 'WARN',
        title: sgT(
          locale,
          `发现 ${brokenAnchors.length} 个失效锚点: ${brokenAnchors.slice(0, 5).join(', ')}`,
          `Found ${brokenAnchors.length} broken anchor(s): ${brokenAnchors.slice(0, 5).join(', ')}`,
        ),
        value: brokenAnchors.length,
      });
    } else if (totalCheckedAnchors > 0) {
      findings.push({
        id: 'quality:anchors',
        probe: 'quality',
        status: 'PASS',
        title: sgT(
          locale,
          `锚点校验通过 (${totalCheckedAnchors} 项)`,
          `Anchors verified (${totalCheckedAnchors} unique)`,
        ),
        value: totalCheckedAnchors,
      });
    }
  }

  if (externalLinkChecks.length > 0) {
    const deadExternal = externalLinkChecks.filter((l) => !l.ok);
    const rateLimitedCount = externalLinkChecks.filter(
      (l) => l.rateLimited === true,
    ).length;
    if (deadExternal.length > 0) {
      findings.push({
        id: 'quality:external-dead-links',
        probe: 'quality',
        status: 'WARN',
        title: sgT(
          locale,
          `内置外链扫描检出 ${deadExternal.length}/${externalLinkChecks.length} 条异常外链`,
          `Built-in external link check found ${deadExternal.length}/${externalLinkChecks.length} broken link(s)`,
        ),
        detail: deadExternal
          .slice(0, 5)
          .map((d) => `${d.url} (${d.reason ?? d.status})`)
          .join('; '),
        value: deadExternal.length,
      });
    } else {
      const rlNote =
        rateLimitedCount > 0
          ? sgT(
              locale,
              `, ${rateLimitedCount} 条受反爬/限流保护`,
              `, ${rateLimitedCount} bot-guarded/rate-limited`,
            )
          : '';
      findings.push({
        id: 'quality:external-links',
        probe: 'quality',
        status: 'PASS',
        title: sgT(
          locale,
          `内置跨源外链健康 (${externalLinkChecks.length} 项零死链${rlNote})`,
          `Built-in external links healthy (${externalLinkChecks.length} checked, 0 dead${rlNote})`,
        ),
        value: externalLinkChecks.length,
      });
    }
  }
}

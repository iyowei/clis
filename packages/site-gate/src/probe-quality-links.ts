/**
 * `quality` 探针子模块 (`probe-quality-links.ts`):
 * 内置零外依同源死链/重定向链/页内 `#anchor` 扫描与可选 `lychee`/`axe` 外部适配器。
 */
import { spawn } from 'node:child_process';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import { SiteGateError, isSiteGateError } from './errors.ts';
import { scanHtmlResources } from './html-scan.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { resolveAbsoluteFromPath, waitWithTimeout } from './runtime.ts';
import { buildSanitizedChildEnv, ssrfHttpRequest } from './security.ts';
import type { ProbeFinding, QualityProbeConfig } from './types.ts';

export interface LinkCheckRecord {
  readonly url: string;
  readonly kind: string;
  readonly status: number;
  readonly redirectHops: number;
  readonly ok: boolean;
  readonly reason?: string;
}

async function runConcurrentPool<T, R>(
  items: readonly T[],
  limit: number,
  worker: (item: T) => Promise<R>,
): Promise<R[]> {
  const results: R[] = Array.from({ length: items.length });
  let cursor = 0;
  const workers = Array.from(
    { length: Math.min(limit, items.length) },
    async () => {
      while (cursor < items.length) {
        const idx = cursor;
        cursor += 1;
        results[idx] = await worker(items[idx]!);
      }
    },
  );
  await Promise.all(workers);
  return results;
}

async function checkSingleSameOriginUrl(options: {
  readonly item: { url: string; kind: string };
  readonly allowLoopback: boolean;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<LinkCheckRecord> {
  const { item, allowLoopback, timeoutMs, locale, signal, fetchFn } = options;
  try {
    let res = await ssrfHttpRequest({
      url: item.url,
      method: 'HEAD',
      headers: { 'Accept-Encoding': 'br, gzip' },
      allowLoopback,
      followRedirects: true,
      timeoutMs,
      readBody: false,
      locale,
      signal,
      fetchFn,
    });
    if (res.status === 405 || res.status === 501) {
      res = await ssrfHttpRequest({
        url: item.url,
        method: 'GET',
        headers: { 'Accept-Encoding': 'br, gzip' },
        allowLoopback,
        followRedirects: true,
        timeoutMs,
        readBody: false,
        locale,
        signal,
        fetchFn,
      });
    }
    const ok = res.status >= 200 && res.status < 400;
    return {
      url: item.url,
      kind: item.kind,
      status: res.status,
      redirectHops: res.redirectChain.length,
      ok,
      ...(!ok ? { reason: `HTTP ${res.status}` } : {}),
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
      url: item.url,
      kind: item.kind,
      status: 0,
      redirectHops: 0,
      ok: false,
      reason: sanitizeLine(
        error instanceof Error ? error.message : String(error),
      ),
    };
  }
}

/** 扫描 HTML 中的页内锚点与同源链接/资源可用性 (零外依默认实现) */
export async function scanAndVerifyHtmlLinks(options: {
  readonly html: string;
  readonly targetUrl: string;
  readonly linkHeaders: readonly string[];
  readonly allowLoopback: boolean;
  readonly qualityConfig: QualityProbeConfig;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
  readonly findings: ProbeFinding[];
}): Promise<{ linkChecks: LinkCheckRecord[]; brokenAnchors: string[] }> {
  const { html, targetUrl, linkHeaders, qualityConfig, locale, findings } =
    options;
  const linkChecks: LinkCheckRecord[] = [];
  const brokenAnchors: string[] = [];
  if (html === '') return { linkChecks, brokenAnchors };

  const scan = scanHtmlResources(html, targetUrl, linkHeaders);

  if (qualityConfig.checkAnchors !== false) {
    const seenAnchors = new Set<string>();
    for (const anchor of scan.hashAnchors) {
      if (seenAnchors.has(anchor)) continue;
      seenAnchors.add(anchor);
      let decoded = anchor;
      try {
        decoded = decodeURIComponent(anchor);
      } catch {
        // 保留原锚点
      }
      if (!scan.domIds.has(anchor) && !scan.domIds.has(decoded)) {
        brokenAnchors.push(`#${anchor}`);
      }
    }
    if (brokenAnchors.length > 0) {
      findings.push({
        id: 'quality:broken-anchors',
        probe: 'quality',
        status: 'WARN',
        title: sgT(
          locale,
          `发现 ${brokenAnchors.length} 个页内失效锚点: ${brokenAnchors.slice(0, 5).join(', ')}`,
          `Found ${brokenAnchors.length} broken in-page anchor(s): ${brokenAnchors.slice(0, 5).join(', ')}`,
        ),
        value: brokenAnchors.length,
      });
    } else if (scan.hashAnchors.length > 0) {
      findings.push({
        id: 'quality:anchors',
        probe: 'quality',
        status: 'PASS',
        title: sgT(
          locale,
          `页内锚点校验通过 (${seenAnchors.size} 项)`,
          `In-page anchors verified (${seenAnchors.size} unique)`,
        ),
        value: seenAnchors.size,
      });
    }
  }

  if (qualityConfig.checkLinks !== false) {
    const origin = new URL(targetUrl).origin;
    const maxLinks = Math.min(qualityConfig.maxLinks ?? 40, 200);
    const uniqueTargets: Array<{ url: string; kind: string }> = [];
    const seen = new Set<string>([targetUrl]);
    for (const item of scan.links) {
      const cleanUrl = item.resolvedUrl.split('#')[0]!;
      if (seen.has(cleanUrl)) continue;
      try {
        if (new URL(cleanUrl).origin !== origin) continue;
      } catch {
        continue;
      }
      seen.add(cleanUrl);
      uniqueTargets.push({ url: cleanUrl, kind: item.kind });
      if (uniqueTargets.length >= maxLinks) break;
    }

    const perReqTimeout = Math.min(options.timeoutMs, 8_000);
    const checked = await runConcurrentPool(uniqueTargets, 6, (item) =>
      checkSingleSameOriginUrl({
        item,
        allowLoopback: options.allowLoopback,
        timeoutMs: perReqTimeout,
        locale,
        signal: options.signal,
        fetchFn: options.fetchFn,
      }),
    );

    linkChecks.push(...checked);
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

  return { linkChecks, brokenAnchors };
}

async function runExternalJsonTool(options: {
  readonly binPath: string;
  readonly args: readonly string[];
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<{
  ok: boolean;
  code: number | null;
  stdout: string;
  stderr: string;
}> {
  const inv = buildSafeSpawnInvocation(options.binPath, options.args, {
    locale: options.locale,
  });
  return await new Promise((resolvePromise) => {
    const child = spawn(inv.command, [...inv.args], {
      env: buildSanitizedChildEnv(),
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    let stdout = '';
    let stderr = '';
    let exited = false;
    child.stdout?.setEncoding('utf8');
    child.stderr?.setEncoding('utf8');
    child.stdout?.on('data', (c: string) => {
      if (stdout.length < 512_000) stdout += c;
    });
    child.stderr?.on('data', (c: string) => {
      if (stderr.length < 16_384) stderr += c;
    });
    const exitP = new Promise<number | null>((res) => {
      child.once('close', (code) => {
        exited = true;
        res(code);
      });
      child.once('error', () => {
        exited = true;
        res(null);
      });
    });
    const onAbort = (): void => {
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore
      }
    };
    options.signal?.addEventListener('abort', onAbort, { once: true });
    void waitWithTimeout(exitP, options.timeoutMs).then(async (done) => {
      options.signal?.removeEventListener('abort', onAbort);
      if (!done && !exited) {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
        resolvePromise({ ok: false, code: null, stdout, stderr: 'timed out' });
        return;
      }
      const code = await exitP;
      resolvePromise({ ok: code === 0, code, stdout, stderr });
    });
  });
}

/** 运行可选 `lychee` 与 `axe` 外部适配器 (缺失优雅 SKIP) */
export async function runOptionalQualityAdapters(options: {
  readonly targetUrl: string;
  readonly runLychee: boolean;
  readonly runAxe: boolean;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { targetUrl, locale, signal, findings } = options;
  const adaptersEvidence: Record<string, unknown> = {};
  const resolver =
    options.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));

  if (options.runLychee) {
    const lycheeBin = resolver(['lychee']);
    if (lycheeBin === null) {
      adaptersEvidence.lychee = {
        status: 'SKIP',
        reason: sgT(
          locale,
          '未安装 lychee, 已由内置零外依链接扫描兜底',
          'lychee not installed; covered by built-in link scanner',
        ),
      };
    } else {
      const res = await runExternalJsonTool({
        binPath: lycheeBin,
        args: ['--format', 'json', '--no-progress', targetUrl],
        timeoutMs: Math.min(options.timeoutMs, 25_000),
        locale,
        signal,
      });
      adaptersEvidence.lychee = {
        status: res.ok ? 'PASS' : 'WARN',
        binPath: lycheeBin,
        exitCode: res.code,
      };
      if (!res.ok) {
        findings.push({
          id: 'quality:lychee',
          probe: 'quality',
          status: 'WARN',
          title: sgT(
            locale,
            `lychee 外部链接检查检出异常 (exit=${String(res.code)})`,
            `lychee link checker reported issues (exit=${String(res.code)})`,
          ),
        });
      }
    }
  }

  if (options.runAxe) {
    const axeBin = resolver(['axe']);
    if (axeBin === null) {
      adaptersEvidence.axe = {
        status: 'SKIP',
        reason: sgT(
          locale,
          '未安装 @axe-core/cli (axe), 可通过 Lighthouse 内置 axe 审计或安装 axe 扩展',
          '@axe-core/cli (axe) not installed; skipped gracefully',
        ),
      };
    } else {
      const res = await runExternalJsonTool({
        binPath: axeBin,
        args: [targetUrl, '--stdout'],
        timeoutMs: Math.min(options.timeoutMs, 30_000),
        locale,
        signal,
      });
      try {
        const parsed = JSON.parse(res.stdout) as Array<{
          violations?: Array<{ id?: string; impact?: string; help?: string }>;
        }>;
        const violations = parsed?.[0]?.violations ?? [];
        for (const v of violations) {
          const ruleId = String(v.id ?? 'axe-violation');
          findings.push({
            id: ruleId,
            probe: 'quality',
            status:
              v.impact === 'critical' || v.impact === 'serious'
                ? 'FAIL'
                : 'WARN',
            title: `axe [${v.impact ?? 'issue'}] ${ruleId}: ${sanitizeLine(String(v.help ?? ''))}`,
          });
        }
        adaptersEvidence.axe = {
          status: violations.length === 0 ? 'PASS' : 'WARN',
          binPath: axeBin,
          violationCount: violations.length,
        };
      } catch {
        adaptersEvidence.axe = {
          status: 'SKIP',
          binPath: axeBin,
          reason: sgT(
            locale,
            'axe 输出不可解析已跳过',
            'axe output was not valid JSON; skipped',
          ),
        };
      }
    }
  }

  return adaptersEvidence;
}

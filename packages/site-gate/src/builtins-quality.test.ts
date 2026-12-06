/**
 * 零额外安装内置质量与随包 `axe-core` 审计闭环验证 (`builtins-quality.test.ts`):
 * - `srcset`/媒体/跨页 `#anchor`/SSRF 外链与反爬 403/429 分类扫描;
 * - 随包 `axe-core@4.14.1` 探测、解析、豁免、`doctor` 内置报告与 `full --strict` 零 SKIP 闭环;
 * - 真实本机 Chrome CDP 同会话注入随包 `axe-core` 穿透严格 CSP 检出无障碍违规。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer as createHttpServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  diagnoseSiteGate,
  loadAxeSource,
  parseAxeRawResult,
  parseSrcsetUrls,
  probeAxePackage,
  probeWin32ChromeVersion,
  resolveChromePath,
  runQualityProbe,
  runSiteGate,
  scanHtmlResources,
} from './index.ts';

const tmpDirs: string[] = [];
function allocTmp(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('内置全量链接/srcset/跨页锚点/SSRF 外链扫描', () => {
  test('parseSrcsetUrls / 跨页锚点 / 外链 403 限流区分 / 外链禁打回环或元数据 SSRF', async () => {
    expect(
      parseSrcsetUrls('/cdn/w_800,f_auto/a.webp 800w, /b.webp 2x, /c.webp'),
    ).toEqual(['/cdn/w_800,f_auto/a.webp', '/b.webp', '/c.webp']);

    const scan = scanHtmlResources(
      '<img srcset="/a.webp 1x, /b.webp 2x"><video src="/v.mp4" poster="/p.jpg"></video><link rel="manifest" href="/site.webmanifest">',
      'https://example.test/',
    );
    const urls = scan.links.map((l) => l.resolvedUrl);
    expect(urls).toContain('https://example.test/a.webp');
    expect(urls).toContain('https://example.test/b.webp');
    expect(urls).toContain('https://example.test/v.mp4');
    expect(urls).toContain('https://example.test/p.jpg');
    expect(urls).toContain('https://example.test/site.webmanifest');

    const html =
      '<a href="/about#team">Team</a><a href="/about#missing">Bad</a><a href="https://ok.ext/">OK</a><a href="https://waf.ext/">WAF</a><a href="https://dead.ext/">Dead</a>';
    const qOut = await runQualityProbe({
      targetUrl: 'http://127.0.0.1:41234/',
      allowLoopback: true,
      html,
      chromePath: null,
      runSmoke: false,
      checkExternalLinks: true,
      cwd: tmpdir(),
      timeoutMs: 5000,
      locale: 'en',
      fetchFn: (async (url: unknown) => {
        const u = String(url);
        if (u.endsWith('/about')) {
          return new Response('<h2 id="team">Team</h2>', {
            status: 200,
            headers: { 'content-type': 'text/html' },
          });
        }
        if (u.startsWith('https://ok.ext')) {
          return new Response('', { status: 200 });
        }
        if (u.startsWith('https://waf.ext')) {
          return new Response('', { status: 403 });
        }
        return new Response('', { status: 404 });
      }) as unknown as typeof fetch,
    });
    expect(qOut.probe.evidence.brokenAnchors).toEqual(['/about#missing']);
    expect(
      qOut.probe.findings.some(
        (f) => f.id === 'quality:external-dead-links' && f.status === 'WARN',
      ),
    ).toBe(true);
    const extRecs = qOut.probe.evidence.externalLinkChecks as Array<{
      url: string;
      ok: boolean;
      rateLimited?: boolean;
    }>;
    expect(extRecs.find((r) => r.url.includes('waf.ext'))?.rateLimited).toBe(
      true,
    );
    expect(extRecs.find((r) => r.url.includes('waf.ext'))?.ok).toBe(true);

    // SSRF 防线: 本地站点的外链指向云元数据 169.254.169.254 必须被拦截失败 (不经 fetchFn)
    const ssrfQ = await runQualityProbe({
      targetUrl: 'http://127.0.0.1:41234/',
      allowLoopback: true,
      html: '<a href="http://169.254.169.254/latest/meta-data">meta</a>',
      chromePath: null,
      runSmoke: false,
      checkExternalLinks: true,
      cwd: tmpdir(),
      timeoutMs: 5000,
      locale: 'en',
    });
    const metaRec = (
      ssrfQ.probe.evidence.externalLinkChecks as Array<{
        ok: boolean;
        reason?: string;
      }>
    )[0];
    expect(metaRec?.ok).toBe(false);
    expect(metaRec?.reason).toMatch(/SSRF|blocked|link-local/i);
  });
});

describe('随包 axe-core@4.14.1、doctor 内置报告与真实 Chrome CDP 注入', () => {
  test('随包 axe-core 探测/解析、doctor 内置报告与 full --strict 零 SKIP 闭环', async () => {
    const axePkg = probeAxePackage();
    expect(axePkg.available).toBe(true);
    expect(axePkg.version).toBe('4.14.1');
    expect(loadAxeSource(process.cwd(), 'en').length).toBeGreaterThan(100_000);

    const parsed = parseAxeRawResult(
      {
        version: '4.14.1',
        passCount: 24,
        incompleteCount: 1,
        violations: [
          {
            id: 'image-alt',
            impact: 'critical',
            help: 'Images must have alt\u001b[31m',
            nodeCount: 2,
            sampleTargets: ['img.hero'],
          },
        ],
      },
      85,
    );
    expect(parsed.status).toBe('FAIL');
    expect(parsed.violations[0]?.help).not.toContain('\u001b');

    const work = allocTmp('sg-full-builtins-');
    mkdirSync(join(work, 'dist'), { recursive: true });
    writeFileSync(
      join(work, 'dist', 'index.html'),
      '<html lang="en"><h1>ok</h1></html>',
    );

    const doc = diagnoseSiteGate(
      { cwd: work, locale: 'en' },
      { resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }) },
    );
    expect(doc.axeCore.available).toBe(true);
    expect(doc.axeCore.version).toBe('4.14.1');
    expect(doc.builtins.tls.available).toBe(true);
    expect(doc.builtins.load.available).toBe(true);
    expect(doc.builtins.links.available).toBe(true);
    expect(doc.builtins.axe.available).toBe(true);
    expect(doc.adapters.testssl.builtinFallback).toContain('node:tls');

    // Windows 只读版本探测 (不拉起 GUI chrome.exe --version)
    expect(
      probeWin32ChromeVersion(
        'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
        () => ['155.0.7000.12', '156.0.8078.80', 'chrome.exe'],
      ),
    ).toBe('Google Chrome 156.0.8078.80');
    expect(
      probeWin32ChromeVersion(
        'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
        () => ['158.0.4370.33.manifest', 'msedge.exe'],
      ),
    ).toBe('Microsoft Edge 158.0.4370.33');
    expect(
      probeWin32ChromeVersion('C:\\Custom\\chrome.exe', () => {
        throw new Error('ENOENT');
      }),
    ).toBeNull();

    const report = await runSiteGate(
      {
        cwd: work,
        serveDir: join(work, 'dist'),
        preset: 'full',
        devices: ['mobile'],
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        launchChromeFn: async () => ({
          port: 19222,
          chromePath: '/mock/chrome',
          cleanup: async () => {},
        }),
        lighthouseRunner: async () => ({
          lhr: {
            categories: {
              performance: { score: 1 },
              accessibility: { score: 1 },
              'best-practices': { score: 1 },
              seo: { score: 1 },
            },
            audits: { 'long-tasks': { score: 1, details: { items: [] } } },
          },
        }),
        runSmokeFn: async ({ targetUrl }) => ({
          status: 'pass',
          mode: 'cdp',
          finalUrl: targetUrl,
          pageExceptions: [],
          consoleErrors: [],
          failedRequests: [],
          steps: [],
          elapsedMs: 5,
        }),
        axeRunner: async () => ({
          status: 'PASS',
          engine: 'bundled-axe-core',
          axeVersion: '4.14.1',
          violationCount: 0,
          incompleteCount: 0,
          passCount: 30,
          violations: [],
          durationMs: 42,
        }),
      },
    );
    expect(report.passed).toBe(true);
    expect(report.verdict.skipped).toEqual([]);
    const qProbe = report.probes.find((p) => p.id === 'quality');
    expect(qProbe?.metrics.axeViolations).toBe(0);
    const loadProbe = report.probes.find((p) => p.id === 'load');
    expect(loadProbe?.metrics.runner).toBe('builtin-h1');
  });

  test('真实本机 Chrome CDP 同会话注入随包 axe-core 穿透严格 CSP 检出无障碍违规', async () => {
    const chrome = resolveChromePath();
    if (chrome.path === null) return;
    const srv = createHttpServer((_req, res) => {
      res.writeHead(200, {
        'Content-Type': 'text/html; charset=utf-8',
        'Content-Security-Policy':
          "default-src 'none'; script-src 'self'; style-src 'self'",
      });
      res.end(
        '<!doctype html><html><head><title>A11y</title></head><body><img src="/logo.png"><h1>Hello</h1></body></html>',
      );
    });
    await new Promise<void>((res) => srv.listen(0, '127.0.0.1', () => res()));
    const addr = srv.address();
    const port = addr !== null && typeof addr === 'object' ? addr.port : 0;

    try {
      const qOut = await runQualityProbe({
        targetUrl: `http://127.0.0.1:${port}/`,
        allowLoopback: true,
        chromePath: chrome.path,
        runSmoke: true,
        checkAxe: true,
        qualityConfig: {
          smoke: { ignoreRequestPaths: ['/logo.png', '/favicon.ico'] },
        },
        cwd: process.cwd(),
        timeoutMs: 20_000,
        locale: 'en',
      });
      expect(qOut.smoke.status).toBe('pass');
      expect(qOut.probe.metrics.axeVersion).toBe('4.14.1');
      expect(Number(qOut.probe.metrics.axeViolations)).toBeGreaterThan(0);
      expect(qOut.probe.findings.some((f) => f.id === 'image-alt')).toBe(true);
      expect(qOut.probe.findings.some((f) => f.id === 'html-has-lang')).toBe(
        true,
      );
    } finally {
      srv.closeAllConnections?.();
      await new Promise<void>((res) => srv.close(() => res()));
    }
  }, 30_000);
});

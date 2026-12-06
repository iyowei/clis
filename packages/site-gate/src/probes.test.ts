/**
 * `@iyowei/site-gate` 五大统一探针 (`proto`/`sec`/`perf`/`quality`/`load`)、
 * 豁免机制、HTML 报告、历史基线与 7 类工具 `doctor` 闭环测试。
 * 全部基于本地 `127.0.0.1` 桩服务与纯函数单测, 严禁依赖真实外网请求。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { type RequestListener, createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { brotliCompressSync, gzipSync } from 'node:zlib';

import {
  MAX_LOAD_CONCURRENCY,
  auditSecurityHeaders,
  computeBaselineDiff,
  computeLatencyPercentiles,
  diagnoseSiteGate,
  extractBaselineEntry,
  listBaselineHosts,
  loadBaselineHistory,
  parseLinkPreloadHeader,
  pruneBaselineHistory,
  renderHtmlReport,
  runH2H3MtuProbe,
  runLoadProbe,
  runProtoProbe,
  runQualityProbe,
  runSecProbe,
  runSiteGate,
  saveBaselineEntry,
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

async function startTestHttpServer(
  handler: RequestListener,
): Promise<{ url: string; close: () => Promise<void> }> {
  return await new Promise((resolve, reject) => {
    const srv = createServer(handler);
    srv.once('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      const port = addr !== null && typeof addr === 'object' ? addr.port : 0;
      resolve({
        url: `http://127.0.0.1:${port}`,
        close: () =>
          new Promise<void>((res) => {
            srv.close(() => res());
            srv.closeAllConnections?.();
          }),
      });
    });
  });
}

describe('proto 与 quality 探针: 三编码字节、304、相对预加载、预算与锚点扫描', () => {
  test('proto 精确测三编码线缆字节、304、相对 ./ 与 ../ 预加载与预算门禁', async () => {
    const html =
      '<!doctype html><html><head><link rel="preload" href="./assets/app.abcdef12.js" as="script"><link rel="modulepreload" href="../assets/wasm.12345678.wasm"></head><body><h1 id="intro">Hi</h1><a href="#intro">Intro</a><a href="#missing-id">Broken</a></body></html>';
    const htmlBr = brotliCompressSync(Buffer.from(html));
    const htmlGz = gzipSync(Buffer.from(html));
    const jsBr = brotliCompressSync(Buffer.from('console.log("ok")'));
    const wasmBr = brotliCompressSync(Buffer.from('wasm-bytes-payload'));

    const srv = await startTestHttpServer((req, res) => {
      const ae = String(req.headers['accept-encoding'] ?? '');
      if (req.url === '/sub/page') {
        const etag = '"v1-br"';
        if (req.headers['if-none-match'] === etag) {
          res.writeHead(304, { ETag: etag, Vary: 'Accept-Encoding' });
          res.end();
          return;
        }
        const common = {
          'Content-Type': 'text/html; charset=utf-8',
          'Cache-Control': 'no-cache',
          Vary: 'Accept-Encoding',
          ETag: etag,
          'Last-Modified': new Date().toUTCString(),
          'Alt-Svc': 'h3=":443"; ma=86400',
          'X-Edge-Cache': 'HIT',
          Link: '</assets/wasm.12345678.wasm>; rel=preload; as=fetch',
        };
        if (ae.includes('br')) {
          res.writeHead(200, { ...common, 'Content-Encoding': 'br' });
          res.end(htmlBr);
        } else if (ae.includes('gzip')) {
          res.writeHead(200, { ...common, 'Content-Encoding': 'gzip' });
          res.end(htmlGz);
        } else {
          res.writeHead(200, common);
          res.end(html);
        }
        return;
      }
      if (req.url === '/sub/assets/app.abcdef12.js') {
        res.writeHead(200, {
          'Content-Type': 'text/javascript',
          'Content-Encoding': 'br',
          'Cache-Control': 'public, max-age=31536000, immutable',
        });
        res.end(jsBr);
        return;
      }
      if (req.url === '/assets/wasm.12345678.wasm') {
        res.writeHead(200, {
          'Content-Type': 'application/wasm',
          'Content-Encoding': 'br',
          'Cache-Control': 'public, max-age=31536000, immutable',
        });
        res.end(wasmBr);
        return;
      }
      res.writeHead(404);
      res.end('Not Found');
    });

    try {
      const out = await runProtoProbe({
        targetUrl: `${srv.url}/sub/page`,
        allowLoopback: true,
        budgets: {
          htmlBrBytes: htmlBr.byteLength + 10,
          totalCriticalBrBytes: jsBr.byteLength + wasmBr.byteLength + 10,
        },
        timeoutMs: 10_000,
        locale: 'en',
      });
      expect(out.probe.status).toBe('PASS');
      expect(out.probe.metrics.htmlBrBytes).toBe(htmlBr.byteLength);
      expect(out.probe.metrics.htmlGzipBytes).toBe(htmlGz.byteLength);
      expect(out.probe.metrics.htmlRawBytes).toBe(Buffer.byteLength(html));
      expect(out.probe.metrics.revalidation304).toBe(true);
      expect(out.probe.metrics.totalCriticalBrBytes).toBe(
        jsBr.byteLength + wasmBr.byteLength,
      );

      const over = await runProtoProbe({
        targetUrl: `${srv.url}/sub/page`,
        allowLoopback: true,
        budgets: { htmlBrBytes: 10 },
        timeoutMs: 10_000,
        locale: 'en',
      });
      expect(over.probe.status).toBe('FAIL');
      expect(
        over.probe.findings.some(
          (f) => f.id === 'proto:html-br-budget' && f.status === 'FAIL',
        ),
      ).toBe(true);

      const h2h3Skip = await runH2H3MtuProbe({
        targetUrl: `${srv.url}/sub/page`,
        chromePath: '/mock/chrome',
        locale: 'en',
      });
      expect(h2h3Skip.status).toBe('SKIP');

      const qOut = await runQualityProbe({
        targetUrl: `${srv.url}/sub/page`,
        allowLoopback: true,
        html: out.primaryHtml,
        linkHeaders: out.primaryLinkHeaders,
        chromePath: null,
        runSmoke: false,
        cwd: tmpdir(),
        timeoutMs: 10_000,
        locale: 'en',
      });
      expect(
        qOut.probe.findings.some((f) => f.id === 'quality:broken-anchors'),
      ).toBe(true);
      expect(
        qOut.probe.findings.some(
          (f) => f.id === 'quality:links' && f.status === 'PASS',
        ),
      ).toBe(true);
    } finally {
      await srv.close();
    }
  });

  test('HTML 与 Link 头相对路径解析与 script 剥离防误报', () => {
    expect(
      parseLinkPreloadHeader(
        ['<../assets/a.wasm>; rel=preload; as=fetch'],
        'https://fdm.qipao.world/bridge/',
      )[0]?.resolvedUrl,
    ).toBe('https://fdm.qipao.world/assets/a.wasm');
    expect(
      scanHtmlResources(
        '<!-- <script src="/dead-commented.js"></script> --><script>const x = "<a href=\\"/fake\\">";</script><a href="./ok">ok</a>',
        'https://example.com/sub/',
      ).links.map((l) => l.resolvedUrl),
    ).toEqual(['https://example.com/sub/ok']);
  });
});

describe('sec / load 探针与 waivers / 基线 / HTML / doctor 闭环', () => {
  test('sec 探针校验严格 CSP、允许 wasm-unsafe-eval、指纹头豁免与 testssl 优雅 SKIP', async () => {
    const good = auditSecurityHeaders({
      targetUrl: 'https://qipao.world/',
      headers: {
        'content-security-policy':
          "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-abc='; style-src 'self' 'sha256-def='; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
        'strict-transport-security': 'max-age=31536000; includeSubDomains',
        'x-content-type-options': 'nosniff',
        'x-frame-options': 'DENY',
        'referrer-policy': 'no-referrer',
        'cross-origin-opener-policy': 'same-origin',
        'permissions-policy': 'camera=()',
      },
      locale: 'en',
    });
    expect(good.findings.every((f) => f.status === 'PASS')).toBe(true);
    expect(good.leakedFingerprints).toEqual([]);

    const bad = await runSecProbe({
      targetUrl: 'https://evil.example/',
      headers: {
        'content-security-policy':
          "default-src 'self'; script-src 'unsafe-inline' 'unsafe-eval'",
        server: 'nginx/1.25.0',
        'x-powered-by': 'Express',
      },
      waivers: [
        {
          ruleId: 'sec:fingerprint-server',
          reason: 'CDN edge adds Server header',
          probe: 'sec',
        },
      ],
      runTestssl: true,
      timeoutMs: 5000,
      locale: 'en',
      resolveAdapterBin: () => null,
    });
    expect(bad.status).toBe('FAIL');
    expect(
      bad.findings.some(
        (f) => f.id === 'sec:csp-script-unsafe-inline' && f.status === 'FAIL',
      ),
    ).toBe(true);
    expect(
      bad.findings.some(
        (f) => f.id === 'sec:csp-script-unsafe-eval' && f.status === 'FAIL',
      ),
    ).toBe(true);
    expect(
      bad.findings.some(
        (f) => f.id === 'sec:fingerprint-server' && f.status === 'WAIVED',
      ),
    ).toBe(true);
    expect((bad.evidence.testssl as { status: string }).status).toBe('SKIP');
  });

  test('load 探针拦截非回环缺 --allow-load, 回环实跑产出 RPS 与 p50/p95/p99', async () => {
    const blockedPublic = await runLoadProbe({
      targetUrl: 'https://public.example.test/',
      allowLoad: false,
      timeoutMs: 5000,
      locale: 'en',
      lookupFn: async () => [{ address: '93.184.216.34', family: 4 }],
    });
    expect(blockedPublic.status).toBe('SKIP');
    expect(blockedPublic.findings[0]?.id).toBe('load:requires-allow-load');

    const srv = await startTestHttpServer((_req, res) => {
      res.writeHead(200, { 'Content-Type': 'text/plain' });
      res.end('ok');
    });
    try {
      const res = await runLoadProbe({
        targetUrl: `${srv.url}/`,
        allowLoad: false,
        loadConfig: { concurrency: 99, durationMs: 300, maxRequests: 24 },
        timeoutMs: 10_000,
        locale: 'en',
      });
      expect(res.status).toBe('PASS');
      expect(res.metrics.concurrency).toBe(MAX_LOAD_CONCURRENCY);
      expect(Number(res.metrics.totalRequests)).toBeGreaterThan(0);
      expect(Number(res.metrics.rps)).toBeGreaterThan(0);
      expect(computeLatencyPercentiles([1, 2, 3, 4, 5, 100]).p95Ms).toBe(100);
    } finally {
      await srv.close();
    }
  });

  test('waivers 豁免 (blank meta-viewport)、HTML XSS 转义、基线 diff/prune 与 doctor 7 工具', async () => {
    const work = allocTmp('sg-e2e-waiver-');
    const cacheDir = allocTmp('sg-base-cache-');
    mkdirSync(join(work, 'dist'), { recursive: true });
    writeFileSync(join(work, 'dist', 'index.html'), '<h1>hi</h1>');
    writeFileSync(
      join(work, '.site-gate.json'),
      JSON.stringify({
        schemaVersion: 1,
        name: 'demo',
        bridge: { type: 'static', dir: 'dist' },
        devices: ['mobile'],
        budgets: {
          lighthouse: {
            minPerf: 95,
            minA11y: 92,
            minBp: 100,
            minSeo: 100,
            maxLongTasks: 0,
          },
        },
        waivers: [
          {
            ruleId: 'meta-viewport',
            reason:
              'Locked viewport per product spec <script>alert(1)</script>',
            probe: 'perf',
          },
        ],
      }),
    );

    const htmlPath = join(work, 'report.html');
    const report = await runSiteGate(
      {
        cwd: work,
        strict: true,
        writeReports: false,
        saveBaseline: true,
        diffBaseline: true,
        baselineCacheDir: cacheDir,
        htmlReportPath: htmlPath,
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
              performance: { score: 0.99 },
              accessibility: { score: 0.92 },
              'best-practices': { score: 1 },
              seo: { score: 1 },
            },
            audits: {
              'meta-viewport': {
                title: 'Disables zoom',
                score: 0,
                scoreDisplayMode: 'binary',
              },
              'long-tasks': { score: 1, details: { items: [] } },
            },
          },
        }),
      },
    );

    expect(report.passed).toBe(true);
    expect(report.verdict.waived.length).toBeGreaterThan(0);
    expect(report.baselineSavedPath).toBeTruthy();
    const htmlStr = renderHtmlReport(report, 'en');
    expect(htmlStr).not.toContain('<script>alert(1)</script>');
    expect(htmlStr).toContain('&lt;script&gt;alert(1)&lt;/script&gt;');

    const e1 = extractBaselineEntry(report, '2026-12-06T00:00:00.000Z');
    const e2 = {
      ...e1,
      timestamp: '2026-12-06T01:00:00.000Z',
      metrics: {
        ...e1.metrics,
        htmlBrBytes: (e1.metrics.htmlBrBytes ?? 100) + 50,
      },
    };
    saveBaselineEntry(e1, { cacheDir, locale: 'en' });
    saveBaselineEntry(e2, { cacheDir, locale: 'en' });
    const diff = computeBaselineDiff(e1, e2);
    expect(diff.regressedCount).toBeGreaterThanOrEqual(1);
    expect(listBaselineHosts({ cacheDir }).length).toBeGreaterThanOrEqual(1);
    const hist = loadBaselineHistory(e1.host, { cacheDir, locale: 'en' });
    expect(hist.length).toBeGreaterThanOrEqual(2);
    const pruned = pruneBaselineHistory(e1.host, 1, { cacheDir, locale: 'en' });
    expect(pruned.after).toBe(1);

    const doc = diagnoseSiteGate(
      { cwd: work, locale: 'en' },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        resolveAdapterBin: (names) =>
          names.includes('oha') ? '/usr/local/bin/oha' : null,
        probeBinVersion: () => 'oha 1.4.0',
      },
    );
    expect(doc.adapters.oha.available).toBe(true);
    expect(doc.adapters.oha.version).toBe('oha 1.4.0');
    expect(doc.adapters.testssl.status).toBe('missing');
    expect(doc.adapters.testssl.installHint.length).toBeGreaterThan(0);
  });
});

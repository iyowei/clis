import { describe, expect, test } from 'bun:test';

import {
  classifyFindingOwner,
  extractLighthouseSummary,
  runRim,
} from './index.ts';

function makeRichLhr13(): Record<string, unknown> {
  return {
    categories: {
      performance: { score: 0.78 },
      accessibility: { score: 0.96 },
      'best-practices': { score: 0.81 },
      seo: { score: 0.96 },
    },
    audits: {
      'first-contentful-paint': { displayValue: '0.8 s', numericValue: 800 },
      'largest-contentful-paint': { displayValue: '1.6 s', numericValue: 1600 },
      'total-blocking-time': { displayValue: '40 ms', numericValue: 40 },
      'cumulative-layout-shift': { displayValue: '0.01', numericValue: 0.01 },
      'speed-index': { displayValue: '1.2 s', numericValue: 1200 },
      'server-response-time': { displayValue: '45 ms', numericValue: 45 },
      'long-tasks': {
        id: 'long-tasks',
        title: 'Avoid long main-thread tasks',
        score: 0,
        scoreDisplayMode: 'informative',
        details: {
          items: [
            {
              url: 'https://ui.qipao.world/chunk-0.js',
              startTime: 100,
              duration: 75,
            },
          ],
        },
      },
      'mainthread-work-breakdown': { details: { items: [] } },
      'bootup-time': { details: { items: [] } },
      'lcp-breakdown-insight': {
        id: 'lcp-breakdown-insight',
        score: 0,
        details: {
          type: 'list',
          items: [
            {
              type: 'table',
              items: [
                { subpart: 'timeToFirstByte', duration: 120.4 },
                { subpart: 'resourceLoadDelay', duration: 45.2 },
                { subpart: 'resourceLoadDuration', duration: 310.7 },
                { subpart: 'elementRenderDelay', duration: 680.1 },
              ],
            },
            {
              type: 'node',
              selector: 'div#storybook-root > main > img.hero',
              nodeLabel: 'Storybook Hero Banner',
              snippet: '<img class="hero" src="/hero.webp">',
            },
          ],
        },
      },
      'unminified-javascript': {
        id: 'unminified-javascript',
        score: 0,
        details: {
          items: [
            {
              url: 'https://ui.qipao.world/sb-manager/runtime.js',
              totalBytes: 180_000,
              wastedBytes: 42_000,
              wastedPercent: 23.33,
            },
          ],
        },
      },
      'unused-javascript': {
        id: 'unused-javascript',
        score: 0,
        details: {
          items: [
            {
              url: 'https://ui.qipao.world/assets/vendor-a.js',
              totalBytes: 320_000,
              wastedBytes: 210_000,
              wastedPercent: 65.6,
            },
            {
              url: 'https://ui.qipao.world/assets/vendor-b.js',
              totalBytes: 140_000,
              wastedBytes: 95_000,
              wastedPercent: 67.8,
            },
            {
              url: 'https://ui.qipao.world/assets/vendor-c.js',
              totalBytes: 90_000,
              wastedBytes: 30_000,
              wastedPercent: 33.3,
            },
          ],
        },
      },
      'cache-insight': {
        id: 'cache-insight',
        score: 0,
        details: {
          items: [
            {
              url: 'https://ui.qipao.world/sb-common-assets/font.woff2',
              cacheLifetimeMs: 0,
              totalBytes: 120_000,
              wastedBytes: 120_000,
            },
          ],
        },
      },
      'render-blocking-insight': {
        id: 'render-blocking-insight',
        score: 0,
        details: {
          items: [
            {
              url: 'https://ui.qipao.world/assets/theme.css',
              totalBytes: 24_000,
              wastedMs: 420,
            },
          ],
        },
      },
      deprecations: {
        id: 'deprecations',
        score: 0,
        details: {
          items: [
            {
              value:
                '`StorageType.persistent` is deprecated. Please use standardized `navigator.storage` instead.',
              source: {
                type: 'source-location',
                url: 'https://ui.qipao.world/sb-manager/runtime.js',
                line: 42,
                column: 18,
                original: { file: 'src/storage.ts', line: 10, column: 2 },
              },
              subItems: {
                type: 'subitems',
                items: [
                  {
                    type: 'link',
                    url: 'https://chromestatus.com/feature/5176235376246784',
                    text: 'Check feature status',
                  },
                ],
              },
            },
          ],
        },
      },
      'errors-in-console': {
        id: 'errors-in-console',
        score: 0,
        details: {
          items: [
            {
              source: 'javascript',
              description:
                '\u001b[31mUncaught TypeError: Cannot read properties of undefined\u001b[0m',
              sourceLocation: {
                type: 'source-location',
                url: 'https://ui.qipao.world/assets/preview.js',
                line: 108,
                column: 25,
              },
            },
          ],
        },
      },
    },
  };
}

describe('4. AI 友好 perf 诊断摘要 (lcpElement / opportunities / deprecations / consoleErrors)', () => {
  test('完整提炼 Lighthouse 13 LHR 根因并在 perf.evidence.diagnostics 透出', async () => {
    const richLhr = makeRichLhr13();
    const summary = extractLighthouseSummary({
      lhr: richLhr,
      preset: 'mobile',
      route: '/',
      elapsedMs: 1234,
    });

    expect(summary.lcpElement).toEqual({
      selector: 'div#storybook-root > main > img.hero',
      nodeLabel: 'Storybook Hero Banner',
      snippet: '<img class="hero" src="/hero.webp">',
      ttfbMs: 120,
      loadDelayMs: 45,
      loadDurationMs: 311,
      renderDelayMs: 680,
    });
    expect(summary.opportunities?.length).toBe(5);
    expect(summary.opportunities?.[0]).toMatchObject({
      auditId: 'unused-javascript',
      url: 'https://ui.qipao.world/assets/vendor-a.js',
      wastedBytes: 210_000,
    });
    expect(
      summary.opportunities?.some((o) => o.auditId === 'cache-insight'),
    ).toBe(true);
    expect(
      summary.opportunities?.some(
        (o) => o.auditId === 'render-blocking-insight',
      ),
    ).toBe(true);
    expect(
      summary.opportunities?.some((o) => o.auditId === 'unminified-javascript'),
    ).toBe(true);

    expect(summary.deprecations).toEqual([
      {
        reason:
          '`StorageType.persistent` is deprecated. Please use standardized `navigator.storage` instead.',
        api: 'StorageType.persistent',
        sourceCodeLocation: {
          url: 'https://ui.qipao.world/sb-manager/runtime.js',
          line: 42,
          column: 18,
          originalFile: 'src/storage.ts',
          originalLine: 10,
          originalColumn: 2,
        },
        docsUrl: 'https://chromestatus.com/feature/5176235376246784',
      },
    ]);
    expect(summary.consoleErrors).toEqual([
      {
        reason: 'Uncaught TypeError: Cannot read properties of undefined',
        source: 'javascript',
        api: 'TypeError',
        sourceCodeLocation: {
          url: 'https://ui.qipao.world/assets/preview.js',
          line: 108,
          column: 25,
        },
      },
    ]);
    expect(classifyFindingOwner({ id: 'cache-insight', probe: 'perf' })).toBe(
      'edge-config',
    );

    const report = await runRim(
      {
        url: 'https://ui.qipao.world/',
        only: ['perf'],
        devices: ['mobile'],
        writeReports: false,
        locale: 'en',
      },
      {
        fetchFn: (async () => new Response('ok')) as unknown as typeof fetch,
        resolveChrome: () => ({ path: '/mock/chrome', source: 'option' }),
        launchChromeFn: async () => ({
          port: 19222,
          chromePath: '/mock/chrome',
          cleanup: async () => {},
        }),
        lighthouseRunner: async () => ({ lhr: richLhr }),
      },
    );
    const perfProbe = report.probes.find((p) => p.id === 'perf');
    const diags = perfProbe?.evidence.diagnostics as Array<{
      device: string;
      lcpElement?: { selector: string | null };
      opportunities: unknown[];
      deprecations: unknown[];
      consoleErrors: unknown[];
    }>;
    expect(diags?.length).toBe(1);
    expect(diags?.[0]?.lcpElement?.selector).toBe(
      'div#storybook-root > main > img.hero',
    );
    expect(diags?.[0]?.opportunities.length).toBe(5);
    expect(diags?.[0]?.deprecations.length).toBe(1);
    expect(diags?.[0]?.consoleErrors.length).toBe(1);
  });

  test('兼容旧版 LHR (largest-contentful-paint-element / uses-long-cache-ttl / render-blocking-resources) 与空审计边界', () => {
    const legacyLhr: Record<string, unknown> = {
      categories: {
        performance: { score: 0.8 },
        accessibility: { score: 0.95 },
        'best-practices': { score: 0.95 },
        seo: { score: 0.95 },
      },
      audits: {
        'long-tasks': { score: 1, details: { items: [] } },
        'largest-contentful-paint-element': {
          details: {
            type: 'list',
            items: [
              {
                type: 'table',
                items: [
                  {
                    node: {
                      type: 'node',
                      selector: 'h1.legacy',
                      nodeLabel: 'Legacy Title',
                    },
                  },
                ],
              },
              {
                type: 'table',
                items: [
                  { phase: 'TTFB', timing: 80 },
                  { phase: 'Render Delay', timing: 420 },
                ],
              },
            ],
          },
        },
        'uses-long-cache-ttl': {
          score: 0.5,
          details: {
            items: [
              {
                url: 'https://legacy.example/app.js',
                totalBytes: 60_000,
                wastedBytes: 50_000,
              },
            ],
          },
        },
        'render-blocking-resources': {
          score: 0,
          details: {
            items: [
              {
                url: 'https://legacy.example/style.css',
                totalBytes: 12_000,
                wastedMs: 300,
              },
            ],
          },
        },
        deprecations: { score: 1, details: { items: [] } },
        'errors-in-console': { score: 1, details: { items: [] } },
      },
    };
    const summary = extractLighthouseSummary({
      lhr: legacyLhr,
      preset: 'desktop',
      elapsedMs: 500,
    });
    expect(summary.lcpElement).toEqual({
      selector: 'h1.legacy',
      nodeLabel: 'Legacy Title',
      ttfbMs: 80,
      renderDelayMs: 420,
    });
    expect(summary.opportunities?.map((o) => o.auditId)).toEqual([
      'render-blocking-insight',
      'cache-insight',
    ]);
    expect(summary.deprecations).toEqual([]);
    expect(summary.consoleErrors).toEqual([]);
  });
});

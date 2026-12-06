/**
 * `@iyowei/rim` `--rule` 靶向复测、通配符边界与 `repro` 零假绿对抗回归测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { buildFindingReproCommand, runRim } from './index.ts';

const tmpDirs: string[] = [];
function makeTmpDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

function makeCleanLhr(): Record<string, unknown> {
  return {
    categories: {
      performance: { score: 0.99 },
      accessibility: { score: 1 },
      'best-practices': { score: 1 },
      seo: { score: 1 },
    },
    audits: {
      'first-contentful-paint': { displayValue: '0.4 s', score: 1 },
      'largest-contentful-paint': { displayValue: '0.6 s', score: 1 },
      'total-blocking-time': {
        displayValue: '0 ms',
        numericValue: 0,
        score: 1,
      },
      'cumulative-layout-shift': {
        displayValue: '0',
        numericValue: 0,
        score: 1,
      },
      'speed-index': { displayValue: '0.5 s', score: 1 },
      'server-response-time': {
        displayValue: '12 ms',
        numericValue: 12,
        score: 1,
      },
      'long-tasks': {
        score: 1,
        scoreDisplayMode: 'informative',
        details: { items: [] },
      },
      'meta-viewport': {
        title: 'Has a viewport meta tag',
        score: 1,
        scoreDisplayMode: 'binary',
      },
    },
  };
}

describe('--rule 零假绿防绕过与未知规则拦截', () => {
  test('拼写错误的无前缀 kebab 规则在 perf 与 quality (axe) 均严禁假绿', async () => {
    const dir = makeTmpDir('rim-rule-typo-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');

    const bogusPerf = await runRim(
      {
        cwd: dir,
        only: ['perf'],
        devices: ['mobile'],
        rules: ['totally-bogus-typo'],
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
        lighthouseRunner: async () => ({ lhr: makeCleanLhr() }),
      },
    );
    expect(bogusPerf.passed).toBe(false);
    expect(bogusPerf.verdict.executedCount).toBe(0);
    expect(
      bogusPerf.verdict.skipped.some(
        (s) => s.id === 'totally-bogus-typo' && s.code === 'RULE_NOT_MATCHED',
      ),
    ).toBe(true);

    const axeDeps = {
      resolveChrome: () => ({
        path: '/mock/chrome',
        source: 'standard' as const,
      }),
      axeRunner: async () => ({
        status: 'PASS' as const,
        engine: 'bundled-axe-core' as const,
        axeVersion: '4.14.1',
        violationCount: 0,
        incompleteCount: 0,
        passCount: 1,
        passedRuleIds: ['color-contrast'],
        violations: [],
        durationMs: 5,
      }),
    };
    const bogusAxe = await runRim(
      {
        cwd: dir,
        only: ['quality'],
        rules: ['totally-bogus-typo'],
        strict: true,
        locale: 'en',
      },
      axeDeps,
    );
    expect(bogusAxe.passed).toBe(false);

    const validAxe = await runRim(
      {
        cwd: dir,
        only: ['quality'],
        rules: ['color-contrast'],
        strict: true,
        locale: 'en',
      },
      axeDeps,
    );
    expect(validAxe.passed).toBe(true);
    expect(validAxe.verdict.executedCount).toBe(1);
  });

  test('有效规则混入未知规则或与 --only 冲突时 --strict 必须判红', async () => {
    const dir = makeTmpDir('rim-rule-mixed-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');

    const mixedUnknown = await runRim({
      cwd: dir,
      rules: ['proto:status', 'proto:does-not-exist'],
      strict: true,
      locale: 'en',
    });
    expect(mixedUnknown.passed).toBe(false);
    expect(
      mixedUnknown.verdict.failures.some(
        (f) =>
          f.id === 'proto:does-not-exist' && f.code === 'SKIP_IN_STRICT_MODE',
      ),
    ).toBe(true);

    const mismatchOnly = await runRim({
      cwd: dir,
      only: ['sec'],
      rules: ['proto:status'],
      strict: true,
      locale: 'en',
    });
    expect(mismatchOnly.passed).toBe(false);
    expect(mismatchOnly.probes).toEqual([]);
  });
});

describe('--rule 通配符边界与 repro 精确构造', () => {
  test('通配符不越权开启 testssl/H2H3 或清空探针, 且 repro 保留 --config 并正确处理路由', async () => {
    const dir = makeTmpDir('rim-rule-wild-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');
    writeFileSync(
      join(dir, 'custom.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'static', dir: 'dist' },
        budgets: { htmlBrBytes: 5 },
        http: {
          routes: [{ path: '/api/submit', method: 'GET', expectStatus: 204 }],
        },
      }),
    );

    const secWild = await runRim(
      {
        cwd: dir,
        url: 'https://example.com/',
        rules: ['sec:*'],
        strict: true,
        locale: 'en',
      },
      {
        fetchFn: (async () =>
          new Response('<html></html>', {
            status: 200,
            headers: {
              'content-type': 'text/html',
              'strict-transport-security':
                'max-age=31536000; includeSubDomains',
              'content-security-policy':
                "default-src 'none'; script-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
              'x-content-type-options': 'nosniff',
              'x-frame-options': 'DENY',
              'referrer-policy': 'no-referrer',
              'cross-origin-opener-policy': 'same-origin',
              'permissions-policy': 'camera=()',
            },
          })) as unknown as typeof fetch,
        resolveAdapterBin: () => null,
      },
    );
    expect(secWild.passed).toBe(true);
    expect(secWild.probes[0]?.evidence.testssl).toBeUndefined();

    let chromeChecked = false;
    const protoWild = await runRim(
      {
        cwd: dir,
        url: 'https://example.com/',
        preset: 'quick',
        rules: ['proto:*'],
        strict: false,
        locale: 'en',
      },
      {
        fetchFn: (async () =>
          new Response('<html></html>', {
            status: 200,
            headers: {
              'content-type': 'text/html',
              'cache-control': 'no-cache',
            },
          })) as unknown as typeof fetch,
        resolveChrome: () => {
          chromeChecked = true;
          return { path: null, source: 'none' };
        },
      },
    );
    expect(chromeChecked).toBe(false);
    expect(protoWild.probes[0]?.evidence.h2h3).toBeUndefined();

    const starRun = await runRim({
      cwd: dir,
      preset: 'quick',
      rules: ['*'],
      strict: false,
      locale: 'en',
    });
    expect(starRun.probes.map((p) => p.id)).toEqual(['proto', 'sec']);

    const customCfgRun = await runRim({
      cwd: dir,
      configPath: 'custom.rim.json',
      only: ['proto'],
      strict: true,
      locale: 'en',
    });
    const budgetFail = customCfgRun.verdict.failures.find(
      (f) => f.id === 'proto:html-br-budget',
    );
    const routeFail = customCfgRun.verdict.failures.find(
      (f) => f.id === 'proto:route:/api/submit',
    );
    expect(budgetFail?.repro).toContain('--config custom.rim.json');
    expect(routeFail?.repro).toContain('--config custom.rim.json');
    expect(routeFail?.repro).not.toContain('--path /api/submit');

    expect(
      buildFindingReproCommand({
        id: 'lighthouse:mobile:performance',
        probe: 'lighthouse',
        targetUrl: 'http://127.0.0.1:54321/',
        bridgeMode: 'static',
        route: '/',
        multiRoute: true,
        strict: true,
      }),
    ).toBe(
      'rim --local --path / --only perf --device mobile --rule lighthouse:mobile:performance --strict',
    );
  });
});

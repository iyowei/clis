/**
 * `@iyowei/rim` AI 友好反馈 (`owner`/`repro`) 与单条靶向复测 (`--rule`) 测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  buildFindingReproCommand,
  classifyFindingOwner,
  runRim,
} from './index.ts';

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

function makeLhr(
  opts: {
    perf?: number | null;
    a11y?: number | null;
    bp?: number | null;
    seo?: number | null;
    longTasks?: Array<{ url: string; startTime: number; duration: number }>;
    extraAudits?: Record<string, unknown>;
  } = {},
): Record<string, unknown> {
  return {
    categories: {
      performance: { score: opts.perf === undefined ? 0.99 : opts.perf },
      accessibility: { score: opts.a11y === undefined ? 1 : opts.a11y },
      'best-practices': { score: opts.bp === undefined ? 1 : opts.bp },
      seo: { score: opts.seo === undefined ? 1 : opts.seo },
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
        details: { items: opts.longTasks ?? [] },
      },
      ...opts.extraAudits,
    },
  };
}

describe('AI 友好反馈字段 (owner 归属与 repro 最小复测命令)', () => {
  test('classifyFindingOwner 精确区分 5 类归属及本地/远端差异', () => {
    expect(
      classifyFindingOwner({ id: 'sec:tls-cert-expiry', probe: 'sec' }),
    ).toBe('infra-tls');
    expect(
      classifyFindingOwner({ id: 'proto:h3-mtu-blackhole', probe: 'proto' }),
    ).toBe('infra-tls');
    expect(classifyFindingOwner({ id: 'sec:hsts', probe: 'sec' })).toBe(
      'edge-config',
    );
    expect(
      classifyFindingOwner({ id: 'proto:compression-no-br', probe: 'proto' }),
    ).toBe('edge-config');
    expect(
      classifyFindingOwner({
        id: 'sec:csp-missing',
        probe: 'sec',
        isLocal: true,
      }),
    ).toBe('app-code');
    expect(
      classifyFindingOwner({
        id: 'sec:csp-missing',
        probe: 'sec',
        isLocal: false,
      }),
    ).toBe('edge-config');
    expect(
      classifyFindingOwner({
        id: 'quality:external-dead-links',
        probe: 'quality',
      }),
    ).toBe('third-party');
    expect(
      classifyFindingOwner({ id: 'proto:unreachable', probe: 'proto' }),
    ).toBe('test-env');
    expect(
      classifyFindingOwner({ id: 'perf:mobile:runtime', probe: 'perf' }),
    ).toBe('test-env');
    expect(
      classifyFindingOwner({ id: 'load:requires-allow-load', probe: 'load' }),
    ).toBe('test-env');
    expect(
      classifyFindingOwner({ id: 'perf:mobile:long-tasks', probe: 'perf' }),
    ).toBe('app-code');
    expect(
      classifyFindingOwner({ id: 'quality:smoke', probe: 'quality' }),
    ).toBe('app-code');
  });

  test('buildFindingReproCommand 生成安全可复制命令 (本地用 --local 不泄漏临时端口)', () => {
    expect(
      buildFindingReproCommand({
        id: 'sec:hsts',
        probe: 'sec',
        targetUrl: 'https://qipao.world/',
        bridgeMode: 'url',
        strict: true,
      }),
    ).toBe('rim https://qipao.world/ --only sec --rule sec:hsts --strict');

    expect(
      buildFindingReproCommand({
        id: 'proto:html-br-budget',
        probe: 'proto',
        targetUrl: 'http://127.0.0.1:54321/',
        bridgeMode: 'module',
        strict: true,
      }),
    ).toBe('rim --local --only proto --rule proto:html-br-budget --strict');

    expect(
      buildFindingReproCommand({
        id: 'lighthouse:mobile:long-tasks',
        probe: 'lighthouse',
        targetUrl: 'http://127.0.0.1:54321/',
        bridgeMode: 'static',
        route: '/en',
        strict: true,
      }),
    ).toBe(
      'rim --local --path /en --only perf --device mobile --rule lighthouse:mobile:long-tasks --strict',
    );

    expect(
      buildFindingReproCommand({
        id: 'lighthouse:mobile:waived:meta-viewport',
        probe: 'lighthouse',
        targetUrl: 'http://127.0.0.1:54321/',
        bridgeMode: 'static',
      }),
    ).toBe('rim --local --only perf --device mobile --rule meta-viewport');

    const loadNoAllow = buildFindingReproCommand({
      id: 'load:error-rate',
      probe: 'load',
      targetUrl: 'https://example.com/',
      bridgeMode: 'url',
      allowLoad: false,
    });
    expect(loadNoAllow).not.toContain('--allow-load');
    const loadAllow = buildFindingReproCommand({
      id: 'load:error-rate',
      probe: 'load',
      targetUrl: 'https://example.com/',
      bridgeMode: 'url',
      allowLoad: true,
    });
    expect(loadAllow).toContain('--allow-load');
  });
});

describe('单条靶向复测 (--rule) 与零假绿守卫', () => {
  test('--rule sec:csp-missing 跳过浏览器与其他探针, 修复前后精准判红/判绿', async () => {
    const dir = makeTmpDir('rim-rule-sec-');
    writeFileSync(
      join(dir, 'app.mjs'),
      [
        'export default {',
        '  fetch() {',
        '    return new Response("<!doctype html><html><body>ok</body></html>", {',
        '      headers: { "Content-Type": "text/html", "X-Content-Type-Options": "nosniff" }',
        '    });',
        '  }',
        '};',
      ].join('\n'),
    );
    writeFileSync(
      join(dir, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'module', entry: './app.mjs' },
        sec: { requireHeaders: ['content-security-policy'] },
      }),
    );

    let chromeCalled = false;
    const failReport = await runRim(
      { cwd: dir, rules: ['sec:csp-missing'], strict: true, locale: 'en' },
      {
        resolveChrome: () => {
          chromeCalled = true;
          return { path: '/mock/chrome', source: 'standard' };
        },
      },
    );
    expect(chromeCalled).toBe(false);
    expect(failReport.passed).toBe(false);
    expect(failReport.rules).toEqual(['sec:csp-missing']);
    expect(failReport.probes.map((p) => p.id)).toEqual(['sec']);
    expect(failReport.verdict.failures[0]?.id).toBe('sec:csp-missing');
    expect(failReport.verdict.failures[0]?.owner).toBe('app-code');
    expect(failReport.verdict.failures[0]?.repro).toContain(
      '--only sec --rule sec:csp-missing --strict',
    );
    expect(/[\u4e00-\u9fff]/.test(JSON.stringify(failReport))).toBe(false);

    writeFileSync(
      join(dir, 'app-fixed.mjs'),
      [
        'export default {',
        '  fetch() {',
        '    return new Response("<!doctype html><html><body>ok</body></html>", {',
        '      headers: {',
        '        "Content-Type": "text/html",',
        "        \"Content-Security-Policy\": \"default-src 'none'; script-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'\",",
        '        "X-Content-Type-Options": "nosniff"',
        '      }',
        '    });',
        '  }',
        '};',
      ].join('\n'),
    );
    writeFileSync(
      join(dir, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'module', entry: './app-fixed.mjs' },
        sec: { requireHeaders: ['content-security-policy'] },
      }),
    );

    const passReport = await runRim({
      cwd: dir,
      rules: ['sec:csp-missing'],
      strict: true,
      locale: 'en',
    });
    expect(passReport.passed).toBe(true);
    expect(passReport.verdict.executedCount).toBe(1);
    expect(
      passReport.verdict.checks.find((c) => c.id === 'sec:csp-missing')?.status,
    ).toBe('pass');
  });

  test('--rule perf:mobile:long-tasks 自动收敛单端 mobile 并隔离其他未达标类别', async () => {
    const dir = makeTmpDir('rim-rule-perf-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');

    const ranDevices: string[] = [];
    const report = await runRim(
      {
        cwd: dir,
        rules: ['perf:mobile:long-tasks'],
        strict: true,
        writeReports: false,
        noiseRetries: 0,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        launchChromeFn: async () => ({
          port: 19222,
          chromePath: '/mock/chrome',
          cleanup: async () => {},
        }),
        lighthouseRunner: async ({ preset }) => {
          ranDevices.push(preset);
          return { lhr: makeLhr({ perf: 0.99, a11y: 0.5, longTasks: [] }) };
        },
      },
    );

    expect(ranDevices).toEqual(['mobile']);
    expect(report.devices).toEqual(['mobile']);
    expect(report.probes.map((p) => p.id)).toEqual(['perf']);
    expect(report.passed).toBe(true);
    expect(report.verdict.executedCount).toBe(1);
  });

  test('--rule 零假绿: 未知规则、HTTP HSTS、未配置路由与无前缀 Lighthouse 子审计均精准裁定', async () => {
    const dir = makeTmpDir('rim-rule-strict-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');

    const typo = await runRim({
      cwd: dir,
      rules: ['proto:does-not-exist'],
      strict: true,
      locale: 'en',
    });
    expect(typo.passed).toBe(false);
    expect(
      typo.verdict.failures.some((f) => f.code === 'NO_CHECKS_EXECUTED'),
    ).toBe(true);

    const hstsOnHttp = await runRim({
      cwd: dir,
      rules: ['sec:hsts'],
      strict: true,
      locale: 'en',
    });
    expect(hstsOnHttp.passed).toBe(false);
    expect(
      hstsOnHttp.verdict.failures.some((f) => f.code === 'SKIP_IN_STRICT_MODE'),
    ).toBe(true);

    const unconfiguredRoute = await runRim({
      cwd: dir,
      rules: ['proto:route:/not-configured'],
      strict: true,
      locale: 'en',
    });
    expect(unconfiguredRoute.passed).toBe(false);

    const mockDeps = (hasViolation: boolean) => ({
      resolveChrome: () => ({
        path: '/mock/chrome',
        source: 'standard' as const,
      }),
      launchChromeFn: async () => ({
        port: 19222,
        chromePath: '/mock/chrome',
        cleanup: async () => {},
      }),
      lighthouseRunner: async () => ({
        lhr: makeLhr({
          extraAudits: {
            'meta-viewport': {
              title: hasViolation ? 'Disables zoom' : 'Has viewport',
              score: hasViolation ? 0 : 1,
              scoreDisplayMode: 'binary',
              ...(hasViolation ? { displayValue: 'user-scalable=no' } : {}),
            },
          },
        }),
      }),
    });

    const bad = await runRim(
      {
        cwd: dir,
        only: ['perf'],
        devices: ['mobile'],
        rules: ['meta-viewport'],
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      mockDeps(true),
    );
    expect(bad.passed).toBe(false);
    expect(bad.verdict.failures.some((f) => f.id === 'meta-viewport')).toBe(
      true,
    );

    const good = await runRim(
      {
        cwd: dir,
        only: ['perf'],
        devices: ['mobile'],
        rules: ['meta-viewport'],
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      mockDeps(false),
    );
    expect(good.passed).toBe(true);
    expect(good.verdict.executedCount).toBe(1);
  });
});

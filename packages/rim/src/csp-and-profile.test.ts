import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  SITE_PROFILE_THRESHOLDS,
  assessBorderlinePerfFailure,
  auditCspHeader,
  detectDefaultStaticDir,
  extractBaselineEntry,
  mergeDeviceThresholds,
  runRim,
  runSecProbe,
  startTargetBridge,
  validateRimConfig,
} from './index.ts';

const tmpDirs: string[] = [];

function allocTmp(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    const dir = tmpDirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeLhr(opts: {
  perf: number;
  a11y?: number;
  longTasks?: number;
}): Record<string, unknown> {
  const longTaskItems = Array.from({ length: opts.longTasks ?? 0 }, (_, i) => ({
    url: `https://ui.example.test/chunk-${i}.js`,
    startTime: 100 + i * 80,
    duration: 75,
  }));
  return {
    categories: {
      performance: { score: opts.perf / 100 },
      accessibility: { score: (opts.a11y ?? 96) / 100 },
      'best-practices': { score: 0.96 },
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
        score: longTaskItems.length === 0 ? 1 : 0,
        scoreDisplayMode: 'informative',
        details: { items: longTaskItems },
      },
      'mainthread-work-breakdown': { details: { items: [] } },
      'bootup-time': { details: { items: [] } },
    },
  };
}

describe('1. CSP style-src-elem / style-src-attr 细粒度审计与 WARN 豁免闭环', () => {
  test('严格 script-src + 收敛 style-src-elem + 仅 style-src-attr unsafe-inline 时不误报 WARN', () => {
    const cases = [
      "default-src 'none'; script-src 'self'; style-src 'self'; style-src-elem 'self' 'sha256-abc123='; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'self'",
      "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; style-src-elem 'self' 'sha256-abc123='; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'self'",
      "default-src 'none'; script-src 'self'; style-src-elem 'self' 'nonce-xyz789'; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'self'",
      "frame-ancestors 'none', default-src 'none'; script-src 'self'; style-src-elem 'self' 'sha256-abc123='; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'",
    ];
    for (const csp of cases) {
      const res = auditCspHeader(csp, 'en', true);
      expect(
        res.findings.some((f) => f.id === 'sec:csp-style-unsafe-inline'),
      ).toBe(false);
      expect(res.findings.every((f) => f.status === 'PASS')).toBe(true);
    }
  });

  test('script-src 不严格或 style-src-elem 开放裸 unsafe-inline 时仍必须发出 WARN', () => {
    const mustWarn = [
      "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src-elem 'self' 'sha256-abc='; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self' 'unsafe-eval'; style-src-elem 'self' 'sha256-abc='; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self'; script-src-attr 'unsafe-inline'; style-src-elem 'self' 'sha256-abc='; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self'; style-src 'self'; style-src-elem 'self' 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "script-src 'self'; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self'; style-src-elem *; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self'; style-src-elem https:; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      "default-src 'none'; script-src 'self'; style-src-elem 'self' data:; style-src-attr 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
    ];
    for (const csp of mustWarn) {
      const res = auditCspHeader(csp, 'en', true);
      expect(
        res.findings.some(
          (f) => f.id === 'sec:csp-style-unsafe-inline' && f.status === 'WARN',
        ),
      ).toBe(true);
    }

    // script-src-attr 'unsafe-inline' 必须判 FAIL 且绝不能误发 sec:csp-script-inline-safe PASS
    const badScriptAttr = auditCspHeader(
      "default-src 'none'; script-src 'self'; script-src-attr 'unsafe-inline'; style-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'",
      'en',
      true,
    );
    expect(
      badScriptAttr.findings.some(
        (f) => f.id === 'sec:csp-script-unsafe-inline' && f.status === 'FAIL',
      ),
    ).toBe(true);
    expect(
      badScriptAttr.findings.some((f) => f.id === 'sec:csp-script-inline-safe'),
    ).toBe(false);

    // 多策略交集: 第二条策略以 script-src-attr 'none' 拦截时应通过; 混合大小写指令与尾分号亦正确解析
    const multiIntersect = auditCspHeader(
      "DEFAULT-SRC 'unsafe-inline'; SCRIPT-SRC 'self'; script-src-attr 'unsafe-inline'; STYLE-SRC-ELEM 'self'; STYLE-SRC-ATTR 'unsafe-inline'; OBJECT-SRC 'none'; BASE-URI 'self'; FRAME-ANCESTORS 'none';, script-src-attr 'none'",
      'en',
      true,
    );
    expect(
      multiIntersect.findings.some(
        (f) => f.id === 'sec:csp-script-inline-safe' && f.status === 'PASS',
      ),
    ).toBe(true);
    expect(
      multiIntersect.findings.some(
        (f) => f.id === 'sec:csp-style-unsafe-inline',
      ),
    ).toBe(false);
  });

  test('waivers[] 豁免 WARN 级 sec:csp-style-unsafe-inline 后置 WAIVED 并从 secWarnings 扣除', async () => {
    const baseHeaders = {
      'content-security-policy':
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'self'; frame-ancestors 'self'",
      'strict-transport-security': 'max-age=31536000; includeSubDomains',
      'x-content-type-options': 'nosniff',
      'x-frame-options': 'SAMEORIGIN',
      'referrer-policy': 'no-referrer',
      'cross-origin-opener-policy': 'same-origin',
      'permissions-policy': 'camera=()',
    };

    const unwaived = await runSecProbe({
      targetUrl: 'https://ui.example.test/',
      headers: baseHeaders,
      timeoutMs: 5000,
      locale: 'en',
    });
    expect(unwaived.status).toBe('WARN');
    expect(unwaived.metrics.warnings).toBe(1);
    expect(unwaived.metrics.waived).toBe(0);

    const waived = await runSecProbe({
      targetUrl: 'https://ui.example.test/',
      headers: baseHeaders,
      waivers: [
        {
          ruleId: ' sec:csp-style-unsafe-inline ',
          probe: 'sec',
          reason:
            'Emotion CSS-in-JS static Storybook requires runtime style tags',
        },
      ],
      timeoutMs: 5000,
      locale: 'en',
    });
    expect(waived.status).toBe('PASS');
    expect(waived.metrics.warnings).toBe(0);
    expect(waived.metrics.waived).toBe(1);
    expect(
      waived.findings.find((f) => f.id === 'sec:csp-style-unsafe-inline')
        ?.status,
    ).toBe('WAIVED');

    const work = allocTmp('rim-warn-waiver-');
    writeFileSync(
      join(work, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        waivers: [
          {
            ruleId: 'sec:csp-style-unsafe-inline',
            reason: 'Emotion CSS-in-JS static docs',
          },
        ],
      }),
    );
    const report = await runRim(
      {
        cwd: work,
        url: 'https://ui.example.test/',
        preset: 'quick',
        strict: true,
        locale: 'en',
      },
      {
        fetchFn: (async () =>
          new Response(
            '<!doctype html><html lang="en"><body>ok</body></html>',
            {
              status: 200,
              headers: {
                ...baseHeaders,
                'content-type': 'text/html; charset=utf-8',
                'cache-control': 'no-cache',
                vary: 'Accept-Encoding',
                etag: '"v1"',
              },
            },
          )) as unknown as typeof fetch,
      },
    );
    expect(report.passed).toBe(true);
    expect(
      report.verdict.warnings.some(
        (w) => w.id === 'sec:csp-style-unsafe-inline',
      ),
    ).toBe(false);
    expect(
      report.verdict.waived.some((w) => w.id === 'sec:csp-style-unsafe-inline'),
    ).toBe(true);
    const baseline = extractBaselineEntry(report);
    expect(baseline.metrics.secWarnings).toBe(0);
    expect(baseline.runtime?.profile).toBe('landing');
  });
});

describe('2. perf 分端阈值覆盖 (perf.{mobile,desktop}) 与显式 siteProfile', () => {
  test('配置校验、优先级合并与显式 siteProfile 阈值映射 (缺省永不降标)', () => {
    const valid = validateRimConfig(
      {
        schemaVersion: 1,
        siteProfile: 'docs-spa',
        budgets: { lighthouse: { minPerf: 82, maxLongTasks: 3 } },
        perf: {
          mobile: { minPerf: 72, maxLongTasks: 5, maxTbtMs: 450 },
          desktop: { minPerf: 92, maxLongTasks: 0 },
        },
      },
      'en',
    );
    expect(valid.siteProfile).toBe('docs-spa');
    expect(() => validateRimConfig({ siteProfile: 'storybook' }, 'en')).toThrow(
      /siteProfile/i,
    );
    expect(() =>
      validateRimConfig({ perf: { mobile: { minPerf: 150 } } }, 'en'),
    ).toThrow(/perf\.mobile\.minPerf/i);

    const defaultDev = mergeDeviceThresholds({}, {});
    expect(defaultDev.mobile).toEqual(SITE_PROFILE_THRESHOLDS.landing.mobile);
    expect(defaultDev.desktop).toEqual(SITE_PROFILE_THRESHOLDS.landing.desktop);

    const docsOnly = mergeDeviceThresholds({ siteProfile: 'docs-spa' }, {});
    expect(docsOnly.mobile.performance).toBe(70);
    expect(docsOnly.mobile.maxLongTasks).toBe(4);
    expect(docsOnly.mobile.accessibility).toBe(90);
    expect(docsOnly.desktop.performance).toBe(85);
    expect(docsOnly.desktop.maxLongTasks).toBe(2);

    const merged = mergeDeviceThresholds(valid, {
      deviceThresholds: { mobile: { minPerf: 76 } },
    });
    expect(merged.mobile.performance).toBe(76);
    expect(merged.mobile.maxLongTasks).toBe(5);
    expect(merged.mobile.maxTbtMs).toBe(450);
    expect(merged.desktop.performance).toBe(92);
    expect(merged.desktop.maxLongTasks).toBe(0);

    const cliGlobal = mergeDeviceThresholds(valid, { minPerf: 88 });
    expect(cliGlobal.mobile.performance).toBe(88);
    expect(cliGlobal.desktop.performance).toBe(88);
  });

  test('runRim 端到端应用分端门槛、写入 report.siteProfile / report.runtime.profile 并驱动边缘重跑', async () => {
    const work = allocTmp('rim-profile-e2e-');
    mkdirSync(join(work, 'storybook-static'), { recursive: true });
    writeFileSync(
      join(work, 'storybook-static', 'index.html'),
      '<!doctype html><html lang="en"><body>Storybook</body></html>',
    );
    writeFileSync(
      join(work, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        siteProfile: 'docs-spa',
        perf: {
          mobile: { minPerf: 72, maxLongTasks: 3 },
          desktop: { minPerf: 92, maxLongTasks: 0 },
        },
      }),
    );

    let mobileAttempts = 0;
    const report = await runRim(
      {
        cwd: work,
        only: ['perf'],
        strict: true,
        writeReports: false,
        noiseRetries: 1,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'option' }),
        launchChromeFn: async () => ({
          port: 19222,
          chromePath: '/mock/chrome',
          cleanup: async () => {},
        }),
        lighthouseRunner: async (input) => {
          if (input.preset === 'mobile') {
            mobileAttempts += 1;
            return {
              lhr: makeLhr({
                perf: mobileAttempts === 1 ? 70 : 75,
                longTasks: 2,
              }),
            };
          }
          return { lhr: makeLhr({ perf: 95, longTasks: 0 }) };
        },
      },
    );

    expect(report.passed).toBe(true);
    expect(report.siteProfile).toBe('docs-spa');
    expect(report.runtime.profile).toBe('docs-spa');
    expect(report.deviceThresholds.mobile.performance).toBe(72);
    expect(report.deviceThresholds.desktop.performance).toBe(92);
    expect(mobileAttempts).toBe(2);
    const mobileSum = report.lighthouse.summaries.find(
      (s) => s.preset === 'mobile',
    );
    expect(mobileSum?.stabilization?.stabilized).toBe(true);

    const landingAssess = assessBorderlinePerfFailure(
      mobileSum!,
      SITE_PROFILE_THRESHOLDS.landing.mobile,
    );
    expect(landingAssess.passed).toBe(false);
    expect(landingAssess.retryable).toBe(false);

    // 显式 CLI --site-profile 失败时的 repro 命令必须保留 --site-profile 以精准复现
    const failReport = await runRim(
      {
        url: 'https://ui.example.test/',
        only: ['perf'],
        devices: ['mobile'],
        siteProfile: 'docs-spa',
        strict: true,
        writeReports: false,
        noiseRetries: 0,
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
        lighthouseRunner: async () => ({
          lhr: makeLhr({ perf: 60, longTasks: 5 }),
        }),
      },
    );
    expect(failReport.passed).toBe(false);
    expect(
      failReport.verdict.failures.every((f) =>
        f.repro?.includes('--site-profile docs-spa'),
      ),
    ).toBe(true);
  });
});

describe('3. 零配置静态产物目录探测补全 (storybook-static / .vitepress/dist)', () => {
  test('按优先级探测 storybook-static 与 .vitepress/dist 并优先于 public', async () => {
    const sbWork = allocTmp('rim-sb-static-');
    mkdirSync(join(sbWork, 'public'), { recursive: true });
    mkdirSync(join(sbWork, 'storybook-static'), { recursive: true });
    writeFileSync(join(sbWork, 'public', 'index.html'), '<h1>public</h1>');
    writeFileSync(
      join(sbWork, 'storybook-static', 'index.html'),
      '<h1>storybook</h1>',
    );
    expect(detectDefaultStaticDir(sbWork)).toBe(
      join(sbWork, 'storybook-static'),
    );

    const vpWork = allocTmp('rim-vp-static-');
    mkdirSync(join(vpWork, '.vitepress', 'dist'), { recursive: true });
    writeFileSync(
      join(vpWork, '.vitepress', 'dist', 'index.html'),
      '<h1>vitepress</h1>',
    );
    expect(detectDefaultStaticDir(vpWork)).toBe(
      join(vpWork, '.vitepress', 'dist'),
    );

    const target = await startTargetBridge({
      projectRoot: vpWork,
      localOnly: true,
      locale: 'en',
    });
    try {
      expect(target.mode).toBe('static');
      const res = await fetch(target.url);
      expect(res.status).toBe(200);
      expect(await res.text()).toContain('vitepress');
    } finally {
      await target.stop();
    }
  });
});

/**
 * `@iyowei/site-gate` ADR 0034 `--strict` 防假绿策略、三类桥接与发布白名单单测。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  PACK_FILES_EXPECTED,
  judgeRelease,
} from '../scripts/verify-release.ts';
import {
  SiteGateError,
  diagnoseSiteGate,
  evaluateGateVerdict,
  extractLighthouseSummary,
  isSiteGateError,
  probeLighthousePackage,
  runHttpGate,
  runSiteGate,
} from './index.ts';
import type {
  HttpGateResult,
  LighthousePresetSummary,
  SmokeGateResult,
} from './types.ts';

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

function makeCleanLhr(
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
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
    },
    ...overrides,
  };
}

describe('ADR 0034: --strict 防假绿 SKIP 裁定引擎', () => {
  const passHttp: HttpGateResult = {
    status: 'pass',
    routes: [
      {
        url: 'http://127.0.0.1/',
        path: '/',
        method: 'GET',
        status: 200,
        ttfbMs: 4,
        contentEncoding: 'br',
        headers: {},
        missingRequiredHeaders: [],
        missingWarnHeaders: [],
        passed: true,
      },
    ],
    elapsedMs: 4,
  };
  const passSmoke: SmokeGateResult = {
    status: 'pass',
    mode: 'cdp',
    pageExceptions: [],
    consoleErrors: [],
    failedRequests: [],
    steps: [],
    elapsedMs: 100,
  };
  const cleanSummary: LighthousePresetSummary = extractLighthouseSummary({
    lhr: makeCleanLhr(),
    preset: 'mobile',
    elapsedMs: 500,
  });

  test('缺失分数 (null) 产生的 SKIP 在 --strict 下判红 (SKIP_IN_STRICT_MODE), allowlist 可精准豁免', () => {
    const missingPerf = extractLighthouseSummary({
      lhr: makeCleanLhr({
        categories: {
          performance: { score: null },
          accessibility: { score: 1 },
          'best-practices': { score: 1 },
          seo: { score: 1 },
        },
      }),
      preset: 'mobile',
      elapsedMs: 500,
    });

    const strictVerdict = evaluateGateVerdict({
      strict: true,
      thresholds: {
        performance: 95,
        accessibility: 95,
        bestPractices: 95,
        seo: 95,
        maxLongTasks: 0,
      },
      http: passHttp,
      lighthouseStatus: 'pass',
      lighthouseSummaries: [missingPerf],
      smoke: passSmoke,
      locale: 'en',
    });
    expect(strictVerdict.passed).toBe(false);
    expect(
      strictVerdict.failures.some((f) => f.code === 'SKIP_IN_STRICT_MODE'),
    ).toBe(true);

    const allowlisted = evaluateGateVerdict({
      strict: true,
      strictAllowSkip: ['lighthouse:mobile:performance'],
      thresholds: {
        performance: 95,
        accessibility: 95,
        bestPractices: 95,
        seo: 95,
        maxLongTasks: 0,
      },
      http: passHttp,
      lighthouseStatus: 'pass',
      lighthouseSummaries: [missingPerf],
      smoke: passSmoke,
      locale: 'en',
    });
    expect(allowlisted.passed).toBe(true);
  });

  test('全部闸门被禁用导致 executedCount === 0 时 --strict 以 NO_CHECKS_EXECUTED 拦停', () => {
    const emptyVerdict = evaluateGateVerdict({
      strict: true,
      thresholds: {
        performance: 90,
        accessibility: 90,
        bestPractices: 90,
        seo: 90,
        maxLongTasks: 0,
      },
      http: { status: 'disabled', routes: [], elapsedMs: 0 },
      lighthouseStatus: 'disabled',
      lighthouseSummaries: [],
      smoke: {
        status: 'disabled',
        mode: 'disabled',
        pageExceptions: [],
        consoleErrors: [],
        failedRequests: [],
        steps: [],
        elapsedMs: 0,
      },
      locale: 'en',
    });
    expect(emptyVerdict.passed).toBe(false);
    expect(emptyVerdict.failures[0]?.code).toBe('NO_CHECKS_EXECUTED');
  });

  test('lhr.runtimeError 必判红, 显式 disabled 单项不影响 --strict 通过', () => {
    const errored = extractLighthouseSummary({
      lhr: makeCleanLhr({
        runtimeError: {
          code: 'FAILED_DOCUMENT_REQUEST',
          message: 'ERR_CONNECTION_REFUSED',
        },
      }),
      preset: 'desktop',
      elapsedMs: 200,
    });
    const failed = evaluateGateVerdict({
      strict: true,
      thresholds: {
        performance: 90,
        accessibility: 90,
        bestPractices: 90,
        seo: 90,
        maxLongTasks: 0,
      },
      http: passHttp,
      lighthouseStatus: 'pass',
      lighthouseSummaries: [errored],
      smoke: passSmoke,
      locale: 'en',
    });
    expect(failed.passed).toBe(false);
    expect(
      failed.failures.some((f) => f.code === 'LIGHTHOUSE_RUNTIME_ERROR'),
    ).toBe(true);

    const ok = evaluateGateVerdict({
      strict: true,
      thresholds: {
        performance: 98,
        accessibility: 100,
        bestPractices: 100,
        seo: 100,
        maxLongTasks: 0,
      },
      http: passHttp,
      lighthouseStatus: 'pass',
      lighthouseSummaries: [cleanSummary],
      smoke: {
        status: 'disabled',
        mode: 'disabled',
        pageExceptions: [],
        consoleErrors: [],
        failedRequests: [],
        steps: [],
        elapsedMs: 0,
      },
      locale: 'zh',
    });
    expect(ok.passed).toBe(true);
    expect(ok.disabled.map((d) => d.id)).toEqual(['smoke']);
  });
});

describe('runSiteGate / diagnoseSiteGate / verify-release 全链路集成', () => {
  test('内置可编程 lighthouse@13.7.0 直接解析且 doctor 返回完整诊断', () => {
    const probe = probeLighthousePackage();
    expect(probe.available).toBe(true);
    expect(probe.version).toBe('13.7.0');

    const dir = makeTmpDir('sg-doc-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');
    const doc = diagnoseSiteGate({ cwd: dir, locale: 'en' });
    expect(doc.lighthouse.available).toBe(true);
    expect(doc.defaultBridge.detected).toBe(true);
    expect(doc.defaultBridge.mode).toBe('static');
  });

  test('零配置自动静态桥接 + 注入 Lighthouse/Smoke + AbortSignal 取消', async () => {
    const dir = makeTmpDir('sg-auto-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(
      join(dir, 'dist', 'index.html'),
      '<!doctype html><html><body>ok</body></html>',
    );

    const report = await runSiteGate(
      {
        cwd: dir,
        presets: ['mobile'],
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
        runSmokeFn: async ({ targetUrl }) => ({
          status: 'pass',
          mode: 'cdp',
          finalUrl: targetUrl,
          pageExceptions: [],
          consoleErrors: [],
          failedRequests: [],
          steps: [],
          elapsedMs: 12,
        }),
      },
    );

    expect(report.passed).toBe(true);
    expect(report.bridge.mode).toBe('static');
    expect(/[\u4e00-\u9fff]/.test(JSON.stringify(report))).toBe(false);

    // AbortSignal 立即中断返回 CANCELLED
    const ac = new AbortController();
    ac.abort();
    let cancelErr: unknown;
    try {
      await runSiteGate({ cwd: dir, signal: ac.signal, locale: 'en' });
    } catch (e) {
      cancelErr = e;
    }
    expect(isSiteGateError(cancelErr)).toBe(true);
    expect((cancelErr as SiteGateError).code).toBe('CANCELLED');
  });

  test('module 桥接支持 factory + beforeStart, command 桥接支持 PORT 注入并清理子进程', async () => {
    const dir = makeTmpDir('sg-bridges-');
    writeFileSync(
      join(dir, 'app.mjs'),
      [
        'let calls = 0;',
        'export function resetCache() { calls += 1; }',
        'export function createApp() {',
        '  return { fetch() { return new Response("ok:" + calls, { headers: { "Content-Type": "text/html", "X-Content-Type-Options": "nosniff", "Content-Security-Policy": "default-src \'none\'", "Referrer-Policy": "no-referrer" } }); } };',
        '}',
      ].join('\n'),
    );
    writeFileSync(
      join(dir, 'site-gate.config.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: {
          type: 'module',
          entry: './app.mjs',
          export: 'createApp',
          exportKind: 'factory',
          beforeStart: 'resetCache',
        },
        http: {
          enabled: true,
          requireSecurityHeaders: [
            'x-content-type-options',
            'content-security-policy',
          ],
        },
      }),
    );

    const modReport = await runSiteGate({
      cwd: dir,
      only: ['http'],
      strict: true,
      locale: 'en',
    });
    expect(modReport.passed).toBe(true);
    expect(modReport.bridge.mode).toBe('module');
    expect(modReport.http.status).toBe('pass');

    // command 桥接实跑临时 HTTP 服务器 (按 PORT 监听并在 stop() 回收)
    const cmdSrv = join(dir, 'cmd-srv.mjs');
    writeFileSync(
      cmdSrv,
      [
        "import { createServer } from 'node:http';",
        'const srv = createServer((_req, res) => {',
        "  res.writeHead(200, { 'Content-Type': 'text/html', 'X-Content-Type-Options': 'nosniff', 'Content-Security-Policy': \"default-src 'none'\", 'Referrer-Policy': 'no-referrer' });",
        "  res.end('<h1>cmd</h1>');",
        '});',
        "srv.listen(Number(process.env.PORT), '127.0.0.1');",
      ].join('\n'),
    );
    writeFileSync(
      join(dir, 'site-gate.config.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: {
          type: 'command',
          argv: [process.execPath, cmdSrv],
          readyTimeoutMs: 10_000,
        },
      }),
    );
    const cmdReport = await runSiteGate({
      cwd: dir,
      only: ['http'],
      strict: true,
      locale: 'en',
    });
    expect(cmdReport.passed).toBe(true);
    expect(cmdReport.bridge.mode).toBe('command');

    // 安全拦截: module.entry 企图逃出项目根目录
    writeFileSync(
      join(dir, 'site-gate.config.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'module', entry: '../escape.mjs' },
      }),
    );
    let caught: unknown;
    try {
      await runSiteGate({ cwd: dir, only: ['http'], locale: 'en' });
    } catch (e) {
      caught = e;
    }
    expect(isSiteGateError(caught)).toBe(true);
    expect((caught as SiteGateError).code).toBe('BRIDGE_FAILED');
  });

  test('runHttpGate 与 verify-release 判定契约', async () => {
    const res = await runHttpGate({
      targetUrl: 'http://127.0.0.1:9999/',
      config: { requireSecurityHeaders: ['content-security-policy'] },
      timeoutMs: 5000,
      locale: 'en',
      fetchFn: (async () =>
        new Response('ok', {
          status: 200,
          headers: { 'X-Content-Type-Options': 'nosniff' },
        })) as unknown as typeof fetch,
    });
    expect(res.status).toBe('fail');
    expect(res.routes[0]?.missingRequiredHeaders).toEqual([
      'content-security-policy',
    ]);

    const sha = 'a'.repeat(64);
    const commit = 'b'.repeat(40);
    const okVerdict = judgeRelease({
      gitStatus: '',
      gitHead: commit,
      dist: {
        entryExists: true,
        entrySize: 1024,
        entrySha256: sha,
        manifestExists: true,
        manifest: {
          schemaVersion: 1,
          commit,
          dirty: false,
          entrySha256: sha,
          builtAt: '2026-12-06T00:00:00.000Z',
        },
        manifestIssue: null,
      },
      dtsTsSpecifierHits: [],
      pack: { files: [...PACK_FILES_EXPECTED], issue: null },
    });
    expect(okVerdict.ok).toBe(true);
  });
});

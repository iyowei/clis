/**
 * `@iyowei/rim` 复审探针边界回归测试 (`probes-hardening.test.ts`):
 * 覆盖 `h2load` 文本输出解析、Lighthouse `long-tasks`/`tbt`/`cls` 豁免一致性、
 * 以及原生 CDP WebSocket 模拟下的 H2/H3 路径 MTU 黑洞与双失败判红。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  evaluateGateVerdict,
  parseH2loadOutput,
  runH2H3MtuProbe,
  runRim,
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

async function runMockH2H3Scenario(scenario: 'blackhole' | 'both-fail') {
  let launchIdx = 0;
  const servers: Array<ReturnType<typeof Bun.serve>> = [];
  try {
    return await runH2H3MtuProbe({
      targetUrl: 'https://demo.example.test/',
      chromePath: '/mock/chrome',
      timeoutMs: 3000,
      locale: 'en',
      launchChromeFn: async ({ extraFlags }) => {
        const isH3 = (extraFlags ?? []).includes('--enable-quic');
        const myIdx = launchIdx;
        launchIdx += 1;
        const srv = Bun.serve({
          hostname: '127.0.0.1',
          port: 0,
          fetch(req, server) {
            const u = new URL(req.url);
            if (u.pathname === '/json/list') {
              return Response.json([
                {
                  type: 'page',
                  webSocketDebuggerUrl: `ws://127.0.0.1:${String(server.port)}/cdp/${myIdx}`,
                },
              ]);
            }
            if (server.upgrade(req)) return;
            return new Response('not found', { status: 404 });
          },
          websocket: {
            message(ws, raw) {
              const msg = JSON.parse(String(raw)) as {
                id: number;
                method: string;
              };
              if (msg.method === 'Page.navigate') {
                ws.send(JSON.stringify({ id: msg.id, result: {} }));
                ws.send(
                  JSON.stringify({
                    method: 'Network.requestWillBeSent',
                    params: {
                      requestId: 'r1',
                      request: { url: 'https://demo.example.test/' },
                    },
                  }),
                );
                const failThisRun = isH3 || scenario === 'both-fail';
                ws.send(
                  JSON.stringify({
                    method: 'Network.responseReceived',
                    params: {
                      requestId: 'r1',
                      response: {
                        url: 'https://demo.example.test/',
                        status: 200,
                        protocol: isH3 ? 'h3' : 'h2',
                      },
                    },
                  }),
                );
                ws.send(
                  JSON.stringify(
                    failThisRun
                      ? {
                          method: 'Network.loadingFailed',
                          params: {
                            requestId: 'r1',
                            errorText: isH3
                              ? 'net::ERR_QUIC_PROTOCOL_ERROR'
                              : 'net::ERR_HTTP2_PROTOCOL_ERROR',
                          },
                        }
                      : {
                          method: 'Network.loadingFinished',
                          params: { requestId: 'r1', encodedDataLength: 4096 },
                        },
                  ),
                );
                return;
              }
              if (msg.method === 'Runtime.evaluate') {
                ws.send(
                  JSON.stringify({
                    id: msg.id,
                    result: {
                      result: {
                        value: {
                          ready: true,
                          href: 'https://demo.example.test/',
                        },
                      },
                    },
                  }),
                );
                return;
              }
              ws.send(JSON.stringify({ id: msg.id, result: {} }));
            },
          },
        });
        servers.push(srv);
        return {
          port: srv.port!,
          chromePath: '/mock/chrome',
          cleanup: async () => {
            srv.stop(true);
          },
        };
      },
    });
  } finally {
    for (const s of servers) s.stop(true);
  }
}

describe('探针边界加固: h2load 解析、性能指标豁免与 H2/H3 路径 MTU 黑洞', () => {
  test('parseH2loadOutput 精确解析 RPS、状态码分布与微秒/毫秒延迟', () => {
    const sampleH2load = [
      'finished in 1.25s, 800.00 req/s, 1.20MB/s',
      'requests: 100 total, 100 started, 100 done, 98 succeeded, 2 failed, 0 errored, 0 timeout',
      'status codes: 98 2xx, 0 3xx, 2 4xx, 0 5xx',
      'time for request: 850us 42.50ms 3.20ms 2.10ms 95.00%',
    ].join('\n');
    const parsedH2 = parseH2loadOutput(sampleH2load);
    expect(parsedH2).not.toBeNull();
    expect(parsedH2?.rps).toBe(800);
    expect(parsedH2?.totalRequests).toBe(100);
    expect(parsedH2?.successCount).toBe(98);
    expect(parsedH2?.errorCount).toBe(2);
    expect(parsedH2?.latency.minMs).toBe(0.85);
    expect(parsedH2?.latency.maxMs).toBe(42.5);
  });

  test('verdict-lighthouse 尊重 perf:mobile:long-tasks / tbt / cls 豁免规则', () => {
    const waivedVerdict = evaluateGateVerdict({
      strict: true,
      thresholds: {
        performance: 90,
        accessibility: 90,
        bestPractices: 90,
        seo: 90,
        maxLongTasks: 0,
        maxTbtMs: 50,
        maxCls: 0.05,
      },
      waivers: [
        {
          ruleId: 'perf:mobile:long-tasks',
          reason: 'cold shader accepted',
          probe: 'perf',
        },
        { ruleId: 'perf:mobile:tbt', reason: 'tbt waived', probe: 'perf' },
        { ruleId: 'perf:mobile:cls', reason: 'cls waived', probe: 'perf' },
      ],
      lighthouseStatus: 'pass',
      lighthouseSummaries: [
        {
          preset: 'mobile',
          scores: {
            performance: 99,
            accessibility: 100,
            'best-practices': 100,
            seo: 100,
          },
          metrics: {
            fcp: '0.5s',
            lcp: '0.7s',
            tbt: '80ms',
            tbtMs: 80,
            cls: '0.1',
            clsValue: 0.1,
            si: '0.6s',
            ttfb: '20ms',
            ttfbMs: 20,
          },
          longTasks: [{ url: 'app.js', startMs: 100, durationMs: 55 }],
          longTasksAuditPresent: true,
          mainThreadTop: [],
          bootupTop: [],
          findings: [],
          elapsedMs: 100,
        },
      ],
      http: { status: 'disabled', routes: [], elapsedMs: 0 },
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
    expect(waivedVerdict.passed).toBe(true);
    expect(waivedVerdict.waived.length).toBe(3);
  });

  test('CDP H2/H3 探针准确识别 QUIC 路径 MTU 黑洞且双失败时不误报 PASS', async () => {
    const bh = await runMockH2H3Scenario('blackhole');
    expect(bh.status).toBe('FAIL');
    expect(bh.mtuBlackholeSuspected).toBe(true);

    const bothFail = await runMockH2H3Scenario('both-fail');
    expect(bothFail.status).toBe('FAIL');
    expect(bothFail.mtuBlackholeSuspected).toBe(false);
  });
});

describe('Layer 2 外部 axe 覆盖与 quality 探针启用边界回归', () => {
  test('quality.runAxe: true 优先调外部 axe CLI, 缺失时 full 回退随包 axe-core', async () => {
    const work = allocTmp('rim-ext-axe-');
    mkdirSync(join(work, 'dist'), { recursive: true });
    writeFileSync(
      join(work, 'dist', 'index.html'),
      '<html lang="en"><h1>ok</h1></html>',
    );
    const fakeAxeBin = join(
      work,
      process.platform === 'win32' ? 'fake-axe.cmd' : 'fake-axe.sh',
    );
    if (process.platform === 'win32') {
      writeFileSync(fakeAxeBin, '@echo off\r\necho [{"violations":[]}]\r\n');
    } else {
      writeFileSync(fakeAxeBin, '#!/bin/sh\nprintf \'[{"violations":[]}]\'\n');
      chmodSync(fakeAxeBin, 0o755);
    }

    writeFileSync(
      join(work, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'static', dir: 'dist' },
        quality: { runAxe: true },
      }),
    );
    let builtinAxeCalled = 0;
    const smokePass = async ({ targetUrl }: { targetUrl: string }) => ({
      status: 'pass' as const,
      mode: 'cdp' as const,
      finalUrl: targetUrl,
      pageExceptions: [] as string[],
      consoleErrors: [] as string[],
      failedRequests: [],
      steps: [],
      elapsedMs: 4,
    });
    const stubAxeRunner = async () => {
      builtinAxeCalled += 1;
      return {
        status: 'PASS' as const,
        engine: 'bundled-axe-core' as const,
        axeVersion: '4.14.1',
        violationCount: 0,
        incompleteCount: 0,
        passCount: 12,
        violations: [],
        durationMs: 5,
      };
    };

    const extReport = await runRim(
      {
        cwd: work,
        only: ['quality'],
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        runSmokeFn: smokePass,
        axeRunner: stubAxeRunner,
        resolveAdapterBin: (names) =>
          names.includes('axe') ? fakeAxeBin : null,
      },
    );
    expect(extReport.passed).toBe(true);
    expect(builtinAxeCalled).toBe(0);
    const extQ = extReport.probes.find((p) => p.id === 'quality');
    expect(
      (
        extQ?.evidence.adapters as {
          axe?: { engine?: string; status?: string };
        }
      )?.axe,
    ).toMatchObject({ engine: 'external-axe', status: 'PASS' });
    expect(
      extQ?.findings.some((f) => f.id === 'quality:axe' && f.status === 'PASS'),
    ).toBe(true);

    const fbReport = await runRim(
      {
        cwd: work,
        preset: 'full',
        only: ['quality'],
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        runSmokeFn: smokePass,
        axeRunner: stubAxeRunner,
        resolveAdapterBin: () => null,
      },
    );
    expect(fbReport.passed).toBe(true);
    expect(builtinAxeCalled).toBe(1);
    const fbQ = fbReport.probes.find((p) => p.id === 'quality');
    expect(
      (fbQ?.evidence.adapters as { axe?: { status?: string } })?.axe?.status,
    ).toBe('SKIP');
    expect(fbQ?.metrics.axeViolations).toBe(0);
  }, 20_000);

  test('quality.enabled: false 在 full 档生效且 quality.smoke.argv 在 ci 档自动启用 quality', async () => {
    const work = allocTmp('rim-q-enable-');
    mkdirSync(join(work, 'dist'), { recursive: true });
    writeFileSync(
      join(work, 'dist', 'index.html'),
      '<html lang="en"><h1>ok</h1></html>',
    );
    writeFileSync(
      join(work, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'static', dir: 'dist' },
        quality: { enabled: false },
      }),
    );
    const fullDisabledQ = await runRim(
      {
        cwd: work,
        preset: 'full',
        skip: ['perf', 'load'],
        writeReports: false,
        locale: 'en',
      },
      { resolveChrome: () => ({ path: null, source: 'none' }) },
    );
    expect(fullDisabledQ.disabledProbes).toContain('quality');
    expect(fullDisabledQ.probes.some((p) => p.id === 'quality')).toBe(false);

    writeFileSync(
      join(work, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'static', dir: 'dist' },
        quality: { smoke: { argv: [process.execPath, '--version'] } },
      }),
    );
    const ciSmokeArgv = await runRim(
      {
        cwd: work,
        preset: 'ci',
        skip: ['perf'],
        writeReports: false,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: null, source: 'none' }),
        runSmokeFn: async ({ targetUrl }) => ({
          status: 'pass',
          mode: 'command',
          finalUrl: targetUrl,
          pageExceptions: [],
          consoleErrors: [],
          failedRequests: [],
          steps: [],
          elapsedMs: 3,
        }),
      },
    );
    expect(ciSmokeArgv.probes.some((p) => p.id === 'quality')).toBe(true);
    expect(ciSmokeArgv.smoke.status).toBe('pass');
  }, 20_000);
});

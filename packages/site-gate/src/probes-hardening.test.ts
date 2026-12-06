/**
 * `@iyowei/site-gate` 复审探针边界回归测试 (`probes-hardening.test.ts`):
 * 覆盖 `h2load` 文本输出解析、Lighthouse `long-tasks`/`tbt`/`cls` 豁免一致性、
 * 以及原生 CDP WebSocket 模拟下的 H2/H3 路径 MTU 黑洞与双失败判红。
 */
import { describe, expect, test } from 'bun:test';

import {
  evaluateGateVerdict,
  parseH2loadOutput,
  runH2H3MtuProbe,
} from './index.ts';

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

/**
 * 红军式安全审计 P0 回归测试:
 * - HTML/`Link` 头扫描器抗回溯型 ReDoS (恶意 4 MiB 级响应不再无限阻塞);
 * - 可复制复测命令 (`buildFindingReproCommand`) 禁止 shell 控制符 `&` 裸拼注入;
 * - 原生 CDP 会话采集上限防止恶意页面事件洪泛撑爆宿主内存。
 */
import { describe, expect, test } from 'bun:test';

import {
  CdpClient,
  buildFindingReproCommand,
  parseLinkPreloadHeader,
  scanHtmlResources,
} from './index.ts';

describe('P0: HTML/Link 扫描器 ReDoS 线性时间回归', () => {
  test('恶意未闭合标签/注释/脚本与 Link 头在严格时间预算内完成扫描', () => {
    const htmlSpaces = `<a ${' '.repeat(80_000)}`;
    const htmlScripts = '<script'.repeat(20_000);
    const htmlComments = '<!--'.repeat(40_000);
    const linkLt = '<'.repeat(80_000);

    const t0 = performance.now();
    const r1 = scanHtmlResources(htmlSpaces, 'https://demo.example.test/');
    const r2 = scanHtmlResources(htmlScripts, 'https://demo.example.test/');
    const r3 = scanHtmlResources(htmlComments, 'https://demo.example.test/');
    const r4 = parseLinkPreloadHeader([linkLt], 'https://demo.example.test/');
    const elapsedMs = performance.now() - t0;

    expect(r1.links).toEqual([]);
    expect(r2.links).toEqual([]);
    expect(r3.links).toEqual([]);
    expect(r4).toEqual([]);
    // 修复前每项均为 O(n^2) 回溯, 合计需 >5s; 线性实现应远低于 1s
    expect(elapsedMs).toBeLessThan(1000);
  });

  test('线性扫描器保持 script/注释/属性/相对路径解析语义', () => {
    const scan = scanHtmlResources(
      '<!-- <script src="/dead.js"></script> --><script src="./app.js"></script>' +
        '<style>a{color:red}</style><a href="./ok" id="main">ok</a>',
      'https://example.com/sub/',
    );
    expect(scan.links.map((l) => l.resolvedUrl)).toEqual([
      'https://example.com/sub/app.js',
      'https://example.com/sub/ok',
    ]);
    expect([...scan.domIds]).toContain('main');
    expect(
      parseLinkPreloadHeader(
        ['<../assets/a.wasm>; rel=preload; as=fetch'],
        'https://fdm.qipao.world/bridge/',
      )[0]?.resolvedUrl,
    ).toBe('https://fdm.qipao.world/assets/a.wasm');
  });
});

describe('P0: 复测命令 shell 注入防护', () => {
  test('含 & / ? 的目标 URL、路由与配置路径必须整体单引号转义', () => {
    const injected = buildFindingReproCommand({
      id: 'sec:hsts',
      probe: 'sec',
      targetUrl: 'https://evil.example/?x=1&PATH=.',
      bridgeMode: 'url',
    });
    expect(injected).toBe(
      "rim 'https://evil.example/?x=1&PATH=.' --only sec --rule sec:hsts",
    );
    expect(injected).not.toContain('rim https://evil.example');

    const query = buildFindingReproCommand({
      id: 'sec:hsts',
      probe: 'sec',
      targetUrl: 'https://example.com/search?a=1&b=2',
      bridgeMode: 'url',
    });
    expect(query).toContain("'https://example.com/search?a=1&b=2'");

    const route = buildFindingReproCommand({
      id: 'lighthouse:mobile:long-tasks',
      probe: 'lighthouse',
      targetUrl: 'http://127.0.0.1:54321/',
      bridgeMode: 'static',
      route: '/a?x=1&y=2',
    });
    expect(route).toContain("--path '/a?x=1&y=2'");

    // 纯安全字符仍走零引号可复制形态
    expect(
      buildFindingReproCommand({
        id: 'sec:hsts',
        probe: 'sec',
        targetUrl: 'https://qipao.world/',
        bridgeMode: 'url',
      }),
    ).toBe('rim https://qipao.world/ --only sec --rule sec:hsts');
  });
});

describe('P0: CDP 事件洪泛内存上限回归', () => {
  test('恶意页面大量 console/异常/网络事件被硬性截断与限流', async () => {
    const srv = Bun.serve({
      hostname: '127.0.0.1',
      port: 0,
      fetch(req, server) {
        if (server.upgrade(req)) return;
        return new Response('not found', { status: 404 });
      },
      websocket: {
        message(ws, raw) {
          const msg = JSON.parse(String(raw)) as {
            id?: number;
            method?: string;
          };
          if (msg.method === 'Runtime.enable' && typeof msg.id === 'number') {
            ws.send(JSON.stringify({ id: msg.id, result: {} }));
            const huge = 'A'.repeat(5000);
            for (let i = 0; i < 800; i += 1) {
              ws.send(
                JSON.stringify({
                  method: 'Runtime.consoleAPICalled',
                  params: { type: 'error', args: [{ value: huge }] },
                }),
              );
              ws.send(
                JSON.stringify({
                  method: 'Runtime.exceptionThrown',
                  params: {
                    exceptionDetails: {
                      exception: {
                        description: `\u001b[31mboom-${i}\u001b[0m${huge}`,
                      },
                    },
                  },
                }),
              );
            }
            for (let i = 0; i < 8000; i += 1) {
              ws.send(
                JSON.stringify({
                  method: 'Network.requestWillBeSent',
                  params: {
                    requestId: `r${i}`,
                    request: { url: `https://x.test/${i}` },
                  },
                }),
              );
            }
            for (let i = 0; i < 1200; i += 1) {
              ws.send(
                JSON.stringify({
                  method: 'Network.responseReceived',
                  params: {
                    requestId: `r${i}`,
                    response: {
                      url: `https://x.test/fail/${i}\u001b]52;c;ZXZpbA==\u0007`,
                      status: 500,
                      statusText: 'err',
                    },
                  },
                }),
              );
            }
          }
        },
      },
    });
    let client: CdpClient | null = null;
    try {
      client = await CdpClient.connect(
        `ws://127.0.0.1:${String(srv.port)}/`,
        5000,
      );
      await client.send('Runtime.enable');
      await Bun.sleep(120);
      expect(client.consoleErrors.length).toBeGreaterThan(0);
      expect(client.consoleErrors.length).toBeLessThanOrEqual(300);
      expect(client.pageExceptions.length).toBeLessThanOrEqual(300);
      expect(client.failedRequests.length).toBeLessThanOrEqual(600);
      expect(client.networkRecords.size).toBeLessThanOrEqual(6000);
      for (const err of client.consoleErrors) {
        expect(err.length).toBeLessThanOrEqual(2048);
      }
      for (const ex of client.pageExceptions) {
        expect(ex.includes('\u001b')).toBe(false);
        expect(ex.length).toBeLessThanOrEqual(2048);
      }
      for (const req of client.failedRequests) {
        expect(req.url.includes('\u001b')).toBe(false);
        expect(req.url.length).toBeLessThanOrEqual(2048);
      }
    } finally {
      client?.close();
      srv.stop(true);
    }
  }, 15_000);
});

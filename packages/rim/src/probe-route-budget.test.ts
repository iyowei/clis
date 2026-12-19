/**
 * `rim` 单路由线缆字节预算 (`http.routes[].maxWireBytes`) 回归测试:
 * 覆盖真实 pinned 请求线缆字节测量、`runHttpGate` fetch 路径及配置边界校验。
 */
import { describe, expect, test } from 'bun:test';

import { createServer } from 'node:http';

import { runHttpGate, validateRimConfig } from './index.ts';
import { probeExtraHttpRoutes } from './probe-proto-helpers.ts';
import type { ProbeFinding } from './types.ts';

describe('http.routes[].maxWireBytes 单路由线缆字节预算', () => {
  test('配置校验拒绝越界 maxWireBytes 并接受合法值', () => {
    expect(() =>
      validateRimConfig(
        { http: { routes: [{ path: '/x', maxWireBytes: 0 }] } },
        'en',
      ),
    ).toThrow(/maxWireBytes/);
    expect(() =>
      validateRimConfig(
        { http: { routes: [{ path: '/x', maxWireBytes: 9 * 1024 * 1024 }] } },
        'en',
      ),
    ).toThrow(/maxWireBytes/);
    expect(() =>
      validateRimConfig(
        { http: { routes: [{ path: '/api/summary', maxWireBytes: 65536 }] } },
        'en',
      ),
    ).not.toThrow();
  });

  test('runHttpGate 按响应体字节核验 maxWireBytes 并回报 wireBytes', async () => {
    const wireRes = await runHttpGate({
      targetUrl: 'http://127.0.0.1:9999/',
      config: {
        routes: [
          { path: '/api/summary', maxWireBytes: 50 },
          { path: '/api/ok', maxWireBytes: 512 },
        ],
      },
      timeoutMs: 5000,
      locale: 'en',
      fetchFn: (async (url: unknown) => {
        const isSummary = String(url).endsWith('/api/summary');
        return new Response(isSummary ? 'x'.repeat(100) : 'ok', {
          status: 200,
          headers: { 'Content-Type': 'text/plain' },
        });
      }) as unknown as typeof fetch,
    });
    expect(wireRes.status).toBe('fail');
    const summaryRoute = wireRes.routes.find((r) => r.path === '/api/summary');
    const okRoute = wireRes.routes.find((r) => r.path === '/api/ok');
    expect(summaryRoute?.passed).toBe(false);
    expect(summaryRoute?.failureReason).toContain('wire 100 B > 50 B');
    expect(summaryRoute?.wireBytes).toBe(100);
    expect(okRoute?.passed).toBe(true);
    expect(okRoute?.wireBytes).toBe(2);
  });

  test('probeExtraHttpRoutes 按实际线缆字节核验 maxWireBytes 预算', async () => {
    const srv = createServer((req, res) => {
      const body = 'x'.repeat(req.url === '/api/big' ? 600 : 80);
      res.writeHead(200, {
        'Content-Type': 'application/json',
        'Content-Length': String(Buffer.byteLength(body)),
      });
      res.end(body);
    });
    await new Promise<void>((resolve) => srv.listen(0, '127.0.0.1', resolve));
    const addr = srv.address();
    const port = typeof addr === 'object' && addr !== null ? addr.port : 0;
    const targetUrl = `http://127.0.0.1:${port}/`;
    try {
      const okFindings: ProbeFinding[] = [];
      const okResults = await probeExtraHttpRoutes({
        targetUrl,
        targetOrigin: `http://127.0.0.1:${port}`,
        routes: [{ path: '/api/small', maxWireBytes: 200 }],
        allowLoopback: true,
        timeoutMs: 5000,
        locale: 'en',
        findings: okFindings,
      });
      expect(okResults[0]?.passed).toBe(true);
      expect(okResults[0]?.wireBytes).toBe(80);
      expect(okFindings.at(-1)?.status).toBe('PASS');

      const failFindings: ProbeFinding[] = [];
      const failResults = await probeExtraHttpRoutes({
        targetUrl,
        targetOrigin: `http://127.0.0.1:${port}`,
        routes: [{ path: '/api/big', maxWireBytes: 200 }],
        allowLoopback: true,
        timeoutMs: 5000,
        locale: 'en',
        findings: failFindings,
      });
      expect(failResults[0]?.passed).toBe(false);
      expect(failResults[0]?.wireBytes).toBe(600);
      expect(failResults[0]?.failureReason).toContain('wire 600 B > 200 B');
      expect(failFindings.at(-1)?.status).toBe('FAIL');
    } finally {
      await new Promise<void>((resolve) => srv.close(() => resolve()));
    }
  });
});

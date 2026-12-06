/**
 * `@iyowei/site-gate` 安全边界专项单测: SSRF/DNS 钉选、子进程环境净化、
 * 7-bit/8-bit C1/Bidi 终端消毒、HTML XSS 转义、Host Slug、基线防符号链接逃逸与深度配置拒绝。
 * 全部基于本地 `127.0.0.1` 桩服务与纯函数单测, 严禁依赖真实外网请求。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { type RequestListener, createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  LifecycleGuard,
  SiteGateError,
  auditSecurityHeaders,
  buildSanitizedChildEnv,
  classifyIpAddress,
  escapeHtml,
  isSiteGateError,
  loadBaselineHistory,
  parseCsp,
  resolveAndPinHost,
  sanitizeLine,
  ssrfHttpRequest,
  toSafeHostSlug,
  validateSiteGateConfig,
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

describe('安全边界: SSRF / IP 分类 / DNS 钉选 / 环境净化 / C1 / XSS / 逃逸防护', () => {
  test('classifyIpAddress 覆盖 IPv4/IPv6/IPv4-mapped/NAT64/6to4/Teredo/CGNAT/云元数据', () => {
    expect(classifyIpAddress('1.1.1.1')).toBe('public');
    expect(classifyIpAddress('93.184.216.34')).toBe('public');
    expect(classifyIpAddress('127.0.0.1')).toBe('loopback');
    expect(classifyIpAddress('::1')).toBe('loopback');
    expect(classifyIpAddress('10.0.0.1')).toBe('private');
    expect(classifyIpAddress('172.16.5.9')).toBe('private');
    expect(classifyIpAddress('192.168.1.1')).toBe('private');
    expect(classifyIpAddress('169.254.169.254')).toBe('link-local');
    expect(classifyIpAddress('100.64.0.1')).toBe('cgnat');
    expect(classifyIpAddress('0.0.0.0')).toBe('reserved');
    expect(classifyIpAddress('::ffff:127.0.0.1')).toBe('loopback');
    expect(classifyIpAddress('::ffff:7f00:1')).toBe('loopback');
    expect(classifyIpAddress('::ffff:169.254.169.254')).toBe('link-local');
    expect(classifyIpAddress('64:ff9b::7f00:1')).toBe('loopback');
    expect(classifyIpAddress('64:ff9b::a9fe:a9fe')).toBe('link-local');
    expect(classifyIpAddress('2002:7f00:0001::1')).toBe('loopback');
    expect(classifyIpAddress('2001:0000:4136:e378::1')).toBe('reserved');
    expect(classifyIpAddress('fc00::1')).toBe('private');
    expect(classifyIpAddress('fe80::1')).toBe('link-local');
  });

  test('resolveAndPinHost 与 ssrfHttpRequest 阻断公网重定向跳转内网/回环/云元数据', async () => {
    let blocked: unknown;
    try {
      await resolveAndPinHost({
        hostname: 'metadata.example.test',
        allowLoopback: false,
        locale: 'en',
        lookupFn: async () => [{ address: '169.254.169.254', family: 4 }],
      });
    } catch (e) {
      blocked = e;
    }
    expect(isSiteGateError(blocked)).toBe(true);
    expect((blocked as SiteGateError).code).toBe('SSRF_BLOCKED');

    // RFC 2544 Fake-IP (198.18.0.0/15): 兼容公网 FQDN TUN 透明代理, 但仍阻断字面量 IP 与内网后缀
    expect(classifyIpAddress('198.18.4.42')).toBe('benchmark');
    const fakeIpOk = await resolveAndPinHost({
      hostname: 'qipao.world',
      allowLoopback: false,
      locale: 'en',
      lookupFn: async () => [{ address: '198.18.4.42', family: 4 }],
    });
    expect(fakeIpOk.address).toBe('198.18.4.42');
    await expect(
      resolveAndPinHost({
        hostname: '198.18.4.42',
        allowLoopback: false,
        locale: 'en',
      }),
    ).rejects.toThrow(SiteGateError);
    await expect(
      resolveAndPinHost({
        hostname: 'router.local',
        allowLoopback: false,
        locale: 'en',
        lookupFn: async () => [{ address: '198.18.4.42', family: 4 }],
      }),
    ).rejects.toThrow(SiteGateError);

    const srv = await startTestHttpServer((_req, res) => {
      res.writeHead(302, {
        Location: 'http://169.254.169.254/latest/meta-data',
      });
      res.end();
    });
    try {
      let redirErr: unknown;
      try {
        await ssrfHttpRequest({
          url: `${srv.url}/`,
          allowLoopback: true,
          locale: 'en',
        });
      } catch (e) {
        redirErr = e;
      }
      expect(isSiteGateError(redirErr)).toBe(true);
      expect((redirErr as SiteGateError).code).toBe('SSRF_BLOCKED');
    } finally {
      await srv.close();
    }
  });

  test('buildSanitizedChildEnv / sanitizeLine (C1/OSC/DCS/APC/PM) / escapeHtml / toSafeHostSlug / LifecycleGuard', async () => {
    const cleanEnv = buildSanitizedChildEnv({
      PATH: '/usr/bin',
      BUN_OPTIONS: '--preload evil.js',
      NODE_OPTIONS: '--require evil.js',
      LD_PRELOAD: '/tmp/evil.so',
      DYLD_INSERT_LIBRARIES: '/tmp/evil.dylib',
      npm_config_registry: 'https://evil.example',
      SAFE_VAR: 'ok',
    });
    expect(cleanEnv.PATH).toBe('/usr/bin');
    expect(cleanEnv.SAFE_VAR).toBe('ok');
    expect(cleanEnv.BUN_OPTIONS).toBeUndefined();
    expect(cleanEnv.NODE_OPTIONS).toBeUndefined();
    expect(cleanEnv.LD_PRELOAD).toBeUndefined();
    expect(cleanEnv.DYLD_INSERT_LIBRARIES).toBeUndefined();
    expect(cleanEnv.npm_config_registry).toBeUndefined();

    const dirty =
      '\u001b]0;pwn\u0007\u001bPdcs\u001b\\\u001b_apc\u001b\\\u009b31mred\u009d0;x\u009c\u202esafe';
    expect(sanitizeLine(dirty)).toBe('redsafe');

    expect(escapeHtml('<script>alert("x" & \'y\'`)</script>')).toBe(
      '&lt;script&gt;alert(&quot;x&quot; &amp; &#39;y&#39;&#96;)&lt;/script&gt;',
    );

    expect(toSafeHostSlug('https://qipao.world/')).toBe('qipao.world');
    expect(toSafeHostSlug('CON')).toMatch(/^_con/);
    expect(toSafeHostSlug('../../etc/passwd')).not.toContain('..');
    expect(toSafeHostSlug('../../etc/passwd')).not.toContain('/');

    const order: number[] = [];
    const guard = new LifecycleGuard();
    guard.register(() => {
      order.push(1);
    });
    guard.register(() => {
      order.push(2);
    });
    await guard.cleanupAll();
    expect(order).toEqual([2, 1]);
    expect(() => guard.assertNotShuttingDown('en')).toThrow(SiteGateError);
  });

  test('基线符号链接逃逸拦截、深度配置拒绝与 CSP3 重复指令/script-src-elem 校验', () => {
    const cacheDir = allocTmp('sg-sec-base-');
    const outside = allocTmp('sg-sec-outside-');
    writeFileSync(join(outside, 'secret.jsonl'), '');
    const escapeSlug = toSafeHostSlug('escape.example');
    symlinkSync(outside, join(cacheDir, escapeSlug));
    expect(() =>
      loadBaselineHistory('escape.example', { cacheDir, locale: 'en' }),
    ).toThrow(SiteGateError);

    let deep: Record<string, unknown> = { a: 1 };
    for (let i = 0; i < 18; i += 1) deep = { nested: deep };
    expect(() => validateSiteGateConfig(deep, 'en')).toThrow(/nesting depth/i);

    const parsed = parseCsp(
      "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; script-src 'unsafe-eval'",
    );
    expect(parsed.directives['script-src']).toEqual([
      "'self'",
      "'wasm-unsafe-eval'",
    ]);

    const elemBad = auditSecurityHeaders({
      targetUrl: 'https://example.com/',
      headers: {
        'content-security-policy':
          "default-src 'none'; script-src 'self'; script-src-elem 'unsafe-inline'",
      },
      locale: 'en',
    });
    expect(
      elemBad.findings.some(
        (f) => f.id === 'sec:csp-script-unsafe-inline' && f.status === 'FAIL',
      ),
    ).toBe(true);
  });
});

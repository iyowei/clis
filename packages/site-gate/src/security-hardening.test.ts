/**
 * `@iyowei/site-gate` 红军对抗与安全边界回归单测 (Stage 3 / Stage 5)。
 * 覆盖 SSRF 跨源路由拦截、requireFiles 路径逃逸、非法 smoke action 与运行期 AbortSignal 竞态清理。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  SiteGateError,
  isSiteGateError,
  runHttpGate,
  runSiteGate,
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

describe('红军对抗安全边界回归 (Stage 3 / Stage 5)', () => {
  test('HTTP 路由配置拒绝跨源 URL 与协议相对 //host SSRF 跳转', async () => {
    for (const badRoute of [
      'https://169.254.169.254/latest/meta-data',
      '//evil.internal/steal',
      'file:///etc/passwd',
    ]) {
      let caught: unknown;
      try {
        await runHttpGate({
          targetUrl: 'http://127.0.0.1:8080/',
          config: { routes: [{ path: badRoute }] },
          timeoutMs: 5000,
          locale: 'en',
          fetchFn: (async () => new Response('ok')) as unknown as typeof fetch,
        });
      } catch (e) {
        caught = e;
      }
      expect(isSiteGateError(caught)).toBe(true);
      expect((caught as SiteGateError).code).toBe('INVALID_ARGUMENT');
    }
  });

  test('module 桥接拦截 requireFiles 逃出项目根目录', async () => {
    const dir = allocTmp('sg-reqfile-');
    writeFileSync(
      join(dir, 'app.mjs'),
      'export function fetch() { return new Response("ok"); }',
    );
    writeFileSync(
      join(dir, 'site-gate.config.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: {
          type: 'module',
          entry: './app.mjs',
          requireFiles: ['../../etc/passwd'],
        },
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
    expect((caught as SiteGateError).message).toContain('project root');
  });

  test('配置校验拦截非法 smoke.steps action 与越界 viewport / maxTtfbMs', () => {
    expect(() =>
      validateSiteGateConfig({ http: { maxTtfbMs: 0 } }, 'en'),
    ).toThrow(/http\.maxTtfbMs/);
    expect(() =>
      validateSiteGateConfig(
        { smoke: { viewport: { width: 50, height: 900 } } },
        'en',
      ),
    ).toThrow(/smoke\.viewport\.width/);
    expect(() =>
      validateSiteGateConfig(
        { smoke: { steps: [{ action: 'execShell', cmd: 'id' }] } },
        'en',
      ),
    ).toThrow(/invalid action/i);
  });

  test('Lighthouse 运行中途触发 AbortSignal 立即中断并执行 Chrome cleanup', async () => {
    const dir = allocTmp('sg-abort-');
    writeFileSync(join(dir, 'index.html'), '<h1>abort</h1>');
    const ac = new AbortController();
    let cleaned = false;

    const task = runSiteGate(
      {
        cwd: dir,
        serveDir: dir,
        only: ['lighthouse'],
        presets: ['mobile'],
        writeReports: false,
        signal: ac.signal,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        launchChromeFn: async () => ({
          port: 19222,
          chromePath: '/mock/chrome',
          cleanup: async () => {
            cleaned = true;
          },
        }),
        lighthouseRunner: () =>
          new Promise(() => {
            // 模拟长时间阻塞审计, 验证 AbortSignal 竞态秒退
          }),
      },
    );

    setTimeout(() => ac.abort(), 30);
    let caught: unknown;
    try {
      await task;
    } catch (e) {
      caught = e;
    }
    expect(isSiteGateError(caught)).toBe(true);
    expect((caught as SiteGateError).code).toBe('CANCELLED');
    expect(cleaned).toBe(true);
  });
});

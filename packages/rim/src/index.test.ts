/**
 * `@iyowei/rim` 核心零分配解析、内置静态桥接、Chrome 发现与配置安全测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { brotliCompressSync, gzipSync } from 'node:zlib';

import {
  RimError,
  acceptsEncoding,
  assertSafeHttpUrl,
  buildChromeLaunchFlags,
  buildLighthouseConfig,
  createStaticSiteServer,
  detectDefaultStaticDir,
  extractLighthouseSummary,
  extractPathname,
  loadRimConfig,
  normalizeBasePath,
  normalizeStaticPath,
  resolveChromePath,
  sanitizeLine,
  splitSafeCommand,
  validateRimConfig,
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

describe('核心零分配解析与安全原语', () => {
  test('extractPathname / acceptsEncoding / normalizeStaticPath 边界与安全拦截', () => {
    expect(extractPathname('https://qipao.world/bridge/en?x=1#top')).toBe(
      '/bridge/en',
    );
    expect(extractPathname('http://127.0.0.1:8080')).toBe('/');
    expect(extractPathname('http://127.0.0.1:8080?a=1')).toBe('/');

    expect(acceptsEncoding('gzip, deflate, br', 'br')).toBe(true);
    expect(acceptsEncoding('BR, gzip', 'br')).toBe(true);
    expect(acceptsEncoding('br;q=0, gzip;q=1', 'br')).toBe(false);
    expect(acceptsEncoding('br;q=0, gzip;q=1', 'gzip')).toBe(true);
    expect(acceptsEncoding('*;q=0.5', 'br')).toBe(true);
    expect(acceptsEncoding('*;q=0', 'gzip')).toBe(false);
    expect(acceptsEncoding('', 'br')).toBe(false);

    expect(normalizeBasePath('/bridge/')).toBe('/bridge');
    expect(normalizeBasePath('/')).toBe('');
    expect(normalizeStaticPath('/', '')).toBe('/index.html');
    expect(normalizeStaticPath('/bridge', '/bridge')).toBe('/index.html');
    expect(normalizeStaticPath('/bridge/assets/a.js', '/bridge')).toBe(
      '/assets/a.js',
    );

    expect(normalizeStaticPath('/../etc/passwd')).toBeNull();
    expect(normalizeStaticPath('/%2e%2e/secret')).toBeNull();
    expect(normalizeStaticPath('/assets/%00evil.js')).toBeNull();
    expect(normalizeStaticPath('/%E0%A4%A')).toBeNull();
  });

  test('assertSafeHttpUrl / splitSafeCommand / sanitizeLine 防注入守卫', () => {
    expect(assertSafeHttpUrl('https://qipao.world/').protocol).toBe('https:');
    expect(() => assertSafeHttpUrl('file:///etc/passwd', 'en')).toThrow(
      /Only http/,
    );
    expect(() => assertSafeHttpUrl('javascript:alert(1)', 'en')).toThrow();

    expect(splitSafeCommand('bun run "serve.ts" --port 8080')).toEqual([
      'bun',
      'run',
      'serve.ts',
      '--port',
      '8080',
    ]);
    for (const bad of [
      'bun serve.ts; rm -rf /',
      'bun serve.ts | cat',
      'bun $(whoami)',
      'bun "unclosed',
    ]) {
      expect(() => splitSafeCommand(bad, 'en')).toThrow(RimError);
    }

    expect(sanitizeLine('\u001B[1;31mboom\u001B[0m\r\nnext\u0007')).toBe(
      'boom next',
    );
  });

  test('跨平台 Chrome 发现与启动旗标构造', () => {
    const fakeFs = new Set([
      '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    ]);
    const macFound = resolveChromePath({
      platform: 'darwin',
      env: {},
      fileProbe: (p) => fakeFs.has(p),
    });
    expect(macFound.source).toBe('standard');
    expect(macFound.path).toContain('Google Chrome');

    const envFound = resolveChromePath({
      platform: 'linux',
      env: { CHROME_PATH: '/opt/custom/chrome' },
      fileProbe: (p) => p === '/opt/custom/chrome',
    });
    expect(envFound).toEqual({ path: '/opt/custom/chrome', source: 'env' });

    const rimEnvFound = resolveChromePath({
      platform: 'linux',
      env: {
        RIM_CHROME_PATH: '/opt/rim/chrome',
        CHROME_PATH: '/opt/custom/chrome',
      },
      fileProbe: (p) => p === '/opt/rim/chrome' || p === '/opt/custom/chrome',
    });
    expect(rimEnvFound).toEqual({ path: '/opt/rim/chrome', source: 'env' });

    const rimEnvFallback = resolveChromePath({
      platform: 'linux',
      env: {
        RIM_CHROME_PATH: '/opt/missing/chrome',
        CHROME_PATH: '/opt/custom/chrome',
      },
      fileProbe: (p) => p === '/opt/custom/chrome',
    });
    expect(rimEnvFallback).toEqual({
      path: '/opt/custom/chrome',
      source: 'env',
    });

    const winFound = resolveChromePath({
      platform: 'win32',
      env: { LOCALAPPDATA: 'C:\\Users\\demo\\AppData\\Local' },
      fileProbe: (p) =>
        p ===
        'C:\\Users\\demo\\AppData\\Local\\Google\\Chrome\\Application\\chrome.exe',
    });
    expect(winFound.source).toBe('standard');

    const flags = buildChromeLaunchFlags({
      port: 19222,
      profileDir: '/tmp/sg',
      coldGpu: true,
      platform: 'darwin',
    });
    expect(flags).toContain('--headless=new');
    expect(flags).toContain('--disable-gpu-shader-disk-cache');
    expect(flags).toContain('--use-angle=metal');
  });
});

describe('默认内置静态服务桥接 (含 .br/.gz 协商与符号链接隔离)', () => {
  test('支持 br/gzip/raw 协商、304 ETag、SPA 回退、静态缺失 404 与符号链接越界拒收', async () => {
    const root = makeTmpDir('sg-static-');
    const outside = makeTmpDir('sg-outside-');
    const html = '<!doctype html><html lang="en"><body>ok</body></html>';
    writeFileSync(join(root, 'index.html'), html);
    writeFileSync(
      join(root, 'index.html.br'),
      brotliCompressSync(Buffer.from(html)),
    );
    writeFileSync(join(root, 'index.html.gz'), gzipSync(Buffer.from(html)));
    writeFileSync(join(outside, 'secret.txt'), 'TOP_SECRET');
    symlinkSync(join(outside, 'secret.txt'), join(root, 'leak.txt'));

    expect(detectDefaultStaticDir(root)).toBe(root);

    const srv = await createStaticSiteServer({ dir: root, basePath: '/app' });
    try {
      const brRes = await fetch(srv.url, {
        headers: { 'Accept-Encoding': 'br, gzip' },
      });
      expect(brRes.status).toBe(200);
      expect(brRes.headers.get('content-encoding')).toBe('br');
      const etag = brRes.headers.get('etag');
      expect(etag).toBeTruthy();

      const res304 = await fetch(srv.url, {
        headers: { 'Accept-Encoding': 'br', 'If-None-Match': etag! },
      });
      expect(res304.status).toBe(304);

      const postRes = await fetch(srv.url, { method: 'POST' });
      expect(postRes.status).toBe(405);

      const missingAsset = await fetch(`${srv.origin}/app/assets/missing.js`);
      expect(missingAsset.status).toBe(404);

      const spaRoute = await fetch(`${srv.origin}/app/en`);
      expect(spaRoute.status).toBe(200);

      const leakRes = await fetch(`${srv.origin}/app/leak.txt`);
      expect(leakRes.status).toBe(404);
      expect(await leakRes.text()).not.toContain('TOP_SECRET');
    } finally {
      await srv.stop();
    }
  });
});

describe('配置校验、原型污染拦截与 Lighthouse 摘要提取', () => {
  test('拦截非法边界、未知字段形状与原型污染键', () => {
    const polluted = JSON.parse('{"__proto__":{"polluted":true}}') as unknown;
    expect(() => validateRimConfig(polluted, 'en')).toThrow(/forbidden key/i);
    expect(() =>
      validateRimConfig({ thresholds: { performance: 101 } }, 'en'),
    ).toThrow(/thresholds\.performance/);
    expect(() => validateRimConfig({ presets: ['tablet'] }, 'en')).toThrow(
      /Invalid preset/,
    );

    const dir = makeTmpDir('sg-cfg-');
    writeFileSync(
      join(dir, 'package.json'),
      JSON.stringify({
        name: 'demo',
        rim: {
          presets: ['desktop'],
          thresholds: { performance: 95 },
        },
      }),
    );
    const loaded = loadRimConfig({ cwd: dir, locale: 'en' });
    expect(loaded.path).toBe(join(dir, 'package.json'));
    expect(loaded.config.presets).toEqual(['desktop']);
    expect(loaded.config.thresholds?.performance).toBe(95);

    const envCfgPath = join(dir, 'custom-rim.json');
    writeFileSync(
      envCfgPath,
      JSON.stringify({ name: 'from-env', preset: 'quick' }),
    );
    writeFileSync(
      join(dir, '.rimrc.json'),
      JSON.stringify({ name: 'from-rc' }),
    );
    expect(loadRimConfig({ cwd: dir, env: {}, locale: 'en' }).config.name).toBe(
      'from-rc',
    );
    writeFileSync(
      join(dir, 'rim.config.json'),
      JSON.stringify({ name: 'from-config-json' }),
    );
    expect(loadRimConfig({ cwd: dir, env: {}, locale: 'en' }).config.name).toBe(
      'from-config-json',
    );
    writeFileSync(
      join(dir, '.rim.json'),
      JSON.stringify({ name: 'from-dot-rim' }),
    );
    expect(loadRimConfig({ cwd: dir, env: {}, locale: 'en' }).config.name).toBe(
      'from-dot-rim',
    );
    const fromEnv = loadRimConfig({
      cwd: dir,
      env: { RIM_CONFIG: envCfgPath },
      locale: 'en',
    });
    expect(fromEnv.path).toBe(envCfgPath);
    expect(fromEnv.config.name).toBe('from-env');
  });

  test('extractLighthouseSummary 保留缺失类别为 null 并按分排序扣分项', () => {
    const rawLhr = {
      categories: {
        performance: { score: null },
        accessibility: { score: 0.92 },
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
        'meta-viewport': {
          title: 'Viewport zoom disabled',
          score: 0,
          scoreDisplayMode: 'binary',
          displayValue: 'user-scalable=no',
        },
        'long-tasks': {
          title: 'Avoid long main-thread tasks',
          score: 1,
          scoreDisplayMode: 'informative',
          details: {
            items: [
              { url: 'http://127.0.0.1/app.js', startTime: 100, duration: 84 },
            ],
          },
        },
        'mainthread-work-breakdown': {
          details: {
            items: [
              { groupLabel: 'Script Evaluation', duration: 28.4 },
              { groupLabel: 'Tiny Work', duration: 2.1 },
            ],
          },
        },
        'bootup-time': {
          details: {
            items: [
              {
                url: 'http://127.0.0.1:8080/assets/app.js',
                total: 22.3,
                scripting: 18.7,
              },
            ],
          },
        },
      },
    };

    const summary = extractLighthouseSummary({
      lhr: rawLhr,
      preset: 'mobile',
      elapsedMs: 1200,
    });
    expect(summary.scores.performance).toBeNull();
    expect(summary.scores.accessibility).toBe(92);
    expect(summary.longTasks).toEqual([
      { url: 'http://127.0.0.1/app.js', startMs: 100, durationMs: 84 },
    ]);
    expect(summary.mainThreadTop).toEqual([
      { groupLabel: 'Script Evaluation', durationMs: 28 },
    ]);
    expect(summary.findings.map((f) => f.id)).toEqual([
      'meta-viewport',
      'long-tasks',
    ]);
    expect(buildLighthouseConfig('desktop', 2)).toBeDefined();
  });
});

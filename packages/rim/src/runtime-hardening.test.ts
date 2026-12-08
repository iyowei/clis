/**
 * `@iyowei/rim` 复审加固回归测试:
 * 覆盖子进程取消清理与挂起超时、外部冒烟 >1MB stdout 防死锁、并发 HTTP 防 unhandledRejection、
 * 同源防逃逸、HTTP 301、long-tasks 错误态防假绿、win32 跨平台路径与深度配置校验。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  RimError,
  buildSafeSpawnInvocation,
  createStaticSiteServer,
  diagnoseRim,
  evaluateGateVerdict,
  extractLighthouseSummary,
  isRimError,
  normalizeStaticPath,
  resolveChromePath,
  runHttpGate,
  runRim,
  runSmokeGate,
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
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('子进程生命周期、防死锁与并发取消回归', () => {
  test('command 桥接在 sleep 期间被 AbortSignal 取消必清理子进程, 且 TCP 挂起遵守 readyTimeoutMs', async () => {
    const dir = allocTmp('sg-cmd-abort-');
    const pidFile = join(dir, 'child.pid');
    const pidTmp = join(dir, 'child.pid.tmp');
    // 原子写入 PID 文件, 防止父进程在 open(O_CREAT) 后的 0 字节窗口读到 "" -> Number("") === 0 误触发 kill(0, SIGKILL)
    const holdScript = `const fs = require("node:fs"); fs.writeFileSync(${JSON.stringify(pidTmp)}, String(process.pid)); fs.renameSync(${JSON.stringify(pidTmp)}, ${JSON.stringify(pidFile)}); setInterval(() => {}, 1000);`;
    const ac = new AbortController();
    const pending = startTargetBridge({
      projectRoot: dir,
      bridge: {
        type: 'command',
        argv: [process.execPath, '-e', holdScript],
        readyTimeoutMs: 10_000,
      },
      locale: 'en',
      signal: ac.signal,
    });
    let pid = 0;
    for (let i = 0; i < 250; i += 1) {
      if (existsSync(pidFile)) {
        const parsed = Number(readFileSync(pidFile, 'utf8').trim());
        if (Number.isInteger(parsed) && parsed > 0) {
          pid = parsed;
          break;
        }
      }
      await Bun.sleep(20);
    }
    expect(pid).toBeGreaterThan(0);
    ac.abort();
    let caught: unknown;
    try {
      await pending;
    } catch (e) {
      caught = e;
    }
    expect(isRimError(caught)).toBe(true);
    expect((caught as RimError).code).toBe('CANCELLED');

    await Bun.sleep(150);
    let alive = false;
    if (Number.isInteger(pid) && pid > 0) {
      try {
        process.kill(pid, 0);
        alive = true;
      } catch {
        alive = false;
      }
      if (alive) {
        try {
          process.kill(pid, 'SIGKILL');
        } catch {
          // 清理残留
        }
      }
    }
    expect(alive).toBe(false);

    const stallScript = `
      const net = require("node:net");
      const srv = net.createServer(() => {});
      srv.listen(Number(process.env.PORT), "127.0.0.1");
    `;
    const t0 = performance.now();
    let stallErr: unknown;
    try {
      await startTargetBridge({
        projectRoot: dir,
        bridge: {
          type: 'command',
          argv: [process.execPath, '-e', stallScript],
          readyTimeoutMs: 500,
        },
        locale: 'en',
      });
    } catch (e) {
      stallErr = e;
    }
    expect(isRimError(stallErr)).toBe(true);
    expect((stallErr as RimError).code).toBe('BRIDGE_FAILED');
    expect(performance.now() - t0).toBeLessThan(10_000);
  }, 30_000);

  test('外部 smoke.argv 输出超 1MB stdout 不死锁, 超时返回明确原因', async () => {
    const res = await runSmokeGate({
      targetUrl: 'http://127.0.0.1:8080/',
      chromePath: '',
      config: {
        argv: [
          process.execPath,
          '-e',
          'for (let i = 0; i < 100; i++) process.stdout.write("x".repeat(16384));',
        ],
      },
      timeoutMs: 10_000,
      locale: 'en',
    });
    expect(res.status).toBe('pass');
    expect(res.mode).toBe('command');

    const timed = await runSmokeGate({
      targetUrl: 'http://127.0.0.1:8080/',
      chromePath: '',
      config: {
        argv: [process.execPath, '-e', 'setInterval(() => {}, 1000);'],
      },
      timeoutMs: 200,
      locale: 'en',
    });
    expect(timed.status).toBe('fail');
    expect(timed.reason).toContain('timed out');
  }, 15_000);

  test('并发 HTTP + Lighthouse 在 Chrome 故障时不产生 unhandledRejection', async () => {
    const dir = allocTmp('sg-unhandled-');
    writeFileSync(join(dir, 'index.html'), '<h1>ok</h1>');
    const ac = new AbortController();
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown): void => {
      unhandled.push(reason);
    };
    process.on('unhandledRejection', onUnhandled);
    try {
      let caught: unknown;
      try {
        await runRim(
          {
            cwd: dir,
            serveDir: dir,
            only: ['http', 'lighthouse'],
            presets: ['mobile'],
            writeReports: false,
            signal: ac.signal,
            locale: 'en',
          },
          {
            resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
            launchChromeFn: async () => {
              ac.abort();
              throw new Error('chrome boom');
            },
            fetchFn: (async () => {
              await Bun.sleep(20);
              throw new Error('aborted fetch');
            }) as unknown as typeof fetch,
          },
        );
      } catch (e) {
        caught = e;
      }
      expect(caught).toBeInstanceOf(Error);
      await Bun.sleep(60);
      expect(unhandled).toEqual([]);
    } finally {
      process.off('unhandledRejection', onUnhandled);
    }
  });
});

describe('同源防逃逸、HTTP 301、跨平台 win32、防假绿与深度配置校验', () => {
  test('server/static 拦截 //host 逃逸, 放行含 .. 合法文件名, url+path 生效并精确匹配 basePath', async () => {
    const dir = allocTmp('sg-ssrf-');
    writeFileSync(
      join(dir, 'srv.mjs'),
      'export async function startRimServer() { return { url: "http://127.0.0.1:44444/", stop() {} }; }',
    );
    let caught: unknown;
    try {
      await startTargetBridge({
        projectRoot: dir,
        path: '//evil.com/pwn',
        bridge: { type: 'module', entry: './srv.mjs', exportKind: 'server' },
        locale: 'en',
      });
    } catch (e) {
      caught = e;
    }
    expect(isRimError(caught)).toBe(true);
    expect((caught as RimError).code).toBe('INVALID_ARGUMENT');

    const urlTarget = await startTargetBridge({
      projectRoot: dir,
      url: 'http://127.0.0.1:8080/',
      path: '/en',
      locale: 'en',
    });
    expect(urlTarget.url).toBe('http://127.0.0.1:8080/en');

    expect(normalizeStaticPath('/assets/foo..bar.js')).toBe(
      '/assets/foo..bar.js',
    );
    expect(normalizeStaticPath('/assets\\foo.js')).toBeNull();
    writeFileSync(join(dir, 'index.html'), '<h1>ok</h1>');
    const st = await createStaticSiteServer({
      dir,
      basePath: '/app',
      entryPath: '/apple',
    });
    try {
      expect(st.url).toBe(`${st.origin}/app/apple`);
    } finally {
      await st.stop();
    }
  });

  test('HTTP 301 manual redirect、long-tasks error 防假绿、win32 路径与 .cmd 安全包装', async () => {
    const res301 = await runHttpGate({
      targetUrl: 'http://127.0.0.1:8080/',
      config: { routes: [{ path: '/old', expectStatus: 301 }] },
      timeoutMs: 5000,
      locale: 'en',
      fetchFn: (async (url: unknown, init?: RequestInit) => {
        if (String(url).endsWith('/old')) {
          expect(init?.redirect).toBe('manual');
          return new Response(null, {
            status: 301,
            headers: { Location: '/new' },
          });
        }
        return new Response('ok', { status: 200 });
      }) as unknown as typeof fetch,
    });
    expect(res301.routes[1]?.passed).toBe(true);
    expect(res301.routes[1]?.status).toBe(301);

    const erroredLongTasks = extractLighthouseSummary({
      lhr: {
        categories: {
          performance: { score: 1 },
          accessibility: { score: 1 },
          'best-practices': { score: 1 },
          seo: { score: 1 },
        },
        audits: {
          'long-tasks': {
            score: null,
            scoreDisplayMode: 'error',
            errorMessage: 'Trace parse failed',
          },
        },
      },
      preset: 'mobile',
      elapsedMs: 100,
    });
    expect(erroredLongTasks.longTasksAuditPresent).toBe(false);
    const strictVerdict = evaluateGateVerdict({
      strict: true,
      thresholds: {
        performance: 90,
        accessibility: 90,
        bestPractices: 90,
        seo: 90,
        maxLongTasks: 0,
      },
      http: { status: 'disabled', routes: [], elapsedMs: 0 },
      lighthouseStatus: 'pass',
      lighthouseSummaries: [erroredLongTasks],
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
    expect(strictVerdict.passed).toBe(false);
    expect(
      strictVerdict.failures.some((f) => f.code === 'SKIP_IN_STRICT_MODE'),
    ).toBe(true);

    const winChrome = resolveChromePath({
      explicitPath:
        'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
      platform: 'win32',
      fileProbe: () => true,
    });
    expect(winChrome).toEqual({
      path: 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
      source: 'option',
    });
    const cmdInv = buildSafeSpawnInvocation(
      'C:\\Program Files\\nodejs\\npm.cmd',
      ['run', 'preview'],
      { platform: 'win32', env: { ComSpec: 'C:\\Windows\\System32\\cmd.exe' } },
    );
    expect(cmdInv.command).toBe('C:\\Windows\\System32\\cmd.exe');
    expect(cmdInv.windowsVerbatimArguments).toBe(true);
    expect(cmdInv.args.slice(0, 3)).toEqual(['/d', '/s', '/c']);
  });

  test('深度配置校验、doctor 真实存在性检测与 --serve-dir 相对 cwd 解析', async () => {
    expect(() => validateRimConfig({ strict: 'false' }, 'en')).toThrow(
      /strict/,
    );
    expect(() =>
      validateRimConfig({ http: { requireEncoding: 'brotli' } }, 'en'),
    ).toThrow(/requireEncoding/);
    expect(() => validateRimConfig({ http: { routes: 'bad' } }, 'en')).toThrow(
      /routes/,
    );
    expect(() =>
      validateRimConfig(
        { bridge: { type: 'module', requireFiles: 'dist/index.html' } },
        'en',
      ),
    ).toThrow(/requireFiles/);
    expect(() =>
      validateRimConfig({ smoke: { steps: [{ action: 'navigate' }] } }, 'en'),
    ).toThrow(/smoke\.steps\[0\]\.path/);

    const root = allocTmp('sg-doc-cwd-');
    const cfgDir = join(root, 'cfg');
    const siteDir = join(root, 'my-site');
    mkdirSync(cfgDir, { recursive: true });
    mkdirSync(siteDir, { recursive: true });
    writeFileSync(
      join(cfgDir, 'rim.config.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'static', dir: './nonexistent' },
      }),
    );
    writeFileSync(join(siteDir, 'index.html'), '<h1>my-site</h1>');
    const doc = diagnoseRim(
      { cwd: root, configPath: './cfg/rim.config.json', locale: 'en' },
      { resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }) },
    );
    expect(doc.defaultBridge.detected).toBe(false);

    const cwdReport = await runRim({
      cwd: root,
      configPath: './cfg/rim.config.json',
      serveDir: './my-site',
      only: ['http'],
      locale: 'en',
    });
    expect(cwdReport.passed).toBe(true);
    expect(cwdReport.http.routes[0]?.status).toBe(200);
  });
});

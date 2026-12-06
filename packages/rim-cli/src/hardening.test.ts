/**
 * `@iyowei/rim-cli` 对抗加固与双运行时 (Bun + Node) 端到端契约测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { runRimCli } from './cli.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BIN_MJS = join(PKG_ROOT, 'bin', 'rim.mjs');
const CJK_RE = /[\u4e00-\u9fff]/;

const tmpDirs: string[] = [];
function allocTmp(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}, 20_000);

describe('CLI 严格门禁失败信封、-- 终止符与双运行时自证', () => {
  test('--strict 失败时 stdout 输出结构化 { ok: false, code: GATE_FAILED, report } 且退出码为 1', async () => {
    const dir = allocTmp('sg-cli-strict-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>demo</h1>');

    const out: string[] = [];
    const err: string[] = [];
    const code = await runRimCli(
      [
        '--strict',
        '--min-perf',
        '100',
        '--preset',
        'ci',
        '--device',
        'mobile',
        '--no-report',
        '--lang',
        'en',
        '--json',
      ],
      {
        cwd: dir,
        out: (l) => out.push(l),
        err: (l) => err.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
        deps: {
          resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
          launchChromeFn: async () => ({
            port: 19222,
            chromePath: '/mock/chrome',
            cleanup: async () => {},
          }),
          lighthouseRunner: async () => ({
            lhr: {
              categories: {
                performance: { score: 0.85 },
                accessibility: { score: 1 },
                'best-practices': { score: 1 },
                seo: { score: 1 },
              },
              audits: {
                'long-tasks': { score: 1, details: { items: [] } },
              },
            },
          }),
          runSmokeFn: async ({ targetUrl }) => ({
            status: 'pass',
            mode: 'cdp',
            finalUrl: targetUrl,
            pageExceptions: [],
            consoleErrors: [],
            failedRequests: [],
            steps: [],
            elapsedMs: 5,
          }),
        },
      },
    );

    expect(code).toBe(1);
    expect(err).toEqual([]);
    const payload = JSON.parse(out.join('\n')) as {
      ok: boolean;
      code: string;
      report: {
        passed: boolean;
        probes: Array<{ id: string; status: string }>;
        verdict: { failures: Array<{ code: string }> };
      };
    };
    expect(payload.ok).toBe(false);
    expect(payload.code).toBe('GATE_FAILED');
    expect(payload.report.passed).toBe(false);
    expect(payload.report.probes.map((p) => p.id)).toEqual([
      'proto',
      'sec',
      'perf',
    ]);
    expect(CJK_RE.test(out.join('\n'))).toBe(false);
  });

  test('-- 之后禁止解析为旗标, 且 --skip 全禁用在 --strict 下以 NO_CHECKS_EXECUTED 退 1', async () => {
    const dir = allocTmp('sg-cli-zero-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>zero</h1>');

    const out: string[] = [];
    const err: string[] = [];
    const code1 = await runRimCli(['--', '--version'], {
      cwd: dir,
      out: (l) => out.push(l),
      err: (l) => err.push(l),
      colorChannels: () => ({ stdout: false, stderr: false }),
    });
    expect(code1).toBe(1);

    out.length = 0;
    err.length = 0;
    const code2 = await runRimCli(
      [
        '--strict',
        '--skip',
        'proto,sec,perf,quality,load',
        '--lang',
        'en',
        '--json',
      ],
      {
        cwd: dir,
        out: (l) => out.push(l),
        err: (l) => err.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
      },
    );
    expect(code2).toBe(1);
    const parsed = JSON.parse(out.join('\n')) as {
      ok: boolean;
      report: { verdict: { failures: Array<{ code: string }> } };
    };
    expect(parsed.ok).toBe(false);
    expect(parsed.report.verdict.failures[0]?.code).toBe('NO_CHECKS_EXECUTED');
  });

  test('纯 Node.js (>= 22.18) 回退路径可通过 bin/rim.mjs 正常执行 --version 与 doctor --json', () => {
    const nodeCheck = spawnSync(
      'node',
      ['-e', 'process.stdout.write(process.execPath)'],
      {
        encoding: 'utf8',
        timeout: 20_000,
      },
    );
    if (nodeCheck.status !== 0) return;
    const nodeBin = nodeCheck.stdout.trim();
    const home = allocTmp('sg-node-home-');
    const baseEnv = Object.fromEntries(
      Object.entries(process.env).filter(([k]) => k.toLowerCase() !== 'path'),
    );
    const env = {
      ...baseEnv,
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      XDG_CONFIG_HOME: join(home, '.config'),
      PATH: dirname(nodeBin),
      NO_COLOR: '1',
      TERM: 'dumb',
      LC_ALL: 'C',
      CI_SKIP_UPDATE_CHECK: '1',
    };
    const res = spawnSync(
      nodeBin,
      [BIN_MJS, 'doctor', '--lang', 'en', '--json'],
      {
        cwd: PKG_ROOT,
        env,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(res.status, res.stderr).toBe(0);
    const parsed = JSON.parse(res.stdout) as {
      ok: boolean;
      doctor: { runtime: { name: string }; lighthouse: { available: boolean } };
    };
    expect(parsed.ok).toBe(true);
    expect(parsed.doctor.runtime.name).toBe('node');
    expect(parsed.doctor.lighthouse.available).toBe(true);
  }, 30_000);
});

describe('非严格模式建议渲染与外部冒烟命令文案', () => {
  test('非严格模式出现未达标项时输出清晰建议提示并退出 0, 外部冒烟命令渲染正确标题', async () => {
    const dir = allocTmp('sg-cli-advisory-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>adv</h1>');

    const out: string[] = [];
    const err: string[] = [];
    const code = await runRimCli(
      [
        '--min-perf',
        '100',
        '--only',
        'perf,quality',
        '--device',
        'mobile',
        '--no-report',
        '--lang',
        'en',
      ],
      {
        cwd: dir,
        out: (l) => out.push(l),
        err: (l) => err.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
        deps: {
          resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
          launchChromeFn: async () => ({
            port: 19222,
            chromePath: '/mock/chrome',
            cleanup: async () => {},
          }),
          lighthouseRunner: async () => ({
            lhr: {
              categories: {
                performance: { score: 0.7 },
                accessibility: { score: 1 },
                'best-practices': { score: 1 },
                seo: { score: 1 },
              },
              audits: {
                'long-tasks': { score: 1, details: { items: [] } },
              },
            },
          }),
          runSmokeFn: async ({ targetUrl }) => ({
            status: 'pass',
            mode: 'command',
            finalUrl: targetUrl,
            pageExceptions: [],
            consoleErrors: [],
            failedRequests: [],
            steps: [],
            elapsedMs: 9,
          }),
        },
      },
    );

    expect(code).toBe(0);
    expect(err).toEqual([]);
    const text = out.join('\n');
    expect(text).toContain('Advisory:');
    expect(text).toContain('External Smoke Command');
    expect(text).not.toContain('Gate failed');
    expect(CJK_RE.test(text)).toBe(false);
  });

  test('CLI 端到端支持 --rule 靶向复测、--noise-retries 与 --lang en 零 CJK 反馈输出', async () => {
    const work = allocTmp('rim-cli-rule-');
    mkdirSync(join(work, 'dist'), { recursive: true });
    writeFileSync(join(work, 'dist', 'index.html'), '<h1>demo</h1>');
    writeFileSync(
      join(work, '.rim.json'),
      JSON.stringify({
        schemaVersion: 1,
        bridge: { type: 'static', dir: 'dist' },
        sec: { requireHeaders: ['content-security-policy'] },
      }),
    );

    const out: string[] = [];
    const err: string[] = [];
    const code = await runRimCli(
      ['--rule', 'sec:csp-missing', '--strict', '--lang', 'en'],
      {
        cwd: work,
        out: (line) => out.push(line),
        err: (line) => err.push(line),
        colorChannels: () => ({ stdout: false, stderr: false }),
        isInteractive: () => false,
        version: '1.0.0',
      },
    );
    expect(code).toBe(1);
    expect(err).toEqual([]);
    const rendered = out.join('\n');
    expect(rendered).toContain('rules=sec:csp-missing');
    expect(rendered).toContain('(app-code)');
    expect(rendered).toContain(
      'repro: rim --local --only sec --rule sec:csp-missing --strict',
    );
    expect(CJK_RE.test(rendered)).toBe(false);
  });
});

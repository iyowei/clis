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

import { loadRimConfig, mergeDeviceThresholds } from '@iyowei/rim';

import { parseArgs } from './args.ts';
import { runRimCli } from './cli.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const tmpDirs: string[] = [];

function allocTmp(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    const dir = tmpDirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeDiagLhr(): Record<string, unknown> {
  return {
    categories: {
      performance: { score: 0.76 },
      accessibility: { score: 0.96 },
      'best-practices': { score: 0.92 },
      seo: { score: 0.95 },
    },
    audits: {
      'first-contentful-paint': { displayValue: '0.9 s', numericValue: 900 },
      'largest-contentful-paint': { displayValue: '2.1 s', numericValue: 2100 },
      'total-blocking-time': { displayValue: '90 ms', numericValue: 90 },
      'cumulative-layout-shift': { displayValue: '0.01', numericValue: 0.01 },
      'speed-index': { displayValue: '1.4 s', numericValue: 1400 },
      'server-response-time': { displayValue: '60 ms', numericValue: 60 },
      'long-tasks': {
        id: 'long-tasks',
        title: 'Avoid long main-thread tasks',
        score: 0,
        scoreDisplayMode: 'informative',
        details: {
          items: [
            {
              url: 'https://ui.example.test/runtime.js',
              startTime: 200,
              duration: 85,
            },
          ],
        },
      },
      'mainthread-work-breakdown': { details: { items: [] } },
      'bootup-time': { details: { items: [] } },
      'lcp-breakdown-insight': {
        score: 0,
        details: {
          type: 'list',
          items: [
            {
              type: 'table',
              items: [
                { subpart: 'timeToFirstByte', duration: 60 },
                { subpart: 'elementRenderDelay', duration: 540 },
              ],
            },
            {
              type: 'node',
              selector: 'main > h1.hero',
              nodeLabel: 'Component Workbench',
            },
          ],
        },
      },
      'unused-javascript': {
        score: 0,
        details: {
          items: [
            {
              url: 'https://ui.example.test/sb-manager/runtime.js',
              totalBytes: 250_000,
              wastedBytes: 150_000,
            },
          ],
        },
      },
      deprecations: {
        score: 0,
        details: {
          items: [
            {
              value: '`document.domain` is deprecated.',
              source: {
                type: 'source-location',
                url: 'https://ui.example.test/sb-manager/runtime.js',
                line: 11,
                column: 4,
              },
            },
          ],
        },
      },
      'errors-in-console': {
        score: 0,
        details: {
          items: [
            {
              source: 'network',
              description: 'Failed to load resource: 404',
              sourceLocation: {
                type: 'source-location',
                url: 'https://ui.example.test/missing.png',
                line: 0,
                column: 0,
              },
            },
          ],
        },
      },
    },
  };
}

describe('CLI 分端阈值、siteProfile 与智能 init', () => {
  test('parseArgs 解析 --site-profile 与分端阈值并拒绝越界/非法值', () => {
    const ok = parseArgs(
      [
        '--site-profile',
        'docs-spa',
        '--mobile-min-perf=72',
        '--desktop-min-perf',
        '92',
        '--mobile-max-long-tasks',
        '3',
        '--desktop-max-long-tasks=0',
      ],
      'en',
    );
    expect(ok.ok).toBe(true);
    if (ok.ok) {
      expect(ok.options.siteProfile).toBe('docs-spa');
      expect(ok.options.mobileMinPerf).toBe(72);
      expect(ok.options.desktopMinPerf).toBe(92);
      expect(ok.options.mobileMaxLongTasks).toBe(3);
      expect(ok.options.desktopMaxLongTasks).toBe(0);
    }

    const badProfile = parseArgs(['--site-profile', 'unknown'], 'en');
    expect(badProfile.ok).toBe(false);
    if (!badProfile.ok) {
      expect(CJK_RE.test(badProfile.message)).toBe(false);
    }
    expect(parseArgs(['--mobile-min-perf', '101'], 'en').ok).toBe(false);
  });

  test('rim init 智能识别 storybook-static / .vitepress/dist 与自定义 serve.ts / scripts.serve', async () => {
    const runInit = async (cwd: string, extraArgs: readonly string[] = []) => {
      const out: string[] = [];
      const err: string[] = [];
      const code = await runRimCli(
        ['init', '--yes', '--lang', 'en', '--json', ...extraArgs],
        {
          cwd,
          out: (l) => out.push(l),
          err: (l) => err.push(l),
          colorChannels: () => ({ stdout: false, stderr: false }),
          isInteractive: () => false,
          version: '1.0.0',
        },
      );
      expect(code).toBe(0);
      expect(err).toEqual([]);
      return JSON.parse(out.join('\n')) as {
        ok: boolean;
        bridgeReason?: string;
        config: {
          siteProfile?: string;
          bridge: {
            type: string;
            dir?: string;
            argv?: string[];
            readyPath?: string;
          };
        };
      };
    };

    const sbOnly = allocTmp('rim-init-sb-');
    mkdirSync(join(sbOnly, 'storybook-static'), { recursive: true });
    writeFileSync(
      join(sbOnly, 'storybook-static', 'index.html'),
      '<h1>sb</h1>',
    );
    const sbRes = await runInit(sbOnly, ['--site-profile', 'docs-spa']);
    expect(sbRes.config.bridge).toEqual({
      type: 'static',
      dir: 'storybook-static',
    });
    expect(sbRes.config.siteProfile).toBe('docs-spa');
    // 关键回归: --site-profile docs-spa 生成的 .rim.json 绝不能被硬编码 90/LT=0 的 budgets.lighthouse 静默覆盖
    const loadedSbCfg = loadRimConfig({ cwd: sbOnly, locale: 'en' }).config;
    const sbThresholds = mergeDeviceThresholds(loadedSbCfg, {});
    expect(sbThresholds.mobile.performance).toBe(70);
    expect(sbThresholds.mobile.maxLongTasks).toBe(4);
    expect(sbThresholds.desktop.performance).toBe(85);
    expect(sbThresholds.desktop.maxLongTasks).toBe(2);

    // public/_headers 与带标志位的 node 命令均触发 command 桥接建议
    const cfPages = allocTmp('rim-init-cf-headers-');
    mkdirSync(join(cfPages, 'dist'), { recursive: true });
    mkdirSync(join(cfPages, 'public'), { recursive: true });
    writeFileSync(join(cfPages, 'dist', 'index.html'), '<h1>cf</h1>');
    writeFileSync(
      join(cfPages, 'public', '_headers'),
      '/*\n  X-Content-Type-Options: nosniff\n',
    );
    writeFileSync(
      join(cfPages, 'package.json'),
      JSON.stringify({
        scripts: {
          preview: 'node --experimental-strip-types scripts/custom.ts',
        },
      }),
    );
    const cfRes = await runInit(cfPages);
    expect(cfRes.config.bridge).toEqual({
      type: 'command',
      argv: ['npm', 'run', 'preview'],
      readyPath: '/',
    });

    const sbServe = allocTmp('rim-init-sb-serve-');
    mkdirSync(join(sbServe, 'storybook-static'), { recursive: true });
    writeFileSync(
      join(sbServe, 'storybook-static', 'index.html'),
      '<h1>sb</h1>',
    );
    writeFileSync(join(sbServe, 'serve.ts'), 'export default {};');
    writeFileSync(join(sbServe, 'bun.lock'), '');
    writeFileSync(
      join(sbServe, 'package.json'),
      JSON.stringify({ scripts: { serve: 'bun run serve.ts' } }),
    );
    const sbServeRes = await runInit(sbServe);
    expect(sbServeRes.config.bridge).toEqual({
      type: 'command',
      argv: ['bun', 'run', 'serve'],
      readyPath: '/',
    });
    expect(sbServeRes.bridgeReason).toBeDefined();
    expect(CJK_RE.test(sbServeRes.bridgeReason ?? '')).toBe(false);

    const previewOnly = allocTmp('rim-init-preview-');
    writeFileSync(
      join(previewOnly, 'package.json'),
      JSON.stringify({ scripts: { preview: 'vite preview' } }),
    );
    const previewRes = await runInit(previewOnly);
    expect(previewRes.config.bridge).toEqual({
      type: 'command',
      argv: ['npm', 'run', 'preview'],
      readyPath: '/',
    });
    expect(existsSync(join(previewOnly, '.rim.json'))).toBe(true);
    const diskCfg = JSON.parse(
      readFileSync(join(previewOnly, '.rim.json'), 'utf8'),
    ) as { bridge: { type: string } };
    expect(diskCfg.bridge.type).toBe('command');
  });
});

describe('CLI AI 诊断双语渲染与 JSON 契约', () => {
  test('CLI 端到端 --site-profile + 分端门槛 + AI 诊断渲染 (--lang en 零 CJK)', async () => {
    const lhr = makeDiagLhr();
    const deps = {
      fetchFn: (async () => new Response('ok')) as unknown as typeof fetch,
      resolveChrome: () => ({
        path: '/mock/chrome',
        source: 'option' as const,
      }),
      launchChromeFn: async () => ({
        port: 19222,
        chromePath: '/mock/chrome',
        cleanup: async () => {},
      }),
      lighthouseRunner: async () => ({ lhr }),
    };

    const baseArgs = [
      'https://ui.example.test/',
      '--only',
      'perf',
      '--device',
      'mobile',
      '--site-profile',
      'docs-spa',
      '--mobile-min-perf',
      '74',
      '--mobile-max-long-tasks',
      '2',
      '--no-report',
      '--strict',
      '--lang',
      'en',
    ];

    const outEn: string[] = [];
    const codeEn = await runRimCli(baseArgs, {
      deps,
      out: (l) => outEn.push(l),
      err: () => {},
      colorChannels: () => ({ stdout: false, stderr: false }),
      isInteractive: () => false,
      version: '1.0.0',
    });
    expect(codeEn).toBe(0);
    const renderedEn = outEn.join('\n');
    expect(CJK_RE.test(renderedEn)).toBe(false);
    expect(renderedEn).toContain('profile=docs-spa');
    expect(renderedEn).toContain('LCP element: main > h1.hero');
    expect(renderedEn).toContain('TTFB 60ms / renderDelay 540ms');
    expect(renderedEn).toContain('[unused-javascript]');
    expect(renderedEn).toContain('[document.domain]');
    expect(renderedEn).toContain('Failed to load resource: 404');

    const outJson: string[] = [];
    const codeJson = await runRimCli([...baseArgs, '--json'], {
      deps,
      out: (l) => outJson.push(l),
      err: () => {},
      colorChannels: () => ({ stdout: false, stderr: false }),
      isInteractive: () => false,
      version: '1.0.0',
    });
    expect(codeJson).toBe(0);
    const jsonText = outJson.join('\n');
    expect(CJK_RE.test(jsonText)).toBe(false);
    const parsed = JSON.parse(jsonText) as {
      ok: boolean;
      report: {
        siteProfile: string;
        runtime: { profile: string };
        deviceThresholds: {
          mobile: { performance: number; maxLongTasks: number };
        };
        lighthouse: {
          summaries: Array<{
            lcpElement?: { selector: string };
            opportunities?: unknown[];
            deprecations?: unknown[];
            consoleErrors?: unknown[];
          }>;
        };
      };
    };
    expect(parsed.ok).toBe(true);
    expect(parsed.report.siteProfile).toBe('docs-spa');
    expect(parsed.report.runtime.profile).toBe('docs-spa');
    expect(parsed.report.deviceThresholds.mobile.performance).toBe(74);
    expect(parsed.report.deviceThresholds.mobile.maxLongTasks).toBe(2);
    expect(parsed.report.lighthouse.summaries[0]?.lcpElement?.selector).toBe(
      'main > h1.hero',
    );
    expect(parsed.report.lighthouse.summaries[0]?.opportunities?.length).toBe(
      1,
    );
    expect(parsed.report.lighthouse.summaries[0]?.deprecations?.length).toBe(1);
    expect(parsed.report.lighthouse.summaries[0]?.consoleErrors?.length).toBe(
      1,
    );
  });
});

/**
 * `@iyowei/reel-cli` 参数解析、双语帮助、JSON 契约与注入式渲染单测。
 */
import { describe, expect, test } from 'bun:test';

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

import { displayWidth } from '@iyowei/cli-i18n';
import { encodeRgbPng } from '@iyowei/reel';

import { runCli } from './cli.ts';
import { renderHelpText } from './help.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

function captureRun(
  argv: readonly string[],
  extra: Parameters<typeof runCli>[1] = {},
) {
  const stdout: string[] = [];
  const stderr: string[] = [];
  return runCli(argv, {
    out: (ln) => stdout.push(ln),
    err: (ln) => stderr.push(ln),
    colorChannels: () => ({ stdout: false, stderr: false }),
    ...extra,
  }).then((code) => ({
    code,
    stdout: stdout.join('\n'),
    stderr: stderr.join('\n'),
  }));
}

describe('@iyowei/reel-cli', () => {
  test('帮助页中英文每行 <= 80 显示列, 且英文零 CJK 泄漏', () => {
    for (const locale of ['zh', 'en'] as const) {
      const text = renderHelpText('0.1.0', false, locale);
      for (const line of text.split('\n')) {
        expect(displayWidth(line)).toBeLessThanOrEqual(80);
      }
      if (locale === 'en') {
        expect(CJK_RE.test(text)).toBe(false);
      }
    }
  });

  test('--version / --help / themes / 非法参数均符合 JSON 契约', async () => {
    const v = await captureRun(['--version', '--json']);
    expect(v.code).toBe(0);
    expect(JSON.parse(v.stdout)).toMatchObject({ ok: true, version: '0.1.0' });

    const h1 = await captureRun(['--help', '--lang', 'en']);
    const h2 = await captureRun(['-h', '--lang', 'en']);
    expect(h1.code).toBe(0);
    expect(h1.stdout).toBe(h2.stdout);
    expect(CJK_RE.test(h1.stdout)).toBe(false);

    const themes = await captureRun(['themes', '--json']);
    expect(themes.code).toBe(0);
    const parsedThemes = JSON.parse(themes.stdout) as {
      ok: boolean;
      themes: unknown[];
    };
    expect(parsedThemes.ok).toBe(true);
    expect(parsedThemes.themes.length).toBeGreaterThan(0);

    const bad = await captureRun(['--unknown-flag', '--json', '--lang', 'en']);
    expect(bad.code).toBe(1);
    const badJson = JSON.parse(bad.stderr) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(badJson.ok).toBe(false);
    expect(badJson.error.code).toBe('INVALID_ARGUMENT');
    expect(CJK_RE.test(badJson.error.message)).toBe(false);
  });

  test('doctor 子命令在缺失与齐备状态下返回对应退出码与结构化载荷', async () => {
    const ok = await captureRun(['doctor', '--json', '--lang', 'en'], {
      deps: {
        platform: 'darwin',
        resolveBin: (n) => `/opt/homebrew/bin/${n}`,
        exec: () => ({ status: 0, stdout: 'vhs version 2.0.0\n', stderr: '' }),
      },
    });
    expect(ok.code).toBe(0);
    expect(JSON.parse(ok.stdout)).toMatchObject({ ok: true });

    const missing = await captureRun(['doctor', '--lang', 'en'], {
      deps: {
        platform: 'darwin',
        resolveBin: () => null,
      },
    });
    expect(missing.code).toBe(1);
    expect(CJK_RE.test(missing.stdout)).toBe(false);
    expect(missing.stdout).toContain('brew install vhs ffmpeg');
  });

  test('--cmd + --dry-run 支持免 .tape 预览计划', async () => {
    const res = await captureRun([
      '--cmd',
      'fan max',
      '--cmd',
      'fan auto',
      '-o',
      'fan-zh.mp4',
      '--resolution',
      '1080p',
      '--fps',
      '30',
      '--demo-lang',
      'zh',
      '-e',
      'CUSTOM=1',
      '--dry-run',
      '--json',
    ]);
    expect(res.code).toBe(0);
    const payload = JSON.parse(res.stdout) as {
      ok: boolean;
      dryRun: boolean;
      plan: {
        fps: number;
        demoLocale: string;
        layout: { canvasWidth: number; canvasHeight: number };
      };
    };
    expect(payload.ok).toBe(true);
    expect(payload.dryRun).toBe(true);
    expect(payload.plan.fps).toBe(30);
    expect(payload.plan.demoLocale).toBe('zh');
    expect(payload.plan.layout.canvasWidth).toBe(1920);
    expect(payload.plan.layout.canvasHeight).toBe(1080);
  });

  test('传入 .tape 文件通过注入依赖完成端到端渲染', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'reel-cli-test-'));
    try {
      const tapePath = join(dir, 'demo.tape');
      const outPath = join(dir, 'demo.mp4');
      writeFileSync(tapePath, 'Show\nType "echo hi"\nEnter\nSleep 1s\n');

      const tinyPng = encodeRgbPng(2, 2, new Uint8Array(2 * 2 * 3).fill(22));
      const res = await captureRun(
        [tapePath, '-o', outPath, '--fps', '30', '--json'],
        {
          cwd: dir,
          deps: {
            resolveBin: (n) => `/mock/${n}`,
            exec: (bin, args) => {
              if (bin.endsWith('/vhs')) {
                const m = /Output "([^"]+)"/.exec(
                  readFileSync(args[0]!, 'utf8'),
                );
                mkdirSync(m![1]!, { recursive: true });
                writeFileSync(join(m![1]!, 'frame-text-00001.png'), tinyPng);
                writeFileSync(join(m![1]!, 'frame-cursor-00001.png'), tinyPng);
                return { status: 0, stdout: '', stderr: '' };
              }
              if (bin.endsWith('/ffmpeg')) {
                writeFileSync(args[args.length - 1]!, Buffer.from('MP4'));
                return { status: 0, stdout: '', stderr: '' };
              }
              return { status: 0, stdout: '{}', stderr: '' };
            },
          },
        },
      );
      expect(res.code).toBe(0);
      expect(existsSync(outPath)).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

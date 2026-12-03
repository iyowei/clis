/**
 * `@iyowei/wake-cli` 原生双语 (`--lang en` / `--lang en --json`) 零中文泄漏契约测试:
 * 覆盖参数校验、缺省/损坏配置、重复写入、中继故障转移、子网不匹配告警、局部 UDP 失败与诊断模式。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { type WakeDeps, saveWakeConfig } from '@iyowei/wake';

import { parseArgs } from './args.ts';
import { runWakeCli } from './cli.ts';
import { type WakeInitIO, runInitCommand } from './init.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const EN_MODES: ReadonlyArray<{ extra: readonly string[]; isJson: boolean }> = [
  { extra: ['--lang', 'en'], isJson: false },
  { extra: ['--lang', 'en', '--json'], isJson: true },
];
const dirs: string[] = [];

function allocDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'wake-cli-locale-'));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  while (dirs.length > 0) {
    rmSync(dirs.pop()!, { recursive: true, force: true });
  }
});

async function runCliCapture(
  argv: readonly string[],
  deps?: WakeDeps,
): Promise<{ code: number; stdout: string; stderr: string }> {
  const out: string[] = [];
  const err: string[] = [];
  const code = await runWakeCli(argv, {
    isInteractive: () => false,
    colorChannels: () => ({ stdout: false, stderr: false }),
    out: (line) => out.push(line),
    err: (line) => err.push(line),
    ...(deps !== undefined ? { deps } : {}),
  });
  return { code, stdout: out.join('\n'), stderr: err.join('\n') };
}

describe('wake-cli --lang en / --lang en --json 零中文泄漏', () => {
  test('参数校验错误在文本与 JSON 模式下均零 CJK', async () => {
    const invalidCases: ReadonlyArray<readonly string[]> = [
      ['--mac', 'not-a-mac'],
      ['--port', '70000'],
      ['--host', 'host;rm'],
      ['--broadcast', '999.0.0.1'],
      ['--relay', 'bad relay'],
      ['-bad-target'],
      ['--local-only', '--no-local-fallback'],
      ['--timeout', '0'],
      ['list', '--mac', '00:11:22:33:44:55'],
      ['doctor', '--host', '192.0.2.10'],
    ];

    for (const args of invalidCases) {
      for (const { extra, isJson } of EN_MODES) {
        const res = await runCliCapture([...args, ...extra]);
        expect(res.code).toBe(1);
        expect(res.stdout).not.toMatch(CJK_RE);
        expect(res.stderr).not.toMatch(CJK_RE);
        expect(res.stderr.trim().length).toBeGreaterThan(0);
        if (isJson) {
          const parsed = JSON.parse(res.stderr) as {
            ok: boolean;
            error: { code: string; message: string };
          };
          expect(parsed.ok).toBe(false);
          expect(parsed.error.message).not.toMatch(CJK_RE);
        }
      }
    }
  });

  test('缺省配置、损坏配置与重复 init 目标在文本与 JSON 模式下均零 CJK', async () => {
    const dir = allocDir();
    const absentCfg = join(dir, 'absent.json');
    const brokenCfg = join(dir, 'broken.json');
    writeFileSync(brokenCfg, '{broken', 'utf8');
    const existingCfg = join(dir, 'existing.json');
    saveWakeConfig(existingCfg, {
      version: 1,
      defaultTarget: 'box',
      targets: { box: { macs: ['00:11:22:33:44:55'] } },
    });

    const failureCmds: ReadonlyArray<readonly string[]> = [
      ['--config', absentCfg],
      ['--config', brokenCfg],
      ['list', '--config', brokenCfg],
      ['--config', existingCfg, 'missing-target'],
      [
        'init',
        '--config',
        existingCfg,
        '--name',
        'box',
        '--mac',
        '00:11:22:33:44:55',
      ],
      ['init', '--config', absentCfg],
    ];

    for (const args of failureCmds) {
      for (const { extra, isJson } of EN_MODES) {
        const res = await runCliCapture([...args, ...extra]);
        expect(res.code).toBe(1);
        expect(res.stdout).not.toMatch(CJK_RE);
        expect(res.stderr).not.toMatch(CJK_RE);
        if (isJson) {
          const parsed = JSON.parse(res.stderr) as {
            ok: boolean;
            error: { message: string };
          };
          expect(parsed.ok).toBe(false);
          expect(parsed.error.message).not.toMatch(CJK_RE);
        }
      }
    }
  });
});

describe('wake-cli --lang en / --lang en --json 运行时中继与交互零中文泄漏', () => {
  test('中继回退、子网不匹配、部分 UDP 告警、禁止回退与 doctor 诊断在文本与 JSON 模式下均零 CJK', async () => {
    const dir = allocDir();
    const brokenCfg = join(dir, 'broken.json');
    writeFileSync(brokenCfg, '{broken', 'utf8');

    const fallbackDeps = {
      network: {
        listInterfaces: () => [],
        probeTcp: async () => ({ reachable: false, latencyMs: 1 }),
        sendUdpBurst: async () => ({
          packetsSent: 1,
          destinations: ['192.0.2.50', '255.255.255.255'],
          sourceAddresses: [],
          warnings: ['default -> 255.255.255.255:9: EACCES'],
        }),
      },
      relay: {
        dispatchViaRelay: async ({ locale }: { locale?: 'zh' | 'en' }) => {
          expect(locale).toBe('en');
          return { ok: false, reason: 'SSH jump host timed out' };
        },
      },
    };

    const textFallback = await runCliCapture(
      [
        '--lang',
        'en',
        '--mac',
        '00:11:22:33:44:55',
        '--host',
        '192.0.2.50',
        '--relay',
        'bastion-1',
        '--no-wait',
      ],
      fallbackDeps,
    );
    expect(textFallback.code).toBe(0);
    expect(textFallback.stdout).toContain('SSH jump host timed out');
    expect(textFallback.stdout).toContain(
      'fell back to local LAN UDP broadcast',
    );
    expect(textFallback.stdout).toContain('Partial UDP broadcast send failure');
    expect(textFallback.stdout).not.toMatch(CJK_RE);
    expect(textFallback.stderr).not.toMatch(CJK_RE);

    const jsonFallback = await runCliCapture(
      [
        '--lang',
        'en',
        '--json',
        '--mac',
        '00:11:22:33:44:55',
        '--host',
        '192.0.2.50',
        '--relay',
        'bastion-1',
        '--no-wait',
      ],
      fallbackDeps,
    );
    expect(jsonFallback.code).toBe(0);
    expect(jsonFallback.stdout).not.toMatch(CJK_RE);
    expect(jsonFallback.stderr).not.toMatch(CJK_RE);
    const parsedReport = JSON.parse(jsonFallback.stdout) as {
      warnings: Array<{ code: string; message: string }>;
      relayAttempts: Array<{ reason?: string }>;
    };
    expect(parsedReport.warnings.length).toBe(3);
    expect(parsedReport.relayAttempts[0]?.reason).toBe(
      'SSH jump host timed out',
    );

    for (const { extra } of EN_MODES) {
      const noFallback = await runCliCapture(
        [
          '--mac',
          '00:11:22:33:44:55',
          '--relay',
          'bastion-1',
          '--no-local-fallback',
          '--no-wait',
          ...extra,
        ],
        {
          relay: {
            dispatchViaRelay: async ({ locale }) => {
              expect(locale).toBe('en');
              return { ok: false };
            },
          },
        },
      );
      expect(noFallback.code).toBe(1);
      expect(noFallback.stdout).not.toMatch(CJK_RE);
      expect(noFallback.stderr).not.toMatch(CJK_RE);
    }

    for (const { extra, isJson } of EN_MODES) {
      const docBroken = await runCliCapture(
        ['doctor', '--config', brokenCfg, ...extra],
        {
          network: { listInterfaces: () => [] },
        },
      );
      expect(docBroken.code).toBe(0);
      expect(docBroken.stdout).not.toMatch(CJK_RE);
      expect(docBroken.stderr).not.toMatch(CJK_RE);
      if (isJson) {
        const parsed = JSON.parse(docBroken.stdout) as { configError?: string };
        expect(parsed.configError).toBeDefined();
        expect(parsed.configError!).not.toMatch(CJK_RE);
      }
    }
  });

  test('交互式 wake init 在 locale: en 下内联校验报错与保存结果零 CJK', async () => {
    const dir = allocDir();
    const cfgPath = join(dir, 'wake.json');
    const parsed = parseArgs(['init', '--config', cfgPath], 'en');
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    const answers: Array<string | boolean | null> = [
      '-bad',
      'nas',
      'not-mac',
      '00:11:22:33:44:55',
      'bad;host',
      '192.0.2.10',
      'bad relay',
      'bastion-a',
      true,
    ];
    const lines: string[] = [];
    const io: WakeInitIO = {
      color: false,
      async ask(question, hint) {
        lines.push(hint ? `${question} [${hint}]` : question);
        const next = answers.shift();
        return typeof next === 'string' ? next : null;
      },
      async confirm(question) {
        lines.push(question);
        const next = answers.shift();
        return typeof next === 'boolean' ? next : null;
      },
      print(line) {
        lines.push(line);
      },
      close() {},
    };

    const code = await runInitCommand({
      cli: parsed.options,
      locale: 'en',
      color: false,
      interactive: true,
      out: (line) => lines.push(line),
      err: (line) => lines.push(line),
      discoverNeighbors: async () => [],
      io,
    });
    expect(code).toBe(0);
    const allText = lines.join('\n');
    expect(allText).toContain('Invalid target name');
    expect(allText).toContain('Invalid MAC address');
    expect(allText).toContain('Invalid host address');
    expect(allText).toContain('Invalid SSH relay identifier');
    expect(allText).toContain('Saved target nas');
    expect(allText).not.toMatch(CJK_RE);
  });
});

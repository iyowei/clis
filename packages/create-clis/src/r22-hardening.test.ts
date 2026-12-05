/**
 * R22 `create-clis` 语言回退、控制字符净化与根值旗标作用域回归 (`R22-B06`/`B07`/`NB05`):
 * - `--lang zh --lang= --lang en --json` / `--lang zh --lang bad --lang en --json` 零 CJK;
 * - `OS=en + CLIS_LANG=zh` 下 `lang --lang bad --lang system --json` 全英文零 CJK;
 * - 含 ANSI/OSC 8/C0/C1/BiDi 的错误消息与 `nextSteps` 展示路径零控制字符泄漏;
 * - 根级 `--pm -- --json --lang en` 绝不穿透 `--` 激活 `--json` 或 `--lang en`。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { nextSteps } from './cli-helpers.ts';
import { parseFlags } from './variables.ts';

const CLI_TS = resolve(import.meta.dir, 'cli.ts');

describe('R22 create-clis 语言优先级、ANSI 净化与作用域护栏', () => {
  test('R22-B06 & B07: parseFlags 重复 --lang 不退回旧语言且 nextSteps 净化转义序列', () => {
    const r1 = parseFlags(
      ['--lang', 'zh', '--lang=', '--lang', 'en', '--json'],
      'en',
      'en',
    );
    expect('error' in r1).toBe(true);
    if ('error' in r1) {
      expect(/[\u4e00-\u9fff]/.test(r1.error)).toBe(false);
    }

    const r2 = parseFlags(
      ['--lang', 'zh', '--lang', 'bad', '--lang', 'en', '--json'],
      'en',
      'en',
    );
    expect('error' in r2).toBe(true);
    if ('error' in r2) {
      expect(/[\u4e00-\u9fff]/.test(r2.error)).toBe(false);
    }

    const steps = nextSteps(
      '/tmp/demo-\x1b[31mRED\x1b[0m-\x1b]8;;https://evil\x07L\x1b]8;;\x07-\u202e\x07',
      true,
      'standard',
      'demo',
      'en',
    );
    expect(steps).not.toContain('\x1b');
    expect(steps).not.toContain('[31m');
    expect(steps).not.toContain('https://evil');
    expect(steps).not.toContain('\x07');
    expect(steps).not.toContain('\u202e');
  });

  test('R22-B06/B07/NB05 (端到端): 重复 --lang、lang --lang system、错误通道 ANSI 与 --pm -- 穿透防护', () => {
    const home = mkdtempSync(join(tmpdir(), 'create-clis-r22-'));
    try {
      const baseEnv: NodeJS.ProcessEnv = {
        ...process.env,
        HOME: home,
        USERPROFILE: home,
        XDG_CONFIG_HOME: join(home, '.config'),
        LC_ALL: 'en_US.UTF-8',
        LANG: 'en_US.UTF-8',
        CLIS_TEST_OS_LOCALE: 'en-US',
        CLIS_LANG: 'zh',
      };
      delete baseEnv.CREATE_CLIS_LANG;

      const r1 = spawnSync(
        process.execPath,
        [CLI_TS, '--lang', 'zh', '--lang=', '--lang', 'en', '--json'],
        { env: baseEnv, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r1.status).toBe(1);
      const j1 = JSON.parse(r1.stderr.trim()) as {
        ok: boolean;
        error: { message: string };
      };
      expect(j1.ok).toBe(false);
      expect(/[\u4e00-\u9fff]/.test(j1.error.message)).toBe(false);

      const r2 = spawnSync(
        process.execPath,
        [CLI_TS, 'lang', '--lang', 'bad', '--lang', 'system', '--json'],
        { env: baseEnv, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r2.status).toBe(1);
      const j2 = JSON.parse(r2.stderr.trim()) as {
        ok: boolean;
        error: { message: string };
      };
      expect(j2.ok).toBe(false);
      expect(/[\u4e00-\u9fff]/.test(j2.error.message)).toBe(false);

      const r3 = spawnSync(
        process.execPath,
        [
          CLI_TS,
          '--lang',
          'en',
          '--json',
          '--unknown=\x1b[31mRED\x1b[0m\x1b]8;;https://evil\x07X\x1b]8;;\x07\x07\u009b32mY',
        ],
        { env: baseEnv, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r3.status).toBe(1);
      const j3 = JSON.parse(r3.stderr.trim()) as {
        ok: boolean;
        error: { message: string };
      };
      expect(j3.error.message).not.toContain('\x1b');
      expect(j3.error.message).not.toContain('[31m');
      expect(j3.error.message).not.toContain('https://evil');
      expect(/\p{Cc}/u.test(j3.error.message)).toBe(false);

      const r4 = spawnSync(
        process.execPath,
        [CLI_TS, '--pm', '--', '--json', '--lang', 'en'],
        { env: baseEnv, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r4.status).toBe(1);
      // 根级未知 --pm 不得消耗 --, 故 --json 与 --lang en 均不生效 (输出中文纯文本而非 JSON)
      expect(r4.stderr.trim().startsWith('{')).toBe(false);
      expect(/[\u4e00-\u9fff]/.test(r4.stderr)).toBe(true);

      // R23-B02: 前置 -h uninstall --pm -- 不穿透且双趟解析器作用域一致零中英混血
      const r5 = spawnSync(
        process.execPath,
        [
          CLI_TS,
          '--lang',
          'bad',
          '--lang',
          'zh',
          'update',
          '--pm',
          '--',
          '--lang',
          'system',
          '--json',
        ],
        { env: baseEnv, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r5.status).toBe(1);
      const j5 = JSON.parse(r5.stderr.trim()) as {
        error: { message: string };
      };
      expect(/[\u4e00-\u9fff]/.test(j5.error.message)).toBe(false);

      const r6 = spawnSync(
        process.execPath,
        [CLI_TS, '-h', 'uninstall', '--pm', '--', '--lang', 'zh', '--json'],
        {
          env: { ...baseEnv, CLIS_LANG: 'en' },
          encoding: 'utf8',
          timeout: 20_000,
        },
      );
      expect(r6.status).toBe(1);
      expect(/[\u4e00-\u9fff]/.test(r6.stderr)).toBe(false);
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }, 30_000);
});

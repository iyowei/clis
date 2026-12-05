/**
 * R22 `codd-cli` 成功面板 ANSI/OSC 净化、`--lang system` 与根值旗标作用域回归 (`R22-B06`/`B07`/`NB05`)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { formatSummaryCardLines } from './ui/widgets.ts';

const CLI_TS = resolve(import.meta.dir, 'cli.ts');

describe('R22 codd-cli 面板控制字符净化、lang system 与作用域护栏', () => {
  test('R22-B07: formatSummaryCardLines 净化行值与标题中的 ANSI/OSC/C0/C1/BiDi', () => {
    const lines = formatSummaryCardLines(
      'Title \x1b[31mRED\x1b[0m',
      'fp \x07\u202e',
      [
        [
          'Bundle \x1b[32mDir\x1b[0m',
          '/tmp/out-\x1b[31mRED\x1b[0m-\x1b]8;;https://evil.test\x07L\x1b]8;;\x07-\u009b33mC1\u009b0m\x07',
        ],
      ],
      80,
    );
    const joined = lines.join('\n');
    expect(joined).not.toContain('https://evil.test');
    expect(joined).not.toContain('\x07');
    expect(joined).not.toContain('\u202e');
    expect(joined).not.toContain('\u009b');
    expect(joined).toContain('/tmp/out-RED-L-C1');
  });

  test('R22-B06 & NB05 (端到端): OS=en + CLIS_LANG=zh 下 lang --lang system 全英文且 --pm -- 不穿透', () => {
    const home = mkdtempSync(join(tmpdir(), 'codd-r22-'));
    try {
      const env: NodeJS.ProcessEnv = {
        ...process.env,
        HOME: home,
        USERPROFILE: home,
        XDG_CONFIG_HOME: join(home, '.config'),
        LC_ALL: 'en_US.UTF-8',
        LANG: 'en_US.UTF-8',
        CLIS_TEST_OS_LOCALE: 'en-US',
        CLIS_LANG: 'zh',
      };
      delete env.CODD_LANG;

      const r1 = spawnSync(
        process.execPath,
        [CLI_TS, 'lang', '--lang', 'bad', '--lang', 'system', '--json'],
        { env, encoding: 'utf8', timeout: 20_000 },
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
        [CLI_TS, '--pm', '--', '--json', '--lang', 'en'],
        { env, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r2.status).toBe(1);
      expect(r2.stderr.trim().startsWith('{')).toBe(false);
      expect(/[\u4e00-\u9fff]/.test(r2.stderr)).toBe(true);
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }, 30_000);
});

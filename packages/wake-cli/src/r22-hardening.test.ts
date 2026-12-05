/**
 * R22 `wake-cli` `--lang system` 回退与根值旗标作用域回归 (`R22-B06`/`NB05`)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const CLI_TS = resolve(import.meta.dir, 'cli.ts');

describe('R22 wake-cli lang system 与作用域护栏', () => {
  test('R22-B06 & NB05: OS=en + CLIS_LANG=zh 下 --lang bad --lang system 全英文且 --pm -- 不穿透', () => {
    const home = mkdtempSync(join(tmpdir(), 'wake-r22-'));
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
      delete env.WAKE_LANG;

      const r1 = spawnSync(
        process.execPath,
        [CLI_TS, '--lang', 'bad', '--lang', 'system', '--json'],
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

      // R23-B02 & B05: wake lang -c -- 不得穿透激活 --lang zh, 且剥离 8-bit C1/BiDi
      const r3 = spawnSync(
        process.execPath,
        [CLI_TS, '--lang', 'en', '--json', 'lang', '-c', '--', '--lang', 'zh'],
        { env: { ...env, CLIS_LANG: 'en' }, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r3.status).toBe(1);
      const j3 = JSON.parse(r3.stderr.trim()) as {
        error: { message: string };
      };
      expect(/[\u4e00-\u9fff]/.test(j3.error.message)).toBe(false);

      const r4 = spawnSync(
        process.execPath,
        [
          CLI_TS,
          '--lang',
          'en',
          '--json',
          '--bad-\u202eEVIL-\u009b32mC1\u009b0m',
        ],
        { env, encoding: 'utf8', timeout: 20_000 },
      );
      expect(r4.status).toBe(1);
      const j4 = JSON.parse(r4.stderr.trim()) as {
        error: { message: string };
      };
      expect(j4.error.message).not.toContain('\u202e');
      expect(j4.error.message).not.toContain('32m');
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }, 30_000);
});

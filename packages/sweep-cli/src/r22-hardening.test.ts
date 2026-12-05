/**
 * R22 `sweep-cli` `--lang system` 回退与根值旗标作用域回归 (`R22-B06`/`NB05`)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const CLI_TS = resolve(import.meta.dir, 'cli.ts');

describe('R22 sweep-cli lang system 与作用域护栏', () => {
  test('R22-B06 & NB05: OS=en + CLIS_LANG=zh 下 lang --lang bad --lang system 全英文且 --pm -- 不穿透', () => {
    const home = mkdtempSync(join(tmpdir(), 'sweep-cli-r22-'));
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
      delete env.SWEEP_LANG;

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

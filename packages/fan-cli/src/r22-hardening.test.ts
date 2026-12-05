/**
 * R22 `fan-cli` `--lang system` 回退与根值旗标作用域回归 (`R22-B06`/`NB05`)。
 */
import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runCli } from './cli.ts';

describe('R22 fan-cli lang system 与作用域护栏', () => {
  test('R22-B06 & NB05: OS=en + CLIS_LANG=zh 下 lang --lang bad --lang system 全英文且 --pm -- 不穿透', async () => {
    const home = mkdtempSync(join(tmpdir(), 'fan-cli-r22-'));
    try {
      const env: Record<string, string | undefined> = {
        HOME: home,
        USERPROFILE: home,
        XDG_CONFIG_HOME: join(home, '.config'),
        LC_ALL: 'en_US.UTF-8',
        LANG: 'en_US.UTF-8',
        CLIS_TEST_OS_LOCALE: 'en-US',
        CLIS_LANG: 'zh',
      };

      const err1: string[] = [];
      const code1 = await runCli(
        ['lang', '--lang', 'bad', '--lang', 'system', '--json'],
        {
          env,
          homedir: home,
          platform: 'linux',
          out: () => {},
          err: (line) => err1.push(line),
          stdoutColor: false,
          stderrColor: false,
        },
      );
      expect(code1).toBe(1);
      const j1 = JSON.parse(err1.join('\n').trim()) as {
        ok: boolean;
        error: { message: string };
      };
      expect(j1.ok).toBe(false);
      expect(/[\u4e00-\u9fff]/.test(j1.error.message)).toBe(false);

      const err2: string[] = [];
      const code2 = await runCli(['--pm', '--', '--json', '--lang', 'en'], {
        env,
        homedir: home,
        platform: 'linux',
        out: () => {},
        err: (line) => err2.push(line),
        stdoutColor: false,
        stderrColor: false,
      });
      expect(code2).toBe(1);
      const out2 = err2.join('\n').trim();
      expect(out2.startsWith('{')).toBe(false);
      expect(/[\u4e00-\u9fff]/.test(out2)).toBe(true);

      // R23-B02: 英文模式下根级 --pm / --registry 紧邻 -- 不得激活后续 --lang zh
      const enEnv = { ...env, CLIS_LANG: 'en' };
      for (const flag of ['--pm', '--registry']) {
        const errEn: string[] = [];
        const codeEn = await runCli(['--json', flag, '--', '--lang', 'zh'], {
          env: enEnv,
          homedir: home,
          platform: 'linux',
          out: () => {},
          err: (line) => errEn.push(line),
          stdoutColor: false,
          stderrColor: false,
        });
        expect(codeEn).toBe(1);
        const jEn = JSON.parse(errEn.join('\n').trim()) as {
          ok: boolean;
          error: { message: string };
        };
        expect(jEn.ok).toBe(false);
        expect(/[\u4e00-\u9fff]/.test(jEn.error.message)).toBe(false);
      }
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  });
});

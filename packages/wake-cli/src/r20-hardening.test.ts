/**
 * R20 `@iyowei/wake-cli` 契约加固回归 (`R20-B07` / `R20-NB05`):
 * - 相邻双值旗标前置于 `--` 与重复 `--lang en --lang invalid --json` 严格零中文 JSON;
 * - `wake lang <ANSI>` 在真实 CLI 与注入回调下均零裸 `\x1b` 泄漏;
 * - `wake lang --help --lang en` 透传 `docsUrl` 与全仓对齐。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runWakeCli } from './cli.ts';

const CLI_PATH = join(import.meta.dir, 'cli.ts');

function runBin(argv: string[]): {
  status: number | null;
  stdout: string;
  stderr: string;
} {
  const home = mkdtempSync(join(tmpdir(), 'wake-r20-'));
  try {
    const res = spawnSync(process.execPath, [CLI_PATH, ...argv], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
      env: {
        ...process.env,
        HOME: home,
        USERPROFILE: home,
        APPDATA: join(home, 'AppData', 'Roaming'),
        LOCALAPPDATA: join(home, 'AppData', 'Local'),
        XDG_CONFIG_HOME: join(home, '.config'),
        CLIS_TEST_OS_LOCALE: 'zh-CN',
        WAKE_LANG: '',
        CLIS_LANG: '',
      },
    });
    return {
      status: res.status,
      stdout: res.stdout ?? '',
      stderr: res.stderr ?? '',
    };
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

describe('R20 wake-cli 参数状态机、ANSI 净化与 docsUrl 回归', () => {
  test('R20-B07: 相邻双值旗标与重复 --lang en --lang invalid --json 输出零中文合法 JSON', () => {
    for (const argv of [
      ['update', '--pm', '--pm', '--', '--json', '--lang', 'en'],
      ['update', '--pm', '--registry', '--', '--json', '--lang', 'en'],
      ['--lang', 'en', '--lang', 'invalid', '--json'],
      ['--lang', 'en', 'update', '--lang', 'invalid', '--json'],
    ]) {
      const res = runBin(argv);
      expect(res.status).toBe(1);
      expect(res.stdout.trim()).toBe('');
      const body = JSON.parse(res.stderr.trim()) as {
        ok: boolean;
        error: { message: string };
      };
      expect(body.ok).toBe(false);
      expect(body.error.message).not.toMatch(/[\u4e00-\u9fff]/);
    }
  }, 60_000);

  test('R20-B07 / NB05: wake lang 净化 ANSI ESC、不泄露控制字符并透传 docsUrl', async () => {
    const res = runBin(['lang', '\u001b[31mINJECTED\u001b[0m', '--lang', 'en']);
    expect(res.status).toBe(1);
    expect(res.stderr).not.toContain('\u001b');
    expect(res.stderr).toContain('INJECTED');

    const out: string[] = [];
    const code = await runWakeCli(['lang', '--help', '--lang', 'en'], {
      out: (l) => out.push(l),
      err: () => {},
    });
    expect(code).toBe(0);
    expect(out.join('\n')).toContain(
      'https://github.com/iyowei/clis/tree/main/packages/wake-cli',
    );
  }, 30_000);
});

/**
 * R20 `create-clis` 契约加固回归 (`R20-B07` / `R20-NB05`):
 * - 相邻双值旗标 (`update --pm --pm -- --json --lang en` / `--name --name -- --json --lang en`) 零中文 JSON;
 * - 重复 `--lang en --lang invalid --json` 继承英文;
 * - `create-clis lang --help --lang en` 透传 `docsUrl`。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const CLI_PATH = join(import.meta.dir, 'cli.ts');

function runCreateClis(argv: string[]): {
  status: number | null;
  stdout: string;
  stderr: string;
} {
  const home = mkdtempSync(join(tmpdir(), 'create-clis-r20-'));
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
        CREATE_CLIS_LANG: '',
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

describe('R20 create-clis 参数状态机、重复 --lang 与 docsUrl 回归', () => {
  test('R20-B07: 相邻双值旗标与重复 --lang en --lang invalid --json 输出零中文合法 JSON', () => {
    for (const argv of [
      ['update', '--pm', '--pm', '--', '--json', '--lang', 'en'],
      ['--name', '--name', '--', '--json', '--lang', 'en'],
      ['--lang', 'en', '--lang', 'invalid', '--json'],
      ['--lang', 'en', 'update', '--lang', 'invalid', '--json'],
    ]) {
      const res = runCreateClis(argv);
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

  test('R20-NB05: create-clis lang --help --lang en 展示仓库文档链接', () => {
    const res = runCreateClis(['lang', '--help', '--lang', 'en']);
    expect(res.status).toBe(0);
    expect(res.stdout).toContain(
      'https://github.com/iyowei/clis/tree/main/packages/create-clis',
    );
  }, 30_000);
});

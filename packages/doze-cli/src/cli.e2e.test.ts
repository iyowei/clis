import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const PKG_ROOT = resolve(import.meta.dir, '..');
const BIN_ENTRY = join(PKG_ROOT, 'bin', 'doze.mjs');
const PKG_VERSION = (
  JSON.parse(readFileSync(join(PKG_ROOT, 'package.json'), 'utf8')) as {
    version: string;
  }
).version;

function runIsolated(
  args: readonly string[],
  homeDir: string,
): { status: number | null; stdout: string; stderr: string } {
  const cleanEnv: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (k === 'DOZE_CONFIG' || k === 'CLIS_LANG' || k === 'DOZE_LANG') continue;
    cleanEnv[k] = v;
  }
  const res = spawnSync(process.execPath, [BIN_ENTRY, ...args], {
    cwd: PKG_ROOT,
    env: {
      ...cleanEnv,
      HOME: homeDir,
      USERPROFILE: homeDir,
      APPDATA: join(homeDir, 'AppData', 'Roaming'),
      XDG_CONFIG_HOME: join(homeDir, '.config'),
      NO_COLOR: '1',
      TERM: 'dumb',
      LC_ALL: 'C',
      CI_SKIP_UPDATE_CHECK: '1',
    },
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 20_000,
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
  };
}

describe('@iyowei/doze-cli 子进程 E2E 冒烟', () => {
  test('版本、帮助对称、--dry-run 预览与非法参数结构化 JSON 报错', () => {
    const home = mkdtempSync(join(tmpdir(), 'doze-e2e-'));
    try {
      const ver = runIsolated(['-V'], home);
      expect(ver.status).toBe(0);
      expect(ver.stdout.trim()).toBe(PKG_VERSION);

      const hLong = runIsolated(['--help', '--lang', 'en'], home);
      const hShort = runIsolated(['-h', '--lang', 'en'], home);
      expect(hLong.status).toBe(0);
      expect(hLong.stdout).toBe(hShort.stdout);
      expect(/[\u4e00-\u9fff]/.test(hLong.stdout)).toBe(false);

      const dry = runIsolated(
        ['win', '--os', 'windows', '--dry-run', '--json'],
        home,
      );
      expect(dry.status).toBe(0);
      const report = JSON.parse(dry.stdout) as {
        status: string;
        os: string;
        dispatched: boolean;
      };
      expect(report.status).toBe('dry-run');
      expect(report.os).toBe('windows');
      expect(report.dispatched).toBe(false);

      const bad = runIsolated(['--bogus', '--json', '--lang', 'en'], home);
      expect(bad.status).toBe(1);
      const errBody = JSON.parse(bad.stderr) as {
        ok: boolean;
        error: { code: string };
      };
      expect(errBody.ok).toBe(false);
      expect(errBody.error.code).toBe('INVALID_ARGUMENT');
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }, 30_000);
});

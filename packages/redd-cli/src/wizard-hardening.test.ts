import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ConfigError } from '@iyowei/redd';

import { setReddLocale } from './i18n.ts';
import { assertSafeManifestSavePath } from './wizard-save.ts';

const SRC_CLI = resolve(dirname(fileURLToPath(import.meta.url)), 'cli.ts');

const createdDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-wiz-hard-'));
  createdDirs.push(dir);
  return dir;
};

afterEach(() => {
  setReddLocale('en');
  for (const dir of createdDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15_000);

describe('wizard ship-gate regression guards', () => {
  test('assertSafeManifestSavePath allows case-insensitive macOS system root links (/TMP, /Var) while still blocking user symlinks', () => {
    if (process.platform === 'darwin') {
      const sub = makeTmp();
      const target = join(sub, 'deploy.json');
      const upperVar = target.replace(/^\/var\b/i, '/Var');
      expect(() =>
        assertSafeManifestSavePath('/', upperVar, 'darwin'),
      ).not.toThrow();

      const tmpDir = `/TMP/redd-case-test-${String(process.pid)}`;
      expect(() =>
        assertSafeManifestSavePath('/', `${tmpDir}/deploy.json`, 'darwin'),
      ).not.toThrow();

      const realDir = join(sub, 'real');
      const linkDir = join(sub, 'link');
      mkdirSync(realDir, { recursive: true });
      writeFileSync(join(realDir, 'deploy.json'), '{}', 'utf8');
      symlinkSync(realDir, linkDir);
      expect(() =>
        assertSafeManifestSavePath(linkDir, 'deploy.json', 'darwin'),
      ).toThrow(ConfigError);
    } else {
      expect(() =>
        assertSafeManifestSavePath(
          '/',
          '/TMP/nonexistent-redd-test/deploy.json',
          'darwin',
        ),
      ).not.toThrow();
    }
  });

  test('wizard CLI rejects default Sentinel port 26479 in k8s-sentinel mode before saving manifest', () => {
    const home = makeTmp();
    const work = makeTmp();
    const piped = [
      '4', // k8s-sentinel
      'ha-port-check', // instance name
      '26479', // conflicting default sentinelPort -> rejected and retried
      '16479', // valid Redis port
      '1', // 1c2g hardware preset
      '1', // cache workload
      '1', // memory-only persistence
      'app:appuser:app:', // apps
      'data', // namespace
      'y', // save manifest
      'deploy.json', // filename
    ].join('\n');

    const env: Record<string, string | undefined> = {
      ...process.env,
      HOME: home,
      USERPROFILE: home,
      XDG_CONFIG_HOME: join(home, '.config'),
      XDG_DATA_HOME: join(home, '.local', 'share'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      NO_COLOR: '1',
    };
    delete env.REDD_HOME;

    const res = spawnSync(
      process.execPath,
      [SRC_CLI, 'wizard', '--local', '--lang', 'en'],
      {
        cwd: work,
        env,
        encoding: 'utf8',
        input: `${piped}\n`,
        stdio: ['pipe', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );

    expect(res.status).toBe(0);
    expect(res.stdout + res.stderr).toContain('26479');
    const saved = JSON.parse(
      readFileSync(join(work, 'deploy.json'), 'utf8'),
    ) as {
      mode: string;
      port: number;
    };
    expect(saved.mode).toBe('k8s-sentinel');
    expect(saved.port).toBe(16479);
  }, 30_000);
});

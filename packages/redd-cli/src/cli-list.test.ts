import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ConfigError, generateBundle } from '@iyowei/redd';

import { parseCliArgs } from './args.ts';
import {
  type WorkspaceInventory,
  formatExistingGlobalHint,
  scanGlobalInventory,
  scanLocalInventory,
} from './cli-list.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CLI_ENTRY = join(PKG_ROOT, 'src/cli.ts');
const CJK_RE = /[\u4E00-\u9FFF]/;

const tmpDirs: string[] = [];
const makeTmp = (prefix: string): string => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}, 15_000);

describe('redd-cli list / ls inventory & args', () => {
  test('parses list/ls flags, rejects conflicts, and scans global + local inventory without leaking secrets', () => {
    expect(parseCliArgs(['list'])).toMatchObject({ list: true, local: false });
    expect(parseCliArgs(['ls', '--local', '--json'])).toMatchObject({
      list: true,
      local: true,
      json: true,
    });
    expect(() => parseCliArgs(['list', '--dry-run'])).toThrow(ConfigError);
    expect(() => parseCliArgs(['list', '--global-only'])).toThrow(ConfigError);
    expect(() => parseCliArgs(['list', 'redis.json'])).toThrow(ConfigError);
    expect(() => parseCliArgs(['list', 'wizard'])).toThrow(ConfigError);

    const missing = join(makeTmp('redd-list-miss-'), 'absent');
    const emptyGlobal = scanGlobalInventory({
      stateDir: missing,
      workDir: missing,
      locale: 'en',
    });
    expect(emptyGlobal.instances).toEqual([]);
    expect(existsSync(missing)).toBe(false);

    const projDir = makeTmp('redd-list-proj-');
    const stateDir = makeTmp('redd-list-state-');
    const manifestPath = join(projDir, 'redis-shared.json');
    writeFileSync(
      manifestPath,
      JSON.stringify({
        mode: 'single',
        name: 'shared',
        port: 16479,
        persistence: 'hybrid',
        apps: [{ name: 'orders', user: 'orders_u', keyPrefix: 'orders:' }],
        nodes: [
          {
            os: 'windows',
            bindIp: '127.0.0.1',
            backupDir: 'C:/Users/dev/redd-backups',
          },
        ],
      }),
      'utf8',
    );
    const res = generateBundle({
      workDir: projDir,
      manifestPath,
      globalStateDir: stateDir,
      locale: 'en',
    });
    const adminPw = res.ephemeralCredentials!.system!.admin!.password;

    // Also add an unrelated package.json & ungenerated redis manifest in projDir
    writeFileSync(join(projDir, 'package.json'), '{"name":"app"}\n');
    writeFileSync(
      join(projDir, 'redis-cache.json'),
      JSON.stringify({
        mode: 'single',
        name: 'cache',
        apps: [{ name: 'app', user: 'appuser' }],
        nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
      }),
    );

    const globalInv = scanGlobalInventory({
      stateDir,
      workDir: projDir,
      locale: 'en',
    });
    expect(JSON.stringify(globalInv)).not.toContain(adminPw);
    expect(globalInv.instances).toHaveLength(1);
    expect(globalInv.instances[0]!.status).toBe('active');
    expect(globalInv.instances[0]!.fingerprint).toBe(res.fingerprint);

    const localInv = scanLocalInventory({
      localDir: projDir,
      stateDir,
      indexFile: res.globalIndexFile,
      locale: 'en',
    });
    expect(localInv.instances.map((i) => i.manifestFile).sort()).toEqual([
      'redis-cache.json',
      'redis-shared.json',
    ]);
    expect(
      localInv.instances.find((i) => i.manifestFile === 'redis-shared.json')
        ?.status,
    ).toBe('active');
    expect(
      localInv.instances.find((i) => i.manifestFile === 'redis-cache.json')
        ?.status,
    ).toBe('manifest-only');

    const hintEn = formatExistingGlobalHint(stateDir, 'en');
    expect(hintEn).toContain('redis-shared.json');
    expect(CJK_RE.test(hintEn ?? '')).toBe(false);
  });

  test('E2E: redd ls --json and redd list --lang en work across directories via XDG state index', () => {
    const xdgHome = makeTmp('redd-ls-home-');
    const projA = makeTmp('redd-ls-proja-');
    const cwdB = makeTmp('redd-ls-cwdb-');
    const env = {
      ...process.env,
      HOME: xdgHome,
      USERPROFILE: xdgHome,
      APPDATA: join(xdgHome, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(xdgHome, 'AppData', 'Local'),
      XDG_CONFIG_HOME: join(xdgHome, '.config'),
      XDG_DATA_HOME: join(xdgHome, '.local', 'share'),
      XDG_STATE_HOME: join(xdgHome, '.local', 'state'),
      REDD_HOME: '',
      REDD_STATE_HOME: '',
      NO_COLOR: '1',
      TERM: 'dumb',
    };

    const manifestPath = join(projA, 'redis-shared.json');
    writeFileSync(
      manifestPath,
      JSON.stringify({
        mode: 'single',
        name: 'shared',
        port: 16479,
        persistence: 'memory-only',
        apps: [{ name: 'app', user: 'appuser', keyPrefix: 'app:' }],
        nodes: [
          { os: 'linux', bindIp: '127.0.0.1', backupDir: '/var/backups/redd' },
        ],
      }),
      'utf8',
    );
    const gen = spawnSync('bun', [CLI_ENTRY, manifestPath, '--json'], {
      cwd: projA,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(gen.status, gen.stderr).toBe(0);

    const lsJson = spawnSync('bun', [CLI_ENTRY, 'ls', '--json'], {
      cwd: cwdB,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(lsJson.status, lsJson.stderr).toBe(0);
    const payload = JSON.parse(lsJson.stdout) as WorkspaceInventory & {
      ok: boolean;
    };
    expect(payload.ok).toBe(true);
    expect(payload.scope).toBe('global');
    expect(payload.instances).toHaveLength(1);
    expect(payload.instances[0]!.status).toBe('active');
    expect(payload.instances[0]!.manifestPath).toBe(manifestPath);

    const enRes = spawnSync('bun', [CLI_ENTRY, 'list', '--lang', 'en'], {
      cwd: cwdB,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(enRes.status, enRes.stderr).toBe(0);
    expect(enRes.stdout).toContain('redis-shared.json');
    expect(CJK_RE.test(enRes.stdout)).toBe(false);

    const localEmpty = spawnSync(
      'bun',
      [CLI_ENTRY, 'list', '--local', '--json'],
      {
        cwd: cwdB,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(localEmpty.status, localEmpty.stderr).toBe(0);
    expect(
      (JSON.parse(localEmpty.stdout) as WorkspaceInventory).instances,
    ).toEqual([]);
  }, 80_000);
});

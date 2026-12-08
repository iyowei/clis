import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ConfigError } from '@iyowei/redd';

import {
  resolveCliOutDir,
  resolveCliWorkspace,
  resolveGlobalWorkspaceDir,
  resolveManifestLookupPath,
} from './workspace.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CLI_ENTRY = join(PKG_ROOT, 'src/cli.ts');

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

describe('redd-cli workspace, companion lock & global index resolution', () => {
  test('resolves REDD_HOME, XDG_DATA_HOME, LOCALAPPDATA, rejects invalid REDD_HOME, and resolves local-first + bare-name lookup', () => {
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'darwin',
        env: { HOME: '/Users/alice' },
      }),
    ).toBe('/Users/alice/.local/share/redd');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'linux',
        env: { HOME: '/home/bob', XDG_DATA_HOME: '/srv/xdg-data' },
      }),
    ).toBe('/srv/xdg-data/redd');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'linux',
        env: { REDD_HOME: '/opt/redd-store/' },
      }),
    ).toBe('/opt/redd-store');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'win32',
        env: { LOCALAPPDATA: 'C:\\Users\\dev\\AppData\\Local' },
      }),
    ).toBe('C:\\Users\\dev\\AppData\\Local\\redd');

    expect(() =>
      resolveGlobalWorkspaceDir({
        platform: 'linux',
        env: { REDD_HOME: 'relative/redd' },
        locale: 'en',
      }),
    ).toThrow(ConfigError);

    const wsLocal = resolveCliWorkspace({
      cwd: '/work/proj',
      platform: 'linux',
      env: { HOME: '/home/bob' },
    });
    expect(wsLocal.scope).toBe('local');
    expect(wsLocal.workDir).toBe('/work/proj');
    expect(wsLocal.globalStateDir).toBe('/home/bob/.local/state/redd');

    const wsGlobalOnly = resolveCliWorkspace({
      globalOnly: true,
      cwd: '/work/proj',
      platform: 'linux',
      env: { HOME: '/home/bob' },
    });
    expect(wsGlobalOnly.scope).toBe('global-only');
    expect(wsGlobalOnly.workDir).toBe('/home/bob/.local/share/redd');

    const existing = new Set(['/work/proj/redis-shared.json']);
    expect(
      resolveManifestLookupPath('redis-shared', {
        localDir: '/work/proj',
        platform: 'linux',
        exists: (p) => existing.has(p),
      }),
    ).toBe('/work/proj/redis-shared.json');
    expect(
      resolveManifestLookupPath('./redis-shared.json', {
        localDir: '/work/proj',
        platform: 'linux',
        exists: (p) => existing.has(p),
      }),
    ).toBe('/work/proj/./redis-shared.json');
    expect(resolveCliOutDir('./out', '/work/proj', { platform: 'linux' })).toBe(
      '/work/proj/./out',
    );
    expect(
      resolveCliOutDir(undefined, '/work/proj', {
        platform: 'linux',
        globalDir: '/home/bob/.local/share/redd',
        globalOnly: true,
      }),
    ).toBe('/home/bob/.local/share/redd/dist');
  });

  test('E2E: local-first companion lock registers in XDG index, supports cross-dir bare-name rerun, and --global-only keeps cwd spotless', () => {
    const xdgHome = makeTmp('redd-ws-home-');
    const cwdA = makeTmp('redd-ws-cwda-');
    const cwdB = makeTmp('redd-ws-cwdb-');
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

    const wizLocalInput = [
      '1', // single
      'shared', // name
      '16479', // port
      '1', // 1c2g
      '1', // cache
      '1', // memory-only
      '', // default apps
      '1', // linux
      '', // 127.0.0.1
      '', // default backupDir
      '', // sshTarget
      'y', // save manifest
      'redis-shared', // omitted .json
      'y', // confirm auto-.json
    ].join('\n');
    const wizLocal = spawnSync('bun', [CLI_ENTRY, 'wizard'], {
      cwd: cwdA,
      env,
      input: `${wizLocalInput}\n`,
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(wizLocal.status, wizLocal.stderr).toBe(0);
    expect(existsSync(join(cwdA, 'redis-shared.json'))).toBe(true);
    expect(existsSync(join(cwdA, 'redis-shared.lock.json'))).toBe(true);
    expect(existsSync(join(cwdA, 'dist'))).toBe(true);
    expect(existsSync(join(cwdA, '.redd-state'))).toBe(false);

    // Cross-directory invocation from empty cwdB using bare name without .json
    const rerun = spawnSync(
      'bun',
      [CLI_ENTRY, 'redis-shared', '--dry-run', '--json'],
      {
        cwd: cwdB,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(rerun.status, rerun.stderr).toBe(0);
    const payload = JSON.parse(rerun.stdout) as {
      ok: boolean;
      deployId: string;
      lockFile: string;
    };
    expect(payload.ok).toBe(true);
    expect(payload.deployId).toBe('single-shared');
    expect(payload.lockFile).toBe(join(cwdA, 'redis-shared.lock.json'));
    expect(readdirSync(cwdB)).toEqual([]);

    // --global-only keeps cwdB completely untouched
    const extManifest = join(xdgHome, 'oneoff.json');
    writeFileSync(
      extManifest,
      JSON.stringify({
        mode: 'single',
        name: 'oneoff',
        port: 16481,
        apps: [{ name: 'app', user: 'appuser' }],
        nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
      }),
    );
    const globalOnlyRun = spawnSync(
      'bun',
      [CLI_ENTRY, '--global-only', extManifest, '--json'],
      {
        cwd: cwdB,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(globalOnlyRun.status, globalOnlyRun.stderr).toBe(0);
    const goPayload = JSON.parse(globalOnlyRun.stdout) as {
      ok: boolean;
      lockFile: string;
      bundleDirs: string[];
    };
    expect(goPayload.ok).toBe(true);
    expect(goPayload.lockFile).toContain('instances');
    expect(readdirSync(cwdB)).toEqual([]);
  }, 90_000);
});

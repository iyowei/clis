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

import { ConfigError } from '@iyowei/codd';
import {
  resolveGlobalIndexPath,
  upsertGlobalIndexEntry,
} from '@iyowei/db-state';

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

describe('codd-cli workspace & global index lookup', () => {
  test('resolves CODD_HOME, XDG_DATA_HOME, LOCALAPPDATA, --global-only, and rejects relative CODD_HOME', () => {
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'darwin',
        env: { HOME: '/Users/alice' },
      }),
    ).toBe('/Users/alice/.local/share/codd');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'linux',
        env: { HOME: '/home/bob', XDG_DATA_HOME: '/srv/xdg-data' },
      }),
    ).toBe('/srv/xdg-data/codd');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'linux',
        env: { CODD_HOME: '/opt/codd-store/' },
      }),
    ).toBe('/opt/codd-store');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'win32',
        env: { LOCALAPPDATA: 'C:\\Users\\dev\\AppData\\Local' },
      }),
    ).toBe('C:\\Users\\dev\\AppData\\Local\\codd');
    expect(
      resolveGlobalWorkspaceDir({
        platform: 'win32',
        env: { USERPROFILE: 'C:\\Users\\dev' },
      }),
    ).toBe('C:\\Users\\dev\\AppData\\Local\\codd');

    expect(() =>
      resolveGlobalWorkspaceDir({
        platform: 'linux',
        env: { CODD_HOME: 'relative/codd' },
        locale: 'en',
      }),
    ).toThrow(ConfigError);
    expect(() =>
      resolveGlobalWorkspaceDir({
        platform: 'win32',
        env: { CODD_HOME: '\\\\?\\C:\\bad' },
        locale: 'en',
      }),
    ).toThrow(ConfigError);

    const defaultWs = resolveCliWorkspace({
      cwd: '/work/proj',
      platform: 'linux',
      env: { HOME: '/home/bob' },
    });
    expect(defaultWs.scope).toBe('local');
    expect(defaultWs.workDir).toBe('/work/proj');
    expect(defaultWs.globalStateDir).toBe('/home/bob/.local/state/codd');

    const globalOnlyWs = resolveCliWorkspace({
      globalOnly: true,
      cwd: '/work/proj',
      platform: 'linux',
      env: { HOME: '/home/bob' },
    });
    expect(globalOnlyWs.scope).toBe('global-only');
    expect(globalOnlyWs.workDir).toBe('/home/bob/.local/share/codd');
    expect(globalOnlyWs.globalOnly).toBe(true);
  });

  test('resolves local manifests first, falls back to global index for bare names, and anchors -o to cwd', () => {
    const stateDir = makeTmp('codd-ws-idx-');
    const infraDir = makeTmp('codd-ws-infra-');
    const sharedFile = join(infraDir, 'mongodb-shared.json');
    const sharedLock = join(infraDir, 'mongodb-shared.lock.json');
    writeFileSync(sharedFile, '{}', 'utf8');
    writeFileSync(sharedLock, '{}', 'utf8');
    const idxFile = resolveGlobalIndexPath(stateDir);
    upsertGlobalIndexEntry(idxFile, 'codd', {
      fingerprint: 'a1b2c3d4e5f6',
      tool: 'codd',
      name: 'shared',
      mode: 'single',
      storage: 'local-lock',
      manifestPath: sharedFile,
      lockPath: sharedLock,
      endpoints: [],
      updatedAt: '2026-01-01T00:00:00.000Z',
    });

    const existing = new Set(['/work/proj/local-only.json']);
    const exists = (p: string) => existing.has(p);

    expect(
      resolveManifestLookupPath('local-only', {
        localDir: '/work/proj',
        globalIndexFile: idxFile,
        platform: 'linux',
        exists,
      }),
    ).toBe('/work/proj/local-only.json');

    expect(
      resolveManifestLookupPath('mongodb-shared', {
        localDir: '/work/proj',
        globalIndexFile: idxFile,
        platform: 'linux',
        exists,
      }),
    ).toBe(sharedFile);

    expect(
      resolveManifestLookupPath('./mongodb-shared.json', {
        localDir: '/work/proj',
        globalIndexFile: idxFile,
        platform: 'linux',
        exists,
      }),
    ).toBe('/work/proj/./mongodb-shared.json');

    expect(resolveCliOutDir('./out', '/work/proj', { platform: 'linux' })).toBe(
      '/work/proj/./out',
    );
    expect(
      resolveCliOutDir('/abs/out', '/work/proj', { platform: 'linux' }),
    ).toBe('/abs/out');
    expect(
      resolveCliOutDir(undefined, '/work/proj', {
        platform: 'linux',
        globalDir: '/home/bob/.local/share/codd',
        globalOnly: true,
      }),
    ).toBe('/home/bob/.local/share/codd/dist');
  });
});

describe('codd-cli local companion lock & --global-only E2E', () => {
  test('E2E: wizard saves service-first manifest + companion lock in cwd, cross-dir rerun reuses lock via global index, --global-only writes zero cwd files', () => {
    const globalHome = makeTmp('codd-ws-global-');
    const cwdA = makeTmp('codd-ws-cwda-');
    const cwdB = makeTmp('codd-ws-cwdb-');
    const cwdC = makeTmp('codd-ws-cwdc-');
    const env = {
      ...process.env,
      CODD_HOME: globalHome,
      NO_COLOR: '1',
      TERM: 'dumb',
    };

    // 1. Run wizard in cwdA: default name 'shared' -> saves mongodb-shared.json + mongodb-shared.lock.json
    const wizInput = [
      '1', // single
      '', // default name: shared
      '27117', // port
      '1', // 2c2g
      '1', // balanced
      'app:appu', // apps
      '1', // linux
      '127.0.0.1', // bindIp
      '/home/ops/srv/backups', // backupDir
      '', // sshTarget
      'y', // save manifest
      '', // default file: mongodb-shared.json
    ].join('\n');
    const wizRes = spawnSync('bun', [CLI_ENTRY, 'wizard'], {
      cwd: cwdA,
      env,
      input: `${wizInput}\n`,
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(wizRes.status, wizRes.stderr).toBe(0);
    expect(existsSync(join(cwdA, 'mongodb-shared.json'))).toBe(true);
    expect(existsSync(join(cwdA, 'mongodb-shared.lock.json'))).toBe(true);
    expect(existsSync(join(cwdA, 'dist'))).toBe(true);
    expect(existsSync(join(cwdA, '.codd-state'))).toBe(false);

    // 2. From completely unrelated cwdB, run `codd mongodb-shared --dry-run --json` via global index
    const rerun = spawnSync(
      'bun',
      [CLI_ENTRY, 'mongodb-shared', '--dry-run', '--json'],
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
    expect(payload.lockFile).toBe(join(cwdA, 'mongodb-shared.lock.json'));
    expect(readdirSync(cwdB)).toEqual([]);

    // 3. Explicit -o relative path anchors to cwdB without touching cwdB lock
    writeFileSync(join(cwdB, 'keep.txt'), 'ok');
    const outRes = spawnSync(
      'bun',
      [
        CLI_ENTRY,
        join(cwdA, 'mongodb-shared.json'),
        '-o',
        './exported-out',
        '--json',
      ],
      {
        cwd: cwdB,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(outRes.status, outRes.stderr).toBe(0);
    expect(existsSync(join(cwdB, 'exported-out'))).toBe(true);
    expect(existsSync(join(cwdB, 'mongodb-shared.lock.json'))).toBe(false);

    // 4. --global-only writes ZERO files into cwdC
    const goRes = spawnSync(
      'bun',
      [CLI_ENTRY, '--global-only', join(cwdA, 'mongodb-shared.json'), '--json'],
      {
        cwd: cwdC,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(goRes.status, goRes.stderr).toBe(0);
    const goPayload = JSON.parse(goRes.stdout) as {
      ok: boolean;
      lockFile: string;
      bundleDirs: string[];
    };
    expect(goPayload.ok).toBe(true);
    expect(
      goPayload.lockFile.startsWith(join(globalHome, 'state', 'instances')),
    ).toBe(true);
    expect(goPayload.bundleDirs[0]!.startsWith(join(globalHome, 'dist'))).toBe(
      true,
    );
    expect(readdirSync(cwdC)).toEqual([]);
  }, 120_000);
});

import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { generateBundle } from '@iyowei/codd';
import {
  resolveGlobalIndexPath,
  upsertGlobalIndexEntry,
} from '@iyowei/db-state';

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
  const dir = mkdtempSync(join(tmpdir(), prefix));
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

describe('codd-cli global & local inventory scanner', () => {
  test('scans global index health states, local directory locks, excludes symlinks & never leaks secrets', () => {
    const stateDir = makeTmp('codd-list-state-');
    const peerStateDir = makeTmp('codd-list-peer-');
    const ws = makeTmp('codd-list-ws-');

    // 1. Empty state dir -> zero instances
    const emptyInv = scanGlobalInventory({
      stateDir,
      peerStateDir,
      workDir: ws,
      locale: 'en',
    });
    expect(emptyInv.instances).toEqual([]);
    expect(emptyInv.conflicts).toEqual([]);

    // 2. Active manifest + companion lock generated via generateBundle
    const sharedPath = join(ws, 'mongodb-shared.json');
    writeFileSync(
      sharedPath,
      JSON.stringify({
        mode: 'single',
        name: 'shared',
        port: 17517,
        apps: [
          { db: 'insight', user: 'insight' },
          { db: 'links', user: 'links' },
        ],
        nodes: [
          {
            os: 'macos',
            bindIp: '127.0.0.1',
            sshTarget: 'woz',
            backupDir: '/Users/alice/srv/backups',
          },
        ],
      }),
      'utf8',
    );
    const rActive = generateBundle({
      workDir: ws,
      manifestPath: sharedPath,
      globalStateDir: stateDir,
      peerStateDir,
    });

    // 3. Global-only instance
    const rGlobalOnly = generateBundle({
      workDir: ws,
      globalStateDir: stateDir,
      peerStateDir,
      globalOnly: true,
      outDir: join(stateDir, 'dist'),
      manifest: {
        mode: 'single',
        name: 'ephem',
        port: 17518,
        apps: [{ db: 'app', user: 'appu' }],
        nodes: [{ os: 'linux', backupDir: '/home/ops/bak' }],
      },
    });

    // 4. Register live peer tool (redd) on same host:port to verify cross-tool conflict detection
    const peerManifestPath = join(ws, 'redis-cache.json');
    const peerLockPath = join(ws, 'redis-cache.lock.json');
    writeFileSync(peerManifestPath, '{}', 'utf8');
    writeFileSync(peerLockPath, '{}', 'utf8');
    upsertGlobalIndexEntry(resolveGlobalIndexPath(peerStateDir), 'redd', {
      fingerprint: 'fedcba987654',
      tool: 'redd',
      name: 'cache',
      mode: 'single',
      storage: 'local-lock',
      manifestPath: peerManifestPath,
      lockPath: peerLockPath,
      endpoints: [
        { hostKey: 'host:woz', host: 'woz', port: 17517, kind: 'data' },
      ],
      updatedAt: '2026-01-01T00:00:00.000Z',
    });

    // 5. Local-only extras: schema, example, manifest-only, invalid lock, symlink
    writeFileSync(join(ws, 'deploy.schema.json'), '{"type":"object"}', 'utf8');
    writeFileSync(
      join(ws, 'mongodb-2c2g.example.json'),
      JSON.stringify({
        mode: 'single',
        name: 'example',
        apps: [{ db: 'app', user: 'app' }],
      }),
      'utf8',
    );
    writeFileSync(
      join(ws, 'mongodb-draft.json'),
      JSON.stringify({
        mode: 'k8s-single',
        name: 'draft',
        apps: [{ db: 'app', user: 'app' }],
        k8s: { namespace: 'data' },
      }),
      'utf8',
    );
    writeFileSync(
      join(ws, 'mongodb-corrupt.json'),
      JSON.stringify({
        mode: 'single',
        name: 'corrupt',
        apps: [{ db: 'app', user: 'app' }],
      }),
      'utf8',
    );
    writeFileSync(
      join(ws, 'mongodb-corrupt.lock.json'),
      '{ broken-lock',
      'utf8',
    );
    const outside = join(makeTmp('codd-list-out-'), 'outside.json');
    writeFileSync(
      outside,
      JSON.stringify({
        mode: 'single',
        name: 'escaped',
        apps: [{ db: 'app', user: 'app' }],
      }),
      'utf8',
    );
    if (process.platform !== 'win32') {
      symlinkSync(outside, join(ws, 'mongodb-linked.json'));
    }

    const globalInv = scanGlobalInventory({
      stateDir,
      peerStateDir,
      workDir: ws,
      locale: 'en',
    });
    expect(globalInv.instances).toHaveLength(2);
    const activeEntry = globalInv.instances.find(
      (i) => i.fingerprint === rActive.fingerprint,
    )!;
    expect(activeEntry.status).toBe('active');
    expect(activeEntry.manifestFile).toBe('mongodb-shared.json');
    const goEntry = globalInv.instances.find(
      (i) => i.fingerprint === rGlobalOnly.fingerprint,
    )!;
    expect(goEntry.status).toBe('global-only');
    expect(globalInv.conflicts.length).toBeGreaterThanOrEqual(1);
    expect(globalInv.conflicts[0]?.otherTool).toBe('redd');
    expect(globalInv.conflicts[0]?.port).toBe(17517);

    // Zero secrets in serialized global inventory
    const rootPwd = rActive.ephemeralCredentials?.system?.root?.password ?? '';
    expect(rootPwd).not.toBe('');
    expect(JSON.stringify(globalInv)).not.toContain(rootPwd);

    const localInv = scanLocalInventory({
      localDir: ws,
      stateDir,
      indexFile: resolveGlobalIndexPath(stateDir),
      locale: 'en',
    });
    const byName = new Map(localInv.instances.map((i) => [i.manifestFile, i]));
    expect(byName.has('deploy.schema.json')).toBe(false);
    expect(byName.has('mongodb-2c2g.example.json')).toBe(false);
    expect(byName.has('mongodb-linked.json')).toBe(false);
    expect(byName.get('mongodb-shared.json')?.status).toBe('active');
    expect(byName.get('mongodb-draft.json')?.status).toBe('manifest-only');
    expect(byName.get('mongodb-corrupt.json')?.status).toBe('invalid');
    expect(byName.get('mongodb-corrupt.json')?.error).toBeTruthy();

    const hintZh = formatExistingGlobalHint(stateDir, 'zh');
    expect(hintZh).toContain('mongodb-shared.json');
    expect(hintZh).toContain('codd ls');
    const hintEn = formatExistingGlobalHint(stateDir, 'en');
    expect(hintEn).toContain('mongodb-shared.json');
    expect(CJK_RE.test(hintEn ?? '')).toBe(false);
  });
});

describe('codd list / ls CLI E2E', () => {
  test('supports list/ls in global & --local scopes, --json, zero-CJK --lang en, and conflict errors', () => {
    const stateHome = makeTmp('codd-ls-state-');
    const projDir = makeTmp('codd-ls-proj-');
    const otherCwd = makeTmp('codd-ls-cwd-');
    const env = {
      ...process.env,
      CODD_STATE_HOME: stateHome,
      NO_COLOR: '1',
      TERM: 'dumb',
    };

    const mPath = join(projDir, 'mongodb-shared.json');
    writeFileSync(
      mPath,
      JSON.stringify({
        mode: 'single',
        name: 'shared',
        port: 17517,
        apps: [{ db: 'insight', user: 'insight' }],
        nodes: [
          {
            os: 'macos',
            bindIp: '127.0.0.1',
            sshTarget: 'woz',
            backupDir: '/Users/alice/srv/backups',
          },
        ],
      }),
      'utf8',
    );
    const gen = spawnSync('bun', [CLI_ENTRY, mPath, '--json'], {
      cwd: projDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(gen.status, gen.stderr).toBe(0);
    const genPayload = JSON.parse(gen.stdout) as {
      ephemeralCredentials?: { system?: { root?: { password?: string } } };
    };
    const rootPwd = genPayload.ephemeralCredentials?.system?.root?.password;
    expect(rootPwd).toBeTruthy();

    // From an unrelated cwd, `codd ls --json` finds the registered instance globally without secrets
    const lsJson = spawnSync('bun', [CLI_ENTRY, 'ls', '--json'], {
      cwd: otherCwd,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(lsJson.status, lsJson.stderr).toBe(0);
    const payload = JSON.parse(lsJson.stdout) as WorkspaceInventory & {
      ok: boolean;
    };
    expect(payload.ok).toBe(true);
    expect(payload.scope).toBe('global');
    expect(payload.instances).toHaveLength(1);
    expect(payload.instances[0]!.manifestFile).toBe('mongodb-shared.json');
    expect(payload.instances[0]!.status).toBe('active');
    expect(lsJson.stdout).not.toContain(rootPwd!);

    const enRes = spawnSync('bun', [CLI_ENTRY, 'list', '--lang', 'en'], {
      cwd: otherCwd,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(enRes.status, enRes.stderr).toBe(0);
    expect(enRes.stdout).toContain('mongodb-shared.json');
    expect(CJK_RE.test(enRes.stdout)).toBe(false);

    const localEmpty = spawnSync(
      'bun',
      [CLI_ENTRY, 'list', '--local', '--json'],
      {
        cwd: otherCwd,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 20_000,
      },
    );
    expect(localEmpty.status, localEmpty.stderr).toBe(0);
    const localPayload = JSON.parse(localEmpty.stdout) as WorkspaceInventory & {
      ok: boolean;
    };
    expect(localPayload.scope).toBe('local');
    expect(localPayload.instances).toEqual([]);
    expect(existsSync(join(projDir, '.codd-state'))).toBe(false);

    const conflict = spawnSync(
      'bun',
      [CLI_ENTRY, 'list', '--dry-run', '--json'],
      {
        cwd: otherCwd,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 20_000,
      },
    );
    expect(conflict.status).toBe(1);
    expect(JSON.parse(conflict.stderr).error.code).toBe('INVALID_ARGUMENT');
  }, 100_000);
});

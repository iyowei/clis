import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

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
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const buildIsolatedEnv = (
  home: string,
): Record<string, string | undefined> => ({
  ...process.env,
  HOME: home,
  USERPROFILE: home,
  APPDATA: join(home, 'AppData', 'Roaming'),
  LOCALAPPDATA: join(home, 'AppData', 'Local'),
  XDG_CONFIG_HOME: join(home, '.config'),
  XDG_DATA_HOME: join(home, '.local', 'share'),
  XDG_STATE_HOME: join(home, '.local', 'state'),
  REDD_HOME: '',
  REDD_STATE_HOME: '',
  NO_COLOR: '1',
  TERM: 'dumb',
  LC_ALL: 'C',
  CI_SKIP_UPDATE_CHECK: '1',
});

const sampleManifest = (
  name: string,
  port: number,
  sshTarget?: string,
): Record<string, unknown> => ({
  mode: 'single',
  name,
  port,
  persistence: 'memory-only',
  apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
  nodes: [
    {
      os: 'linux',
      bindIp: '127.0.0.1',
      backupDir: '/var/backups/redd',
      ...(sshTarget ? { sshTarget } : {}),
    },
  ],
});

describe('§5.4 Zero-arg manifest smart detection & wizard 4-tier conflict naming', () => {
  test('zero-arg priority: redis.json > single redis-*.json > multiple AMBIGUOUS_MANIFEST > empty CONFIG_ERROR', () => {
    const home = makeTmp('redd-za-home-');
    const env = buildIsolatedEnv(home);

    // 1. Empty directory in non-TTY -> CONFIG_ERROR
    const emptyDir = makeTmp('redd-za-empty-');
    const emptyRes = spawnSync('bun', [CLI_ENTRY, '--json', '--lang', 'en'], {
      cwd: emptyDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(emptyRes.status).toBe(1);
    expect(JSON.parse(emptyRes.stderr).error.code).toBe('CONFIG_ERROR');

    // 2. Single redis-*.json (plus ignored .example.json & .lock.json) -> auto-selected
    const singleDir = makeTmp('redd-za-single-');
    writeFileSync(
      join(singleDir, 'redis-1c2g.example.json'),
      JSON.stringify(sampleManifest('example', 16479)),
    );
    writeFileSync(
      join(singleDir, 'redis-cache.json'),
      JSON.stringify(sampleManifest('cache', 16480)),
    );
    const singleRes = spawnSync(
      'bun',
      [CLI_ENTRY, '--dry-run', '--json', '--lang', 'en'],
      {
        cwd: singleDir,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(singleRes.status, singleRes.stderr).toBe(0);
    expect(JSON.parse(singleRes.stdout).name).toBe('cache');

    // 3. Exact redis.json wins over sibling redis-*.json
    writeFileSync(
      join(singleDir, 'redis.json'),
      JSON.stringify(sampleManifest('primary', 16481)),
    );
    const exactRes = spawnSync(
      'bun',
      [CLI_ENTRY, '--dry-run', '--json', '--lang', 'en'],
      {
        cwd: singleDir,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 25_000,
      },
    );
    expect(exactRes.status, exactRes.stderr).toBe(0);
    expect(JSON.parse(exactRes.stdout).name).toBe('primary');

    // 4. Multiple redis-*.json without redis.json -> AMBIGUOUS_MANIFEST in non-TTY / --json
    const multiDir = makeTmp('redd-za-multi-');
    writeFileSync(
      join(multiDir, 'redis-cache.json'),
      JSON.stringify(sampleManifest('cache', 16482)),
    );
    writeFileSync(
      join(multiDir, 'redis-session.json'),
      JSON.stringify(sampleManifest('session', 16483)),
    );
    const multiRes = spawnSync('bun', [CLI_ENTRY, '--json', '--lang', 'en'], {
      cwd: multiDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(multiRes.status).toBe(1);
    const errPayload = JSON.parse(multiRes.stderr) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(errPayload.ok).toBe(false);
    expect(errPayload.error.code).toBe('AMBIGUOUS_MANIFEST');
    expect(errPayload.error.message).toContain('redis-cache.json');
    expect(errPayload.error.message).toContain('redis-session.json');
  }, 60_000);

  test('wizard E2E: when redis-shared.json exists, offers 4-tier conflict suggestion (host diff -> redis-shared-10-0-0-55.json)', () => {
    const home = makeTmp('redd-conf-home-');
    const dir = makeTmp('redd-conf-dir-');
    const env = buildIsolatedEnv(home);

    writeFileSync(
      join(dir, 'redis-shared.json'),
      JSON.stringify(sampleManifest('shared', 16479, 'ops@10.0.0.10')),
    );

    const wizInput = [
      '1', // single
      'shared', // same name -> triggers redis-shared.json conflict
      '16485', // port
      '1', // 1c2g
      '1', // cache
      '1', // memory-only
      '', // default apps
      '1', // linux
      '', // 127.0.0.1
      'ops@10.0.0.55', // distinct SSH host -> Tier 1 suggestion redis-shared-10-0-0-55.json
      '', // default backupDir (inferred from ops@10.0.0.55)
      'y', // save manifest
      '', // accept default redis-shared.json -> hits conflict prompt
      '2', // create new independent instance (suggested)
      '', // accept suggested redis-shared-10-0-0-55.json
    ].join('\n');

    const res = spawnSync('bun', [CLI_ENTRY, 'wizard', '--lang', 'en'], {
      cwd: dir,
      env,
      input: `${wizInput}\n`,
      encoding: 'utf8',
      timeout: 30_000,
    });
    expect(res.status, res.stderr).toBe(0);
    expect(existsSync(join(dir, 'redis-shared-10-0-0-55.json'))).toBe(true);
    expect(existsSync(join(dir, 'redis-shared-10-0-0-55.lock.json'))).toBe(
      true,
    );
    // Original manifest untouched
    expect(readFileSync(join(dir, 'redis-shared.json'), 'utf8')).toContain(
      'ops@10.0.0.10',
    );
  }, 45_000);
});

describe('§5.4 redd ls --local co-located tool isolation', () => {
  test('co-located mongodb manifest & codd lock are ignored by redd ls --local (never marked invalid)', () => {
    const home = makeTmp('redd-coloc-home-');
    const dir = makeTmp('redd-coloc-');
    const env = {
      ...buildIsolatedEnv(home),
      REDD_STATE_HOME: join(dir, 'state', 'redd'),
    };

    const redisPath = join(dir, 'redis-shared.json');
    writeFileSync(
      redisPath,
      JSON.stringify(sampleManifest('shared', 16591), null, 2),
      'utf8',
    );
    const gen = spawnSync('bun', [CLI_ENTRY, redisPath, '--lang', 'en'], {
      cwd: dir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 30_000,
    });
    expect(gen.status, gen.stderr).toBe(0);

    // Co-locate a MongoDB manifest + codd lock in the same directory
    writeFileSync(
      join(dir, 'mongodb-shared.json'),
      JSON.stringify(
        {
          mode: 'single',
          name: 'shared',
          apps: [{ db: 'orders', user: 'ordersu' }],
          nodes: [
            { os: 'linux', bindIp: '127.0.0.1', backupDir: '/var/backups' },
          ],
        },
        null,
        2,
      ),
      'utf8',
    );
    writeFileSync(
      join(dir, 'mongodb-shared.lock.json'),
      JSON.stringify(
        {
          schemaVersion: 2,
          tool: 'codd',
          mode: 'single',
          name: 'shared',
          stackPrefix: 'mongo',
          fingerprint: 'abcdef123456',
          targets: [],
          rootUsername: 'root',
          backupUsername: 'backup',
          primaryAppDb: 'orders',
          provisionedApps: [{ db: 'orders', user: 'ordersu' }],
          updatedAt: '2026-12-08T00:00:00.000Z',
        },
        null,
        2,
      ),
      'utf8',
    );

    const ls = spawnSync(
      'bun',
      [CLI_ENTRY, 'ls', '--local', '--json', '--lang', 'en'],
      {
        cwd: dir,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 30_000,
      },
    );
    expect(ls.status, ls.stderr).toBe(0);
    const payload = JSON.parse(ls.stdout) as {
      ok: boolean;
      instances: Array<{ manifestFile?: string; status: string }>;
    };
    expect(payload.ok).toBe(true);
    expect(payload.instances).toHaveLength(1);
    expect(payload.instances[0]!.manifestFile).toBe('redis-shared.json');
    expect(payload.instances[0]!.status).toBe('active');
  }, 45_000);
});

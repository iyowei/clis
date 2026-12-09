import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';

import { upsertGlobalIndexEntry } from '@iyowei/db-state';

import { type DeployManifest, generateBundle } from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-v2-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const collectAllText = (dir: string): string => {
  const chunks: string[] = [];
  const walk = (cur: string): void => {
    for (const entry of readdirSync(cur, { withFileTypes: true })) {
      const abs = join(cur, entry.name);
      if (entry.isDirectory()) walk(abs);
      else if (entry.isFile()) chunks.push(readFileSync(abs, 'utf8'));
    }
  };
  walk(dir);
  return chunks.join('\n');
};

const baseManifest = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'single',
  name: 'shared',
  hardware: { cpuCores: 2, memoryGb: 4, diskGb: 40, workload: 'balanced' },
  persistence: 'aof',
  port: 16479,
  apps: [{ name: 'orders', user: 'orderapp', keyPrefix: 'orders:' }],
  nodes: [
    {
      os: 'linux',
      bindIp: '127.0.0.1',
      backupDir: '/var/backups/redd',
      sshTarget: 'ops@10.0.0.21',
    },
  ],
  ...overrides,
});

describe('§5.1 Zero-plaintext red-line & 4-scenario ephemeralCredentials matrix', () => {
  test('companion lock, global index, and secondary dist/ contain zero password literals across all 4 scenarios', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const manifestPath = join(work, 'redis-shared.json');
    const m1 = baseManifest();
    writeFileSync(manifestPath, `${JSON.stringify(m1, null, 2)}\n`);

    // Scenario 1: Initial creation
    const r1 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(r1.ephemeralCredentials?.reason).toBe('initial');
    expect(r1.ephemeralCredentials?.cleanupHint).toBeTruthy();
    const s1 = r1.ephemeralCredentials!.system!;
    expect(Object.keys(s1).sort()).toEqual(['admin', 'backup', 'probe']);
    const initialSecrets = [
      s1.admin!.password,
      s1.backup!.password,
      s1.probe!.password,
      r1.ephemeralCredentials!.apps![0]!.password,
    ];
    expect(existsSync(join(r1.bundleDirs[0]!, '.env.secrets'))).toBe(true);
    expect(existsSync(join(r1.bundleDirs[0]!, 'users.acl.tmpl'))).toBe(true);
    expect(existsSync(join(r1.bundleDirs[0]!, 'users.acl'))).toBe(false);

    // Lock file and global index MUST NEVER contain any secret literal or secret key
    const lockRaw = readFileSync(r1.lockFile, 'utf8');
    const indexRaw = readFileSync(r1.globalIndexFile, 'utf8');
    for (const secret of initialSecrets) {
      expect(lockRaw).not.toContain(secret);
      expect(indexRaw).not.toContain(secret);
    }
    expect(lockRaw).not.toMatch(/Password|password|secret/i);

    // Scenario 2: Secondary non-sensitive update after post-deploy dist/ cleanup (e.g. hardware scaling)
    rmSync(join(work, 'dist'), { recursive: true, force: true });
    const m2 = baseManifest({
      hardware: { cpuCores: 4, memoryGb: 8, diskGb: 100, workload: 'balanced' },
    });
    writeFileSync(manifestPath, `${JSON.stringify(m2, null, 2)}\n`);
    const r2 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(r2.fingerprint).toBe(r1.fingerprint);
    expect(r2.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(r2.bundleDirs[0]!, '.env.secrets'))).toBe(false);
    if (process.platform === 'win32') {
      expect(r2.nextSteps[0]).toContain('scp -r');
    } else {
      expect(r2.nextSteps[0]).toContain("--exclude='.env.secrets'");
    }
    const dist2Text = collectAllText(r2.bundleDirs[0]!);
    for (const secret of initialSecrets) {
      expect(dist2Text).not.toContain(secret);
    }

    // Scenario 3: Incremental app addition
    const m3 = baseManifest({
      apps: [
        { name: 'orders', user: 'orderapp', keyPrefix: 'orders:' },
        {
          name: 'analytics',
          user: 'analyticsro',
          keyPrefix: 'orders:',
          readOnly: true,
        },
      ],
    });
    writeFileSync(manifestPath, `${JSON.stringify(m3, null, 2)}\n`);
    const r3 = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(r3.fingerprint).toBe(r1.fingerprint);
    expect(r3.ephemeralCredentials?.reason).toBe('incremental');
    expect(r3.ephemeralCredentials?.system).toBeUndefined();
    expect(r3.ephemeralCredentials?.apps?.map((a) => a.id)).toEqual([
      'analytics',
    ]);
    expect(r3.ephemeralCredentials?.apps?.[0]?.readOnly).toBe(true);
    expect(r3.ephemeralCredentials?.apps?.[0]?.keyPrefix).toBe('orders:');
    expect(existsSync(join(r3.bundleDirs[0]!, '.env.secrets'))).toBe(false);
    const acl3 = readFileSync(
      join(r3.bundleDirs[0]!, 'users.acl.tmpl'),
      'utf8',
    );
    expect(acl3).toContain(
      'user analyticsro on >__REDD_SECRET_APP_analytics__',
    );
    expect(acl3).not.toContain(r3.ephemeralCredentials!.apps![0]!.password);
    expect(r3.nextSteps.join('\n')).toContain(
      'make add-app && make acl-reload',
    );

    // Scenario 4a: --rotate (apps) MUST NEVER touch admin/repl/sentinel and omits .env.secrets
    const r4a = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      rotate: 'apps',
      locale: 'en',
    });
    expect(r4a.fingerprint).toBe(r1.fingerprint);
    expect(r4a.ephemeralCredentials?.reason).toBe('rotate');
    expect(r4a.ephemeralCredentials?.system?.admin).toBeUndefined();
    expect(r4a.ephemeralCredentials?.system?.repl).toBeUndefined();
    expect(r4a.ephemeralCredentials?.system?.sentinel).toBeUndefined();
    expect(Object.keys(r4a.ephemeralCredentials!.system!).sort()).toEqual([
      'backup',
      'probe',
    ]);
    expect(r4a.ephemeralCredentials?.apps?.map((a) => a.id)).toEqual([
      'orders',
      'analytics',
    ]);
    expect(existsSync(join(r4a.bundleDirs[0]!, '.env.secrets'))).toBe(false);

    // Scenario 4b: --rotate-all rotates all + emits warning + still omits .env.secrets
    const r4b = generateBundle({
      workDir: work,
      manifestPath,
      globalStateDir: gState,
      rotate: 'all',
      locale: 'en',
    });
    expect(r4b.ephemeralCredentials?.reason).toBe('rotate-all');
    expect(Object.keys(r4b.ephemeralCredentials!.system!).sort()).toEqual([
      'admin',
      'backup',
      'probe',
    ]);
    expect(r4b.warnings.some((w) => w.includes('--rotate-all'))).toBe(true);
    expect(existsSync(join(r4b.bundleDirs[0]!, '.env.secrets'))).toBe(false);
  });
});

describe('§5.1 Sentinel rotation iron rule & manifest plaintext warnings', () => {
  test('sentinel --rotate NEVER touches admin/repl/sentinel while --rotate-all rotates all 5 system accounts', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const sentinelManifest: DeployManifest = {
      mode: 'sentinel',
      name: 'ha-core',
      port: 17479,
      sentinelPort: 27479,
      apps: [{ name: 'api', user: 'apiuser' }],
      nodes: [
        { os: 'linux', bindIp: '10.0.1.11', backupDir: '/var/backups/redd' },
        { os: 'linux', bindIp: '10.0.1.12', backupDir: '/var/backups/redd' },
        { os: 'linux', bindIp: '10.0.1.13', backupDir: '/var/backups/redd' },
      ],
    };
    const r1 = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: sentinelManifest,
      locale: 'en',
    });
    expect(Object.keys(r1.ephemeralCredentials!.system!).sort()).toEqual([
      'admin',
      'backup',
      'probe',
      'repl',
      'sentinel',
    ]);

    const rRot = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: sentinelManifest,
      rotate: 'apps',
      locale: 'en',
    });
    expect(Object.keys(rRot.ephemeralCredentials!.system!).sort()).toEqual([
      'backup',
      'probe',
    ]);

    const rRotAll = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: sentinelManifest,
      rotate: 'all',
      locale: 'en',
    });
    expect(Object.keys(rRotAll.ephemeralCredentials!.system!).sort()).toEqual([
      'admin',
      'backup',
      'probe',
      'repl',
      'sentinel',
    ]);
    if (process.platform !== 'win32') {
      expect(statSync(r1.lockFile).mode % 0o1000).toBe(0o644);
    }
  });

  test('warns on manifest plaintext passwords and ACL rule/removal diffs', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const m1 = baseManifest({
      auth: { adminPassword: 'ExplicitAdminPassword123' },
      apps: [
        {
          name: 'a1',
          user: 'u1',
          keyPrefix: 'a1:',
          password: 'App1Password123',
        },
        { name: 'a2', user: 'u2', keyPrefix: 'a2:' },
      ],
    });
    const r1 = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: m1,
      locale: 'en',
    });
    expect(r1.warnings.some((w) => w.includes('auth.adminPassword'))).toBe(
      true,
    );
    expect(r1.warnings.some((w) => w.includes('apps[0].password'))).toBe(true);

    // Modify ACL prefix on a1 and remove a2
    const m2 = baseManifest({
      apps: [{ name: 'a1', user: 'u1', keyPrefix: 'v2:', readOnly: true }],
    });
    const r2 = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: m2,
      locale: 'en',
    });
    expect(r2.warnings.some((w) => w.includes('a2'))).toBe(true);
    expect(r2.warnings.some((w) => w.includes('acl-reload'))).toBe(true);
  });
});

describe('§5.2 Multi-instance isolation, prefix dedupe & cross-tool port conflicts', () => {
  test('dedupes stackPrefix when name starts with redis- and isolates sibling manifests in same directory', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const p1 = join(work, 'redis-cache.json');
    const p2 = join(work, 'redis-session.json');
    writeFileSync(
      p1,
      JSON.stringify(baseManifest({ name: 'redis-cache', port: 16479 })),
    );
    writeFileSync(
      p2,
      JSON.stringify(baseManifest({ name: 'session', port: 16480 })),
    );

    const r1 = generateBundle({
      workDir: work,
      manifestPath: p1,
      globalStateDir: gState,
      locale: 'en',
    });
    const r2 = generateBundle({
      workDir: work,
      manifestPath: p2,
      globalStateDir: gState,
      locale: 'en',
    });

    expect(r1.bundleDirs[0]).toContain(`redis-cache-${r1.fingerprint}`);
    expect(r1.bundleDirs[0]).not.toContain('redis-redis-cache');
    expect(r1.lockFile).toBe(join(work, 'redis-cache.lock.json'));
    expect(r2.lockFile).toBe(join(work, 'redis-session.lock.json'));
    expect(r1.fingerprint).not.toBe(r2.fingerprint);
  });

  test('detects cross-tool (redd <-> codd) port conflict including sentinelPort collision', () => {
    const work = makeTmp();
    const reddState = join(work, 'state-redd');
    const coddState = join(work, 'state-codd');
    const fakeCoddLock = join(work, 'mongodb-shared.lock.json');
    writeFileSync(fakeCoddLock, '{}\n');

    upsertGlobalIndexEntry(
      join(coddState, 'index.json'),
      'codd',
      {
        fingerprint: 'coddfp123456',
        tool: 'codd',
        name: 'shared',
        mode: 'single',
        storage: 'local-lock',
        manifestPath: join(work, 'mongodb-shared.json'),
        lockPath: fakeCoddLock,
        endpoints: [
          {
            hostKey: 'host:10.0.2.11',
            host: '10.0.2.11',
            port: 27117,
            kind: 'data',
          },
        ],
        updatedAt: '2026-12-08T00:00:00.000Z',
      },
      'en',
    );

    // Redd sentinel uses sentinelPort=27117 on same host 10.0.2.11
    const res = generateBundle({
      workDir: work,
      globalStateDir: reddState,
      peerStateDir: coddState,
      manifest: {
        mode: 'sentinel',
        name: 'ha-conflict',
        port: 16479,
        sentinelPort: 27117,
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [
          { os: 'linux', bindIp: '10.0.2.11', backupDir: '/var/backups/redd' },
          { os: 'linux', bindIp: '10.0.2.12', backupDir: '/var/backups/redd' },
          { os: 'linux', bindIp: '10.0.2.13', backupDir: '/var/backups/redd' },
        ],
      },
      locale: 'en',
    });

    expect(
      res.warnings.some(
        (w) =>
          w.includes('27117') && w.includes('codd') && w.includes('shared'),
      ),
    ).toBe(true);
  });

  test('--global-only lock filename matches fingerprint; backupDir/stackDir edits apply; rotate-all guides restart and app removal includes acl-reload', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const outDir = join(work, 'dist');

    // 1. --global-only filename === <fingerprint>.lock.json
    const rGlobal = generateBundle({
      workDir: work,
      outDir,
      globalStateDir: gState,
      globalOnly: true,
      manifest: baseManifest({ name: 'gonly', port: 16491 }),
      locale: 'en',
    });
    expect(basename(rGlobal.lockFile)).toBe(`${rGlobal.fingerprint}.lock.json`);
    const gLock = JSON.parse(readFileSync(rGlobal.lockFile, 'utf8')) as {
      fingerprint: string;
    };
    expect(gLock.fingerprint).toBe(rGlobal.fingerprint);

    // 2. Explicit backupDir/stackDir change honored + rotate-all guides restart + removal guides acl-reload
    const mPath = join(work, 'redis-ops.json');
    const m1 = baseManifest({
      name: 'ops',
      port: 16492,
      apps: [
        { name: 'api', user: 'apiuser', keyPrefix: 'api:' },
        { name: 'legacy', user: 'leguser', keyPrefix: 'leg:' },
      ],
      nodes: [
        {
          os: 'linux',
          bindIp: '127.0.0.1',
          backupDir: '/var/backups/old',
          stackDir: '/opt/stacks/old',
        },
      ],
    });
    writeFileSync(mPath, JSON.stringify(m1));
    const r1 = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });

    // Remove legacy app & move backupDir/stackDir
    const m2: DeployManifest = {
      ...m1,
      apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
      nodes: [
        {
          os: 'linux',
          bindIp: '127.0.0.1',
          backupDir: '/mnt/nvme/backups',
          stackDir: '/srv/stacks-v2',
        },
      ],
    };
    writeFileSync(mPath, JSON.stringify(m2));
    const r2 = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(r2.fingerprint).toBe(r1.fingerprint);
    expect(r2.backupDirs[0]).toBe(
      `/mnt/nvme/backups/redis-ops-${r1.fingerprint}`,
    );
    expect(r2.nextSteps.join('\n')).toContain(
      `/srv/stacks-v2/redis-ops-${r1.fingerprint}`,
    );
    expect(r2.nextSteps.join('\n')).toContain('acl-reload');

    // --rotate-all must guide make restart (not acl-reload which fails with WRONGPASS after admin rotation)
    const rRotAll = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      rotate: 'all',
      locale: 'en',
    });
    expect(rRotAll.nextSteps.join('\n')).toContain('make restart');
    expect(rRotAll.nextSteps.join('\n')).not.toContain('make acl-reload');
  });
});

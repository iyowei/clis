import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  ConfigError,
  type DeployManifest,
  SizingError,
  computeSizing,
  digitalRoot,
  generateBundle,
  recommendSafePort,
  validateManifest,
} from './index.ts';

const tmpDirs: string[] = [];
const makeWorkDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-test-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const baseSingleManifest = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'single',
  name: 'cache',
  hardware: { cpuCores: 1, memoryGb: 2, diskGb: 20, workload: 'cache' },
  persistence: 'memory-only',
  port: 6479,
  apps: [{ name: 'app', user: 'appuser', keyPrefix: 'app:' }],
  nodes: [{ os: 'linux', bindIp: '127.0.0.1', backupDir: '/var/backups/redd' }],
  ...overrides,
});

const baseSentinelManifest = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'sentinel',
  name: 'ha-cache',
  hardware: { cpuCores: 4, memoryGb: 8, diskGb: 100, workload: 'balanced' },
  persistence: 'aof',
  port: 6479,
  sentinelPort: 26479,
  masterName: 'prodmaster',
  apps: [
    { name: 'orders', user: 'orderapp', keyPrefix: 'orders:' },
    { name: 'reader', user: 'reportapp', keyPrefix: 'orders:', readOnly: true },
  ],
  nodes: [
    {
      name: 'node1',
      os: 'linux',
      bindIp: '10.0.0.11',
      host: '10.0.0.11',
      backupDir: '/var/backups/redd',
      sshTarget: 'ops@10.0.0.11',
    },
    {
      name: 'node2',
      os: 'linux',
      bindIp: '10.0.0.12',
      host: '10.0.0.12',
      backupDir: '/var/backups/redd',
      sshTarget: 'ops@10.0.0.12',
    },
    {
      name: 'node3',
      os: 'linux',
      bindIp: '10.0.0.13',
      host: '10.0.0.13',
      backupDir: '/var/backups/redd',
      sshTarget: 'ops@10.0.0.13',
    },
  ],
  ...overrides,
});

describe('computeSizing & formulas', () => {
  test('derives aligned 1C/2G cache sizing and disables single-core jitter features', () => {
    const s = computeSizing(
      { cpuCores: 1, memoryGb: 2, diskGb: 20, workload: 'cache' },
      { persistence: 'memory-only', locale: 'en' },
    );
    expect(s.cpuLimit).toBe(0.9);
    expect(s.memoryLimitPodman).toBe('2g');
    expect(s.memoryReservationPodman).toBe('1g');
    expect(s.maxmemoryRatio).toBe(0.75);
    expect(s.maxmemoryMb).toBe(1536);
    expect(s.maxmemoryBytes).toBe(1536 * 1024 * 1024);
    expect(s.maxmemoryPolicy).toBe('allkeys-lru');
    expect(s.ioThreads).toBe(1);
    expect(s.ioThreadsDoReads).toBe(false);
    expect(s.activedefrag).toBe(false);
    expect(s.lazyfree).toBe(false);
    expect(s.jemallocBgThread).toBe(false);
    expect(s.kernel.vmSomaxconn).toBeGreaterThanOrEqual(s.tcpBacklog * 2);
    expect(s.kernel.vmFileMax).toBeGreaterThanOrEqual(s.nofileUlimit * 4);
    expect(s.nofileUlimit).toBeGreaterThanOrEqual(s.maxclients + 1024);
    expect(s.kernel.pveNfConntrackMax).toBe(s.kernel.vmNfConntrackMax * 8);
    expect(s.steps).toHaveLength(6);
  });

  test('reserves COW headroom for persistence and enforces io-threads core reservation on >=4C', () => {
    const sAof = computeSizing(
      { cpuCores: 4, memoryGb: 8, diskGb: 100, workload: 'write-heavy' },
      { persistence: 'aof', locale: 'zh' },
    );
    expect(sAof.maxmemoryRatio).toBe(0.6);
    expect(sAof.maxmemoryPolicy).toBe('noeviction');
    expect(sAof.ioThreads).toBe(3);
    expect(sAof.ioThreadsDoReads).toBe(true);
    expect(sAof.activedefrag).toBe(true);
    expect(sAof.lazyfree).toBe(true);
    expect(sAof.jemallocBgThread).toBe(true);
    expect(sAof.slowlogLogSlowerThanUs).toBe(5000);
    expect(sAof.hz).toBe(20);
    expect(sAof.clientOutputBufferReplicaHardMb).toBeGreaterThanOrEqual(
      sAof.replBacklogSizeMb * 2,
    );

    const sBig = computeSizing(
      { cpuCores: 16, memoryGb: 32, diskGb: 500, workload: 'read-heavy' },
      { persistence: 'hybrid' },
    );
    expect(sBig.ioThreads).toBe(8);
    expect(sBig.maxmemoryRatio).toBe(0.7);
  });

  test('warns when expectedAppConnections exceeds safe RAM ceiling or memory is low', () => {
    const s = computeSizing(
      {
        cpuCores: 1,
        memoryGb: 1,
        diskGb: 10,
        workload: 'balanced',
        expectedAppConnections: 50000,
      },
      { persistence: 'rdb', locale: 'en' },
    );
    expect(s.maxclients).toBe(2500);
    expect(s.warnings.length).toBe(2);
    expect(s.warnings.every((w) => !/[\u4e00-\u9fff]/.test(w))).toBe(true);
  });

  test('throws SizingError on out-of-range hardware values', () => {
    expect(() =>
      computeSizing({ cpuCores: 0, memoryGb: 2, diskGb: 20 }),
    ).toThrow(SizingError);
    expect(() =>
      computeSizing({ cpuCores: 2, memoryGb: 2048, diskGb: 20 }),
    ).toThrow(SizingError);
    expect(() =>
      computeSizing({ cpuCores: 2, memoryGb: 2, diskGb: 1 }),
    ).toThrow(SizingError);
  });

  test('recommendSafePort returns 5-digit port in 10002-29997 with digital root in {3,6,9}', () => {
    for (const seed of [0, 0.25, 0.5, 0.75, 0.9999]) {
      const p = recommendSafePort(() => seed);
      expect(p).toBeGreaterThanOrEqual(10002);
      expect(p).toBeLessThanOrEqual(29997);
      expect([3, 6, 9]).toContain(digitalRoot(p));
      expect([16379, 26379, 27017]).not.toContain(p);
    }
    expect(() => digitalRoot(0, 'en')).toThrow(RangeError);
  });
});

describe('validateManifest', () => {
  test('rejects forbidden fingerprint/overrides/reserved ACL users/conflicting ports', () => {
    const badManifests: DeployManifest[] = [
      {
        ...baseSingleManifest(),
        fingerprint: 'abc123',
      } as unknown as DeployManifest,
      { ...baseSingleManifest(), overrides: {} } as unknown as DeployManifest,
      baseSingleManifest({ apps: [{ name: 'admin', user: 'appuser' }] }),
      baseSingleManifest({ apps: [{ name: 'app', user: 'default' }] }),
      baseSentinelManifest({ port: 6479, sentinelPort: 6479 }),
      baseSingleManifest({
        networkMode: 'host',
        nodes: [{ os: 'macos', backupDir: '/Users/ops/backups' }],
      }),
    ];
    for (const m of badManifests) {
      expect(() => validateManifest(m, 'en')).toThrow(ConfigError);
    }
  });

  test('emits clean warnings for default ports and policy mismatches', () => {
    const warnings = validateManifest(
      baseSingleManifest({
        port: 6379,
        persistence: 'memory-only',
        maxmemoryPolicy: 'noeviction',
      }),
      'en',
    );
    expect(warnings.length).toBe(2);
    expect(warnings.every((w) => !/[\u4e00-\u9fff]/.test(w))).toBe(true);
  });
});

describe('generateBundle end-to-end across all 4 topologies', () => {
  test('generates single Podman bundle with zero-plaintext users.acl.tmpl, split .env/.env.secrets, valid bash scripts, and idempotent companion lock', () => {
    const workDir = makeWorkDir();
    const gState = join(workDir, '.xdg-state');
    const first = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: baseSingleManifest({ persistence: 'hybrid' }),
      locale: 'en',
    });
    expect(first.bundleDirs).toHaveLength(1);
    expect(first.ephemeralCredentials?.reason).toBe('initial');
    const bundle = first.bundleDirs[0]!;
    for (const f of [
      'podman-compose.yml',
      'redis.conf',
      'users.acl.tmpl',
      '.env',
      '.env.secrets',
      'Makefile',
      'tune-linux-host.sh',
      'backup.sh',
      'restore.sh',
      'bench.sh',
    ]) {
      expect(existsSync(join(bundle, f))).toBe(true);
    }
    expect(existsSync(join(bundle, 'users.acl'))).toBe(false);

    const aclTmpl = readFileSync(join(bundle, 'users.acl.tmpl'), 'utf8');
    expect(aclTmpl).toContain('user default off');
    expect(aclTmpl).toContain('user probe on >__REDD_SECRET_PROBE__');
    expect(aclTmpl).toContain('-@all +ping');
    expect(aclTmpl).toContain('user appuser on >__REDD_SECRET_APP_app__');
    expect(aclTmpl).toContain('resetkeys ~app:*');
    expect(aclTmpl).toContain('-@dangerous -@admin');

    const env = readFileSync(join(bundle, '.env'), 'utf8');
    expect(env).toContain('REDIS_IMAGE_TAG=8.12.1');
    expect(env).not.toContain('PASSWORD');

    const secrets = readFileSync(join(bundle, '.env.secrets'), 'utf8');
    const adminPass = first.ephemeralCredentials!.system!.admin!.password;
    const appPass = first.ephemeralCredentials!.apps![0]!.password;
    expect(secrets).toContain(`REDIS_ADMIN_PASSWORD=${adminPass}`);
    expect(secrets).toContain(`REDIS_APP_PASSWORDS=app:${appPass}`);
    expect(aclTmpl).not.toContain(adminPass);
    expect(aclTmpl).not.toContain(appPass);

    const conf = readFileSync(join(bundle, 'redis.conf'), 'utf8');
    expect(conf).toContain('aclfile /run/redd/users.acl');
    expect(conf).toContain('appendonly yes');
    expect(conf).toContain('save 900 1');
    expect(conf).not.toContain('rename-command');
    expect(conf).not.toContain('{{');

    if (process.platform !== 'win32') {
      expect(statSync(join(bundle, '.env.secrets')).mode % 0o1000).toBe(0o600);
      for (const sh of [
        'tune-linux-host.sh',
        'backup.sh',
        'restore.sh',
        'bench.sh',
      ]) {
        const check = spawnSync('bash', ['-n', join(bundle, sh)], {
          encoding: 'utf8',
          timeout: 20_000,
        });
        expect(check.status).toBe(0);
      }
    }

    // After post-deploy cleanup, idempotent rerun preserves fingerprint, omits .env.secrets & ephemeralCredentials, and lock contains zero passwords
    rmSync(bundle, { recursive: true, force: true });
    const second = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: baseSingleManifest({ persistence: 'hybrid' }),
      locale: 'en',
    });
    expect(second.fingerprint).toBe(first.fingerprint);
    expect(second.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(second.bundleDirs[0]!, '.env.secrets'))).toBe(false);
    const lockRaw = readFileSync(first.lockFile, 'utf8');
    expect(lockRaw).toContain(first.fingerprint);
    expect(lockRaw).not.toContain(adminPass);
    expect(lockRaw).not.toContain(appPass);

    // --rotate rotates app/backup/probe while NEVER touching admin & preserving fingerprint
    const rotated = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: baseSingleManifest({ persistence: 'hybrid' }),
      rotate: 'apps',
    });
    expect(rotated.fingerprint).toBe(first.fingerprint);
    expect(rotated.ephemeralCredentials?.reason).toBe('rotate');
    expect(rotated.ephemeralCredentials?.system?.admin).toBeUndefined();
    expect(rotated.ephemeralCredentials?.system?.backup?.password).toBeTruthy();
    expect(rotated.ephemeralCredentials?.system?.probe?.password).toBeTruthy();
    expect(rotated.ephemeralCredentials?.apps?.[0]?.password).not.toBe(appPass);
    expect(existsSync(join(rotated.bundleDirs[0]!, '.env.secrets'))).toBe(
      false,
    );

    // --new-fingerprint mints a new fingerprint and emits fresh .env.secrets
    const fresh = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: baseSingleManifest({ persistence: 'hybrid' }),
      newFingerprint: true,
    });
    expect(fresh.fingerprint).not.toBe(first.fingerprint);
    expect(existsSync(join(fresh.bundleDirs[0]!, '.env.secrets'))).toBe(true);
  }, 30_000);

  test('generates 3-node Podman sentinel bundle with zero-plaintext redis.conf, sentinel.conf.init, users.acl.tmpl, and 0600 .env.secrets', () => {
    const workDir = makeWorkDir();
    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: baseSentinelManifest(),
      locale: 'zh',
    });
    expect(res.bundleDirs).toHaveLength(3);
    const [n1, n2, n3] = res.bundleDirs as [string, string, string];

    const c1 = readFileSync(join(n1, 'redis.conf'), 'utf8');
    const c2 = readFileSync(join(n2, 'redis.conf'), 'utf8');
    const c3 = readFileSync(join(n3, 'redis.conf'), 'utf8');
    expect(c1).toContain('masteruser repl');
    expect(c1).toContain('include /run/redd/repl-auth.conf');
    expect(c1).not.toContain('masterauth ');
    expect(c1).not.toContain('replicaof ');
    expect(c2).toContain('replicaof 10.0.0.11 6479');
    expect(c3).toContain('replicaof 10.0.0.11 6479');

    const s1 = readFileSync(join(n1, 'sentinel.conf.init'), 'utf8');
    expect(s1).toContain('sentinel monitor prodmaster 10.0.0.11 6479 2');
    expect(s1).toContain('sentinel auth-user prodmaster sentinel');
    expect(s1).not.toContain('requirepass ');
    expect(s1).not.toContain('sentinel auth-pass ');

    const compose1 = readFileSync(join(n1, 'podman-compose.yml'), 'utf8');
    expect(compose1).toContain('exec redis-sentinel /data/sentinel.conf');
    expect(compose1).toContain('- ./.env.secrets');

    const acl1 = readFileSync(join(n1, 'users.acl.tmpl'), 'utf8');
    expect(acl1).toContain('user repl on >__REDD_SECRET_REPL__');
    expect(acl1).toContain('user sentinel on >__REDD_SECRET_SENTINEL__');
    expect(acl1).toContain('user reportapp on >__REDD_SECRET_APP_reader__');
    expect(acl1).toContain('+@read');

    if (process.platform !== 'win32') {
      expect(statSync(join(n1, '.env.secrets')).mode % 0o1000).toBe(0o600);
    }
  }, 30_000);
});

describe('generateBundle K8s, macOS & dryRun', () => {
  test('generates k8s-single and k8s-sentinel Helm bundles with zero plaintext secrets in values.generated.yaml', () => {
    const workDir = makeWorkDir();
    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'k8s-sentinel',
        name: 'cluster-cache',
        hardware: {
          cpuCores: 2,
          memoryGb: 4,
          diskGb: 40,
          workload: 'balanced',
        },
        persistence: 'aof',
        apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
        k8s: {
          namespace: 'prod-redis',
          serviceType: 'ClusterIP',
          enableNetworkPolicy: true,
        },
      },
      locale: 'en',
    });
    expect(res.bundleDirs).toHaveLength(1);
    const k8sDir = res.bundleDirs[0]!;
    const values = readFileSync(join(k8sDir, 'values.generated.yaml'), 'utf8');
    const creds = res.ephemeralCredentials!;

    expect(values).toContain('tag: "8.12.1"');
    expect(values).toContain('replicaCount: 3');
    expect(values).toContain('enabled: true');
    expect(values).not.toContain(creds.system!.admin!.password);
    expect(values).not.toContain(creds.apps![0]!.password);
    expect(values).not.toContain(creds.system!.sentinel!.password);
    expect(existsSync(join(k8sDir, 'chart/Chart.yaml'))).toBe(true);
    for (const f of ['sentinel-statefulset.yaml', 'networkpolicy.yaml']) {
      expect(existsSync(join(k8sDir, 'chart/templates', f))).toBe(true);
    }

    if (process.platform !== 'win32') {
      for (const sh of ['create-secret.sh', 'deploy.sh']) {
        const opts = { encoding: 'utf8' as const, timeout: 20_000 };
        expect(spawnSync('bash', ['-n', join(k8sDir, sh)], opts).status).toBe(
          0,
        );
      }
    }
  }, 30_000);

  test('supports existingSecret zero-secret mode and macOS LaunchAgent plist generation', () => {
    const workDir = makeWorkDir();
    const gState = join(workDir, '.xdg-state');
    const k8s = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: {
        mode: 'k8s-single',
        name: 'ext-sec',
        apps: [{ name: 'app', user: 'appuser' }],
        k8s: { namespace: 'cache', existingSecret: 'vault-redis-auth' },
      },
      locale: 'en',
    });
    expect(k8s.ephemeralCredentials).toBeUndefined();
    const k8sDir = k8s.bundleDirs[0]!;
    expect(existsSync(join(k8sDir, 'create-secret.sh'))).toBe(false);
    expect(readFileSync(join(k8sDir, 'deploy.sh'), 'utf8')).toContain(
      'kubectl -n "cache" get secret "vault-redis-auth"',
    );

    const mac = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: baseSingleManifest({
        name: 'mac-cache',
        nodes: [
          {
            os: 'macos',
            bindIp: '127.0.0.1',
            backupDir: '/Users/demo/srv/backups',
          },
        ],
      }),
      locale: 'en',
    });
    const plistPath = join(
      mac.bundleDirs[0]!,
      `com.redd.redis-backup-${mac.fingerprint}.plist`,
    );
    expect(existsSync(plistPath)).toBe(true);
    expect(readFileSync(plistPath, 'utf8')).toContain('/Users/demo/srv/logs');
  });

  test('dryRun writes zero files or companion locks', () => {
    const workDir = makeWorkDir();
    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: baseSingleManifest(),
      dryRun: true,
    });
    expect(res.bundleDirs).toEqual([]);
    expect(existsSync(join(workDir, 'dist'))).toBe(false);
    expect(existsSync(res.lockFile)).toBe(false);
    chmodSync(workDir, 0o755);
  });
});

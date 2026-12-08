import { describe, expect, test } from 'bun:test';

import {
  ConfigError,
  type DeployManifest,
  validateAppInput,
  validateManifest,
  validateNodeBindIp,
  validateSafeAbsPath,
} from './index.ts';

const hasCjk = (s: string): boolean => /[\u4E00-\u9FFF]/.test(s);

const expectConfigErrorEn = (fn: () => unknown): void => {
  let caught: unknown;
  try {
    fn();
  } catch (err) {
    caught = err;
  }
  expect(caught).toBeInstanceOf(ConfigError);
  expect(hasCjk((caught as Error).message)).toBe(false);
};

const baseK8s = (overrides: Partial<DeployManifest> = {}): DeployManifest => ({
  mode: 'k8s-single',
  name: 'demo',
  apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
  ...overrides,
});

const baseSingle = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'single',
  name: 'demo',
  apps: [{ name: 'api', user: 'apiuser' }],
  nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
  ...overrides,
});

describe('validate.ts primitives, paths, ports & warnings', () => {
  test('validateSafeAbsPath handles root /, placeholders, protected system dirs, and macOS case-insensitivity', () => {
    const rootErr = validateSafeAbsPath('/', 'linux', 'en');
    expect(rootErr).toContain("filesystem root '/'");
    expect(hasCjk(rootErr!)).toBe(false);

    expect(validateSafeAbsPath('/path/to/backups', 'linux', 'en')).toContain(
      '/path/to',
    );
    expect(validateSafeAbsPath('/etc/redis', 'linux', 'en')).toContain('/etc');
    expect(validateSafeAbsPath('/ETC/redis', 'macos', 'en')).toContain('/etc');
    expect(validateSafeAbsPath('/System/Library', 'macos', 'en')).toContain(
      '/System',
    );
    expect(validateSafeAbsPath('relative/path', 'linux', 'en')).not.toBeNull();
    expect(validateSafeAbsPath('/opt/data', 'linux', 'en')).toBeNull();
  });

  test('validateAppInput & validateNodeBindIp enforce ACL user/prefix/readOnly/IP rules with zero CJK in en', () => {
    for (const badApp of [
      { name: 'CHANGE_ME', user: 'u' },
      { name: 'bad name', user: 'u' },
      { name: 'ok', user: 'CHANGE_ME' },
      { name: 'ok', user: 'u', password: 'bad pass!' },
      { name: 'ok', user: 'u', keyPrefix: 'shop:* +@all' },
      { name: 'ok', user: 'u', readOnly: 'yes' as never },
    ]) {
      const err = validateAppInput(badApp, 'en');
      expect(err).not.toBeNull();
      expect(hasCjk(err!)).toBe(false);
    }

    expect(validateNodeBindIp('999.0.0.1', 'single', 'en')).toContain('IPv4');
    expect(validateNodeBindIp('127.0.0.1', 'sentinel', 'en')).toContain(
      '127.0.0.1',
    );
    expect(validateNodeBindIp('0.0.0.0', 'sentinel', 'en')).toContain(
      '0.0.0.0',
    );
  });

  test('validateManifest validates root shape, modes, ports, hostPort invariants, and warnings', () => {
    expectConfigErrorEn(() => validateManifest(null as never, 'en'));
    expectConfigErrorEn(() => validateManifest([] as never, 'en'));
    expectConfigErrorEn(() =>
      validateManifest(baseSingle({ $schema: 123 as never }), 'en'),
    );
    expectConfigErrorEn(() =>
      validateManifest(baseSingle({ mode: 'cluster' as never }), 'en'),
    );
    expectConfigErrorEn(() =>
      validateManifest(baseSingle({ stackPrefix: 'Bad_Prefix' }), 'en'),
    );
    expectConfigErrorEn(() =>
      validateManifest(baseSingle({ networkMode: 'overlay' as never }), 'en'),
    );
    expectConfigErrorEn(() =>
      validateManifest(
        baseSingle({ networkMode: 'host', port: 6479, hostPort: 6480 }),
        'en',
      ),
    );
    expectConfigErrorEn(() =>
      validateManifest(
        {
          mode: 'sentinel',
          name: 'ha',
          port: 6479,
          hostPort: 6480,
          apps: [{ name: 'api', user: 'apiuser' }],
          nodes: [
            {
              name: 'n1',
              os: 'linux',
              bindIp: '10.0.0.1',
              backupDir: '/var/b',
            },
            {
              name: 'n2',
              os: 'linux',
              bindIp: '10.0.0.2',
              backupDir: '/var/b',
            },
            {
              name: 'n3',
              os: 'linux',
              bindIp: '10.0.0.3',
              backupDir: '/var/b',
            },
          ],
        },
        'en',
      ),
    );

    const wAllkeys = validateManifest(
      baseK8s({
        mode: 'k8s-sentinel',
        persistence: 'aof',
        maxmemoryPolicy: 'allkeys-lru',
        sentinelPort: 26379,
      }),
      'en',
    );
    expect(wAllkeys.some((w) => w.includes('allkeys-lru'))).toBe(true);
    expect(wAllkeys.some((w) => w.includes('sentinelPort=26379'))).toBe(true);
    expect(wAllkeys.every((w) => !hasCjk(w))).toBe(true);
  });
});

describe('validate-sections.ts hardware, scalars, auth/apps & k8s hardening', () => {
  test('validates hardware, scalar fields, auth, and apps collisions', () => {
    const badManifests: DeployManifest[] = [
      baseK8s({ hardware: 'bad' as never }),
      baseK8s({
        hardware: {
          cpuCores: 2,
          memoryGb: 4,
          diskGb: 20,
          workload: 'stream' as never,
        },
      }),
      baseK8s({
        hardware: {
          cpuCores: 2,
          memoryGb: 4,
          diskGb: 20,
          expectedAppConnections: 0,
        },
      }),
      baseK8s({ persistence: 'wal' as never }),
      baseK8s({ maxmemoryPolicy: 'fifo' as never }),
      baseK8s({ databases: 256 }),
      baseK8s({ imageName: '../evil' }),
      baseK8s({ imageTag: 'bad tag!' }),
      baseK8s({ tz: 'Asia/Shanghai/Extra/TooDeep' }),
      baseK8s({ masterName: '-bad' }),
      baseK8s({ keepDaily: 0 }),
      baseK8s({ multiNetAlias: 'yes' as never }),
      baseK8s({ auth: 'bad' as never }),
      baseK8s({ auth: { adminPassword: 'bad pass!' } }),
      baseK8s({ auth: { adminUsername: 'default' } }),
      baseK8s({ auth: { adminUsername: 'ops', backupUsername: 'ops' } }),
      baseK8s({ auth: { existingSecret: 'bad..secret' } }),
      baseK8s({ apps: [] }),
      baseK8s({ apps: ['bad' as never] }),
      baseK8s({
        apps: [
          { name: 'dup', user: 'u1' },
          { name: 'dup', user: 'u2' },
        ],
      }),
      baseK8s({
        auth: { adminUsername: 'superops' },
        apps: [{ name: 'api', user: 'superops' }],
      }),
    ];
    for (const m of badManifests) {
      expectConfigErrorEn(() => validateManifest(m, 'en'));
    }

    // Valid digest-pinned image & scalar fields pass (plaintext auth.adminPassword triggers a non-blocking warning)
    const validWarnings = validateManifest(
      baseK8s({
        imageName: 'registry.local:5000/org/redis',
        imageTag: `8.12.1@sha256:${'a'.repeat(64)}`,
        databases: 16,
        tz: 'UTC',
        masterName: 'prod_master',
        keepDaily: 7,
        keepWeekly: 4,
        backupMinFreeMb: 512,
        backupMaxTotalMb: 4096,
        multiNetAlias: false,
        auth: {
          adminPassword: 'ValidPass1234567890',
          existingSecret: 'vault.redis.auth',
        },
        k8s: {
          existingSecret: 'vault.redis.auth',
          storageClass: 'gp3.csi.aws.com',
        },
      }),
      'en',
    );
    expect(validWarnings).toHaveLength(1);
    expect(validWarnings[0]).toContain('auth.adminPassword');
  });

  test('validates k8s RFC-1123 subdomains, existingSecret conflicts, NodePort collisions, and switches', () => {
    const badK8sCases: DeployManifest[] = [
      baseK8s({ k8s: 'bad' as never }),
      baseK8s({ k8s: { releaseName: 'Bad_Release' } }),
      baseK8s({ k8s: { storageClass: 'fast.-ssd' } }),
      baseK8s({ k8s: { existingSecret: 'foo..bar' } }),
      baseK8s({
        auth: { existingSecret: 'sec-a' },
        k8s: { existingSecret: 'sec-b' },
      }),
      baseK8s({ k8s: { serviceType: 'LoadBalancer' as never } }),
      baseK8s({ k8s: { nodePort: 80 } }),
      baseK8s({ k8s: { sentinelNodePort: 40000 } }),
      baseK8s({
        mode: 'k8s-sentinel',
        k8s: {
          serviceType: 'NodePort',
          nodePort: 30479,
          sentinelNodePort: 30479,
        },
      }),
      baseK8s({ k8s: { podAntiAffinity: 'strict' as never } }),
      baseK8s({ k8s: { enableNetworkPolicy: 'true' as never } }),
    ];
    for (const m of badK8sCases) {
      expectConfigErrorEn(() => validateManifest(m, 'en'));
    }
  });
});

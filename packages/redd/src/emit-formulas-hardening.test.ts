import { afterEach, describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveTemplateRoot } from './assets.ts';
import { emitK8sBundle } from './emit-k8s.ts';
import {
  buildNetworkFragments,
  buildPersistenceSection,
  buildRedisBindLine,
} from './emit-podman-config.ts';
import {
  buildPodmanAppUris,
  emitMacosPlist,
  formatPosixDirArg,
  formatScenarioActionSteps,
  formatUploadNextStep,
} from './emit-podman-helpers.ts';
import { emitPodmanBundles } from './emit-podman.ts';
import {
  ConfigError,
  type DeployManifest,
  SizingError,
  computeSizing,
  digitalRoot,
  generateBundle,
  parseSshInput,
  recommendSafePort,
} from './index.ts';
import type { ReddCredentialPlan } from './state-plan.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-emit-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const hasCjk = (text: string): boolean => /[\u4E00-\u9FFF]/.test(text);

const makeSamplePlan = (): ReddCredentialPlan => ({
  scenario: 'initial',
  isFreshFingerprint: true,
  fingerprint: 'aabbccddeeff',
  adminUsername: 'admin',
  backupUsername: 'backup',
  probeUsername: 'probe',
  replUsername: 'repl',
  sentinelUsername: 'sentinel',
  emitSecrets: true,
  ephemeralReason: 'initial',
  generatedAdminPassword: 'AdminPass12345678901234',
  generatedBackupPassword: 'BackupPass1234567890123',
  generatedProbePassword: 'ProbePass12345678901234',
  generatedReplPassword: 'ReplPass123456789012345',
  generatedSentinelPassword: 'SentPass123456789012345',
  generatedAppPasswords: { app: 'AppPass1234567890123456' },
  appDiff: {
    added: [{ name: 'app', user: 'appuser' }],
    removed: [],
    aclChanged: [],
    unchanged: [],
  },
  forbiddenSecrets: [],
  warnings: [],
});

describe('formulas boundaries, invariants & bilingual errors', () => {
  test('rejects invalid maxmemoryPolicy, workload, persistence, and expectedAppConnections with zero CJK in en', () => {
    const hw = { cpuCores: 2, memoryGb: 4, diskGb: 20 };
    const badCalls: Array<() => unknown> = [
      () =>
        computeSizing(hw, {
          maxmemoryPolicy: 'invalid\nflushall' as never,
          locale: 'en',
        }),
      () =>
        computeSizing({ ...hw, expectedAppConnections: 0 }, { locale: 'en' }),
      () =>
        computeSizing({ ...hw, expectedAppConnections: 1.5 }, { locale: 'en' }),
      () =>
        computeSizing(
          { ...hw, workload: 'unknown' as never },
          { locale: 'en' },
        ),
      () => computeSizing(hw, { persistence: 'wal' as never, locale: 'en' }),
    ];
    for (const fn of badCalls) {
      let caught: unknown;
      try {
        fn();
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(SizingError);
      expect(hasCjk((caught as Error).message)).toBe(false);
    }
  });

  test('enforces four-layer kernel invariants across extreme bounds and connection scaling branches', () => {
    const sLow = computeSizing(
      {
        cpuCores: 0.5,
        memoryGb: 0.5,
        diskGb: 5,
        expectedAppConnections: 100,
      },
      { persistence: 'memory-only', locale: 'en' },
    );
    expect(sLow.maxclients).toBe(1000);
    expect(sLow.k8sRequestCpu).toBeLessThanOrEqual(sLow.cpuLimit);
    expect(sLow.kernel.vmSomaxconn).toBeGreaterThanOrEqual(sLow.tcpBacklog * 2);
    expect(sLow.kernel.vmFileMax).toBeGreaterThanOrEqual(sLow.nofileUlimit * 4);
    expect(sLow.warnings.every((w) => !hasCjk(w))).toBe(true);

    const sMid = computeSizing(
      {
        cpuCores: 4,
        memoryGb: 4,
        diskGb: 50,
        expectedAppConnections: 6000,
      },
      { persistence: 'rdb', locale: 'en' },
    );
    expect(sMid.maxclients).toBe(7500);
    expect(sMid.warnings).toEqual([]);

    const sMax = computeSizing(
      {
        cpuCores: 256,
        memoryGb: 1024,
        diskGb: 65536,
        expectedAppConnections: 65000,
      },
      { persistence: 'hybrid', locale: 'en' },
    );
    expect(sMax.nofileUlimit).toBe(131072);
    expect(sMax.nofileUlimit).toBeGreaterThanOrEqual(sMax.maxclients + 1024);
    expect(sMax.kernel.vmFileMax).toBeGreaterThanOrEqual(sMax.nofileUlimit * 4);
    expect(sMax.kernel.pveFileMax).toBeGreaterThanOrEqual(
      sMax.kernel.vmFileMax * 4,
    );
    expect(sMax.kernel.pveNfConntrackMax).toBeLessThanOrEqual(4194304);
  });

  test('digitalRoot rejects unsafe integers and recommendSafePort handles default and non-finite rng', () => {
    expect(() => digitalRoot(1e20, 'en')).toThrow(RangeError);
    expect(() => digitalRoot(Number.MAX_SAFE_INTEGER + 1, 'en')).toThrow(
      RangeError,
    );

    const pDefault = recommendSafePort();
    expect(pDefault).toBeGreaterThanOrEqual(10002);
    expect(pDefault).toBeLessThanOrEqual(29997);
    expect([3, 6, 9]).toContain(digitalRoot(pDefault));

    const pNaN = recommendSafePort(() => Number.NaN);
    expect(pNaN).toBe(10002);
  });
});

describe('emit-k8s & emit-podman security and rendering hardening', () => {
  test('k8s existingSecret omits create-secret.sh and ephemeralCredentials while values.generated.yaml preserves external secret name', () => {
    const work = makeTmp();
    const res = generateBundle({
      workDir: work,
      globalStateDir: join(work, '.xdg-state'),
      locale: 'en',
      manifest: {
        mode: 'k8s-sentinel',
        name: 'ext-ha',
        apps: [
          {
            name: 'reader',
            user: 'rouser',
            keyPrefix: 'shop:',
            readOnly: true,
          },
          { name: 'writer', user: 'rwuser', keyPrefix: 'orders:*' },
        ],
        k8s: {
          namespace: 'prod',
          releaseName: 'custom-rel',
          existingSecret: 'vault-redis',
        },
      },
    });
    expect(res.bundleDirs[0]!).toContain(`custom-rel-${res.fingerprint}-k8s`);
    expect(res.ephemeralCredentials).toBeUndefined();
    expect(
      readFileSync(join(res.bundleDirs[0]!, 'values.generated.yaml'), 'utf8'),
    ).toContain('existingSecret: "vault-redis"');
    const deploySh = readFileSync(
      join(res.bundleDirs[0]!, 'deploy.sh'),
      'utf8',
    );
    expect(deploySh).toContain('kubectl -n "prod" get secret "vault-redis"');
  });

  test('sentinel Podman bundle announces node.host when host differs from bindIp and supports custom stackDir', () => {
    const work = makeTmp();
    const res = generateBundle({
      workDir: work,
      globalStateDir: join(work, '.xdg-state'),
      locale: 'en',
      manifest: {
        mode: 'sentinel',
        name: 'nat-ha',
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [
          {
            name: 'n1',
            os: 'linux',
            bindIp: '10.0.0.11',
            host: '192.168.10.11',
            backupDir: '/var/backups/redd',
            stackDir: '/opt/stacks/redis-nat-ha',
          },
          {
            name: 'n2',
            os: 'linux',
            bindIp: '10.0.0.12',
            host: '192.168.10.12',
            backupDir: '/var/backups/redd',
          },
          {
            name: 'n3',
            os: 'linux',
            bindIp: '10.0.0.13',
            host: '192.168.10.13',
            backupDir: '/var/backups/redd',
          },
        ],
      },
    });
    const conf1 = readFileSync(join(res.bundleDirs[0]!, 'redis.conf'), 'utf8');
    const sent1 = readFileSync(
      join(res.bundleDirs[0]!, 'sentinel.conf.init'),
      'utf8',
    );
    expect(conf1).toContain('replica-announce-ip 192.168.10.11');
    expect(sent1).toContain('sentinel announce-ip 192.168.10.11');
    expect(res.nextSteps[0]!).toMatch(
      process.platform === 'win32'
        ? /scp -r.*redis-nat-ha-.*:\/opt\/stacks\//
        : /\/opt\/stacks\/redis-nat-ha-/,
    );
  });

  test('direct emitK8sBundle and emitPodmanBundles guard symlinked outDir when stagingOutDir is omitted', () => {
    if (process.platform === 'win32') return;
    const base = makeTmp();
    const real = join(base, 'real');
    mkdirSync(real, { recursive: true });
    const symOut = join(base, 'sym-out');
    symlinkSync(real, symOut);
    const tplRoot = resolveTemplateRoot();
    const sizing = computeSizing({ cpuCores: 1, memoryGb: 2, diskGb: 20 });
    const plan = makeSamplePlan();

    const winOut = makeTmp();
    const winSteps: string[] = [];
    const k8sManifest: DeployManifest = {
      mode: 'k8s-single',
      name: 'demo',
      apps: [{ name: 'app', user: 'appuser' }],
    };
    emitK8sBundle({
      helmTplDir: join(tplRoot, 'helm'),
      outDir: winOut,
      deployId: 'k8s-single-demo',
      manifest: k8sManifest,
      sizing,
      plan,
      prevLock: null,
      bundleDirs: [],
      nextSteps: winSteps,
      locale: 'en',
      platform: 'win32',
    });
    expect(winSteps[0]!).toContain('Git Bash or WSL');
    expect(hasCjk(winSteps[0]!)).toBe(false);

    expect(() =>
      emitK8sBundle({
        helmTplDir: join(tplRoot, 'helm'),
        outDir: symOut,
        deployId: 'k8s-single-demo',
        manifest: k8sManifest,
        sizing,
        plan,
        prevLock: null,
        bundleDirs: [],
        nextSteps: [],
        locale: 'en',
      }),
    ).toThrow(ConfigError);

    expect(() =>
      emitPodmanBundles({
        podmanTplDir: join(tplRoot, 'podman'),
        outDir: symOut,
        deployId: 'single-demo',
        manifest: {
          mode: 'single',
          name: 'demo',
          apps: [{ name: 'app', user: 'appuser' }],
          nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
        },
        hw: { cpuCores: 1, memoryGb: 2, diskGb: 20 },
        sizing,
        plan,
        prevLock: null,
        bundleDirs: [],
        nextSteps: [],
        warnings: [],
        locale: 'en',
      }),
    ).toThrow(ConfigError);
  });
});

describe('emit-podman-config & emit-podman-helpers hardening', () => {
  test('covers win32 quoting, host network, creds, and macOS plist warnings', () => {
    expect(buildRedisBindLine('host', '127.0.0.1')).toBe('bind 127.0.0.1');
    expect(buildRedisBindLine('host', '10.0.0.5')).toBe(
      'bind 127.0.0.1 10.0.0.5',
    );
    const rdbSizing = computeSizing(
      { cpuCores: 2, memoryGb: 4, diskGb: 20 },
      { persistence: 'rdb' },
    );
    expect(buildPersistenceSection(rdbSizing)).toContain('appendonly no');

    const manifest: DeployManifest = {
      mode: 'single',
      name: 'demo',
      multiNetAlias: true,
      apps: [{ name: 'app', user: 'appuser' }],
      nodes: [{ os: 'linux', bindIp: '10.0.0.5', backupDir: '/var/backups' }],
    };
    const node = {
      os: 'linux' as const,
      backupDir: '/var/backups',
      nodeName: 'main',
      host: '127.0.0.1',
      bindIp: '10.0.0.5',
      isolatedBackupDir: '/var/backups/redis-demo-aabbccddeeff',
      bundleDirName: 'redis-demo-aabbccddeeff',
      remoteStackDir: '~/srv/stacks/redis-demo-aabbccddeeff',
    };
    const netBase = {
      manifest,
      node,
      stackPrefix: 'redis',
      fingerprint: 'aabbccddeeff',
      port: 6479,
      hostPort: 6479,
      sentinelPort: 26479,
    };
    const hostNet = buildNetworkFragments({ ...netBase, networkMode: 'host' });
    expect(hostNet.redisNetworkSection).toContain('network_mode: host');
    const aliasNet = buildNetworkFragments({
      ...netBase,
      networkMode: 'bridge',
    });
    expect(aliasNet.redisNetworkSection).not.toContain('- redis\n');

    expect(formatPosixDirArg('~/my stacks/redis')).toBe('~/"my stacks/redis"');
    const parsedSsh = parseSshInput(
      'ssh -p 2222 -i ~/.ssh/id_ed25519 ops@10.0.0.5',
    );
    const winStepSsh = formatUploadNextStep({
      nodeName: 'main',
      role: 'single',
      bundleDir: 'C:\\out\\bundle\\',
      remoteStackDir: '/opt/my stacks/redis',
      parsedSsh,
      excludeSecrets: false,
      platform: 'win32',
      locale: 'en',
    });
    expect(winStepSsh).toContain('"mkdir -p \\"/opt/my stacks/redis\\""');
    expect(winStepSsh).toContain('"C:\\out\\bundle\\."');
    expect(winStepSsh).toContain('-P 2222');

    const winStepNoSsh = formatUploadNextStep({
      nodeName: 'main',
      role: 'single',
      bundleDir: 'C:\\out\\bundle',
      remoteStackDir: '~/srv/stacks/redis',
      parsedSsh: null,
      excludeSecrets: false,
      platform: 'win32',
      locale: 'en',
    });
    expect(winStepNoSsh).toContain('<user@host>:~/srv/stacks/redis/');

    const postSteps = formatScenarioActionSteps({
      scenario: 'initial',
      remoteStackDir: '~/srv/stacks/redis',
      parsedSsh,
      os: 'macos',
      fingerprint: 'aabbccddeeff',
      hasAclChanged: false,
      locale: 'en',
    });
    expect(postSteps).toHaveLength(2);
    expect(postSteps[0]!).toContain('ssh -p 2222');

    const plistDir = makeTmp();
    const warnings: string[] = [];
    emitMacosPlist({
      node: {
        ...node,
        os: 'macos',
        isolatedBackupDir: '/opt/backups/redis-demo-aabbccddeeff',
        podmanBin: '/opt/custom/bin/podman',
      },
      bundleDir: plistDir,
      dirName: 'redis-demo-aabbccddeeff',
      stackPrefix: 'redis',
      manifestName: 'demo',
      fingerprint: 'aabbccddeeff',
      plistTmpl:
        '<p>{{FINGERPRINT}}|{{PODMAN_PATH_PREFIX}}|{{STACK_DIR}}|{{LOG_PATH}}</p>',
      warnings,
      locale: 'en',
    });
    expect(warnings).toHaveLength(1);
    const plist = readFileSync(
      join(plistDir, 'com.redd.redis-backup-aabbccddeeff.plist'),
      'utf8',
    );
    expect(plist).toContain('/opt/custom/bin:');
    expect(plist).toContain('&lt;username&gt;');

    const appObj = {
      manifest,
      plan: makeSamplePlan(),
      stackPrefix: 'redis',
      port: 6479,
      hostPort: 6479,
      sentinelPort: 26479,
      masterName: 'mymaster',
    };
    const urisAll = buildPodmanAppUris({
      ...appObj,
      resolvedNodes: [{ ...node, bindIp: '0.0.0.0' }],
      networkMode: 'bridge',
    });
    expect(urisAll.app!.join('\n')).toContain('@redis-aabbccddeeff:6479/0');
    expect(urisAll.app!.join('\n')).toContain('@127.0.0.1:6479/0');
    const urisBound = buildPodmanAppUris({
      ...appObj,
      resolvedNodes: [node],
      networkMode: 'host',
    });
    expect(urisBound.app!.join('\n')).toContain('@10.0.0.5:6479/0');
  });
});

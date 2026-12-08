import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  ConfigError,
  type DeployManifest,
  assertSafeStateDir,
  computeSizing,
  generateBundle,
  readInstanceLock,
  validateManifest,
} from './index.ts';
import { planReddCredentials } from './state-plan.ts';

const createdDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-helm-reg-'));
  createdDirs.push(dir);
  return dir;
};

afterEach(() => {
  for (const dir of createdDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15_000);

const hasHelm = (): boolean =>
  spawnSync('helm', ['version', '--short'], {
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 10_000,
  }).status === 0;

const parseYamlDocs = (raw: string): Array<Record<string, unknown>> =>
  raw
    .split(/^---$/m)
    .map((chunk) => chunk.trim())
    .filter(
      (chunk) =>
        chunk.length > 0 &&
        (!chunk.startsWith('# Source:') || chunk.includes('\n')),
    )
    .map((chunk) => Bun.YAML.parse(chunk) as Record<string, unknown> | null)
    .filter(
      (doc): doc is Record<string, unknown> =>
        doc !== null && typeof doc === 'object',
    );

const runHelmTemplate = (args: string[]): Array<Record<string, unknown>> => {
  const rendered = spawnSync('helm', ['template', ...args], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 20_000,
  });
  expect(rendered.status).toBe(0);
  return parseYamlDocs(rendered.stdout);
};

interface RenderedRedisSts {
  spec: {
    template: {
      spec: {
        initContainers: Array<{
          resources?: {
            requests?: Record<string, string>;
            limits?: Record<string, string>;
          };
          env?: Array<{ valueFrom?: { secretKeyRef?: { key: string } } }>;
          command?: string[];
        }>;
        containers: Array<{
          startupProbe?: unknown;
          livenessProbe?: { exec?: { command?: string[] } };
          resources?: {
            requests?: Record<string, string>;
            limits?: Record<string, string>;
          };
          volumeMounts?: Array<{ name: string; readOnly?: boolean }>;
        }>;
        volumes: Array<{
          name: string;
          secret?: {
            defaultMode?: number;
            items?: Array<{ key: string; path: string }>;
          };
        }>;
      };
    };
  };
}

const assertRenderedSentinelChart = (
  k8sDir: string,
  releaseName: string,
): void => {
  const chartDir = join(k8sDir, 'chart');
  const singleSecret = runHelmTemplate([
    'standalone-single',
    chartDir,
    '-n',
    'data',
    '--show-only',
    'templates/secret.yaml',
  ])[0] as { stringData?: Record<string, string> };
  expect(singleSecret.stringData?.['probe-password']?.length).toBe(24);
  expect(singleSecret.stringData?.['admin-password']?.length).toBe(24);
  expect(singleSecret.stringData?.['users.acl']).toContain('user probe on >');

  const haDocs = runHelmTemplate([
    'standalone-ha',
    chartDir,
    '-n',
    'data',
    '--set',
    'sentinel.enabled=true',
    '--set',
    'replicaCount=3',
  ]);
  const haSecret = haDocs.find((d) => d.kind === 'Secret') as {
    stringData?: Record<string, string>;
  };
  expect(haSecret.stringData?.['repl-password']?.length).toBe(24);
  expect(haSecret.stringData?.['sentinel-password']?.length).toBe(24);

  const docs = runHelmTemplate([
    releaseName,
    chartDir,
    '-n',
    'data',
    '-f',
    join(k8sDir, 'values.generated.yaml'),
  ]);
  const cm = docs.find((d) => d.kind === 'ConfigMap') as {
    data?: Record<string, string>;
  };
  const cmConf = cm.data?.['redis.conf'] ?? '';
  expect(cmConf).toMatch(/^maxmemory \d+$/m);
  expect(cmConf).not.toMatch(/^maxmemory .*[eE]\+/m);
  expect(cmConf).toMatch(/^slowlog-log-slower-than \d+$/m);

  const redisSts = docs.find(
    (d) =>
      d.kind === 'StatefulSet' &&
      (d.metadata as { name: string }).name === releaseName,
  ) as unknown as RenderedRedisSts;
  const initCfg = redisSts.spec.template.spec.initContainers[0]!;
  expect(initCfg.resources?.requests).toEqual(initCfg.resources?.limits);
  expect(initCfg.env?.map((e) => e.valueFrom?.secretKeyRef?.key)).toEqual([
    'repl-password',
    'sentinel-password',
  ]);
  expect(initCfg.command?.join('\n')).toContain(
    'SENTINEL get-master-addr-by-name',
  );
  expect(initCfg.command?.join('\n')).toContain('escape_redis_quoted');

  const redisMain = redisSts.spec.template.spec.containers[0]!;
  expect(redisMain.resources?.requests).toEqual(redisMain.resources?.limits);
  expect(redisMain.startupProbe).toBeDefined();
  expect(redisMain.livenessProbe?.exec?.command?.join(' ')).toContain(
    'PONG|LOADING',
  );
  const rtMount = redisMain.volumeMounts?.find(
    (m) => m.name === 'runtime-config',
  );
  expect(rtMount?.readOnly).not.toBe(true);

  const authVol = redisSts.spec.template.spec.volumes.find(
    (v) => v.name === 'auth-secret',
  );
  expect(authVol?.secret?.defaultMode).toBe(0o444);
  expect(authVol?.secret?.items).toEqual([
    { key: 'users.acl', path: 'users.acl' },
  ]);

  const sentSts = docs.find(
    (d) =>
      d.kind === 'StatefulSet' &&
      (d.metadata as { name: string }).name === `${releaseName}-sentinel`,
  ) as {
    spec: {
      volumeClaimTemplates?: Array<{ metadata: { name: string } }>;
      template: {
        spec: {
          initContainers: Array<{
            resources?: {
              requests?: Record<string, string>;
              limits?: Record<string, string>;
            };
          }>;
          volumes: Array<{ name: string }>;
        };
      };
    };
  };
  expect(
    sentSts.spec.template.spec.initContainers[0]?.resources?.requests,
  ).toEqual(sentSts.spec.template.spec.initContainers[0]?.resources?.limits);
  expect(
    sentSts.spec.template.spec.volumes.some((v) => v.name === 'auth-secret'),
  ).toBe(false);
  expect(sentSts.spec.volumeClaimTemplates?.[0]?.metadata.name).toBe(
    'sentinel-data',
  );

  const netpol = docs.find((d) => d.kind === 'NetworkPolicy') as {
    spec: {
      ingress: Array<{ from?: unknown }>;
      egress: Array<{
        to?: Array<{
          namespaceSelector?: { matchLabels?: Record<string, string> };
        }>;
        ports?: Array<{ port: number }>;
      }>;
    };
  };
  expect(netpol.spec.ingress[0]?.from).toBeUndefined();
  expect(
    netpol.spec.egress[0]?.to?.[0]?.namespaceSelector?.matchLabels?.[
      'kubernetes.io/metadata.name'
    ],
  ).toBe('kube-system');
  expect(netpol.spec.egress[0]?.ports?.map((p) => p.port)).toEqual([
    53, 53, 5353, 5353,
  ]);

  const cipNetpol = runHelmTemplate([
    releaseName,
    chartDir,
    '-n',
    'data',
    '-f',
    join(k8sDir, 'values.generated.yaml'),
    '--set',
    'service.type=ClusterIP',
    '--show-only',
    'templates/networkpolicy.yaml',
  ])[0] as { spec: { ingress: Array<{ from?: unknown[] }> } };
  expect(cipNetpol.spec.ingress[0]?.from?.length).toBe(1);
};

describe('Helm Chart & K8s deployment regressions (B04/B07/B08/B09/B10/B11/B12)', () => {
  test('create-secret.sh avoids --from-literal argv leaks, long release names stay <= 43 chars, and Helm templates render cleanly', () => {
    const workDir = makeTmp();
    const manifest: DeployManifest = {
      mode: 'k8s-sentinel',
      name: 'production-order-cache-cluster01',
      persistence: 'hybrid',
      hardware: { cpuCores: 4, memoryGb: 8, diskGb: 50, workload: 'balanced' },
      apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
      k8s: {
        namespace: 'data',
        serviceType: 'NodePort',
        enableNetworkPolicy: true,
      },
    };

    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest,
      locale: 'en',
    });
    expect(
      res.warnings.some(
        (w) => w.includes('NodePort') && w.includes('NetworkPolicy'),
      ),
    ).toBe(true);

    const k8sDir = res.bundleDirs[0]!;
    const createSecret = readFileSync(join(k8sDir, 'create-secret.sh'), 'utf8');
    expect(createSecret).toContain('umask 077');
    expect(createSecret).not.toContain('--from-literal');
    expect(createSecret).toContain('--from-file=admin-password=');
    expect(createSecret).toContain('--from-file=probe-password=');
    expect(createSecret).toContain('--from-file=sentinel-password=');

    const deploySh = readFileSync(join(k8sDir, 'deploy.sh'), 'utf8');
    const relMatch = /^RELEASE_NAME="([^"]+)"$/m.exec(deploySh);
    expect(relMatch).not.toBeNull();
    const releaseName = relMatch![1]!;
    expect(releaseName.length).toBeLessThanOrEqual(43);
    expect(`${releaseName}-sentinel`.length).toBeLessThanOrEqual(52);

    const tooLong: DeployManifest = {
      ...manifest,
      k8s: { ...manifest.k8s, releaseName: 'a'.repeat(44) },
    };
    expect(() => validateManifest(tooLong, 'en')).toThrow(ConfigError);

    if (hasHelm()) {
      assertRenderedSentinelChart(k8sDir, releaseName);
    }

    const notes = readFileSync(
      join(k8sDir, 'chart/templates/NOTES.txt'),
      'utf8',
    );
    expect(notes).toContain(
      'port-forward svc/{{ include "redd.fullname" . }}-sentinel',
    );
    expect(notes).toContain('SENTINEL get-master-addr-by-name');
    const cmTmpl = readFileSync(
      join(k8sDir, 'chart/templates/configmap.yaml'),
      'utf8',
    );
    expect(cmTmpl).toContain(
      'maxmemory {{ .Values.redis.maxmemoryBytes | int64 }}',
    );
  }, 30_000);
});

describe('State merge, formulas, validator prefix, and macOS path regressions (B09/B13/B15/B16)', () => {
  test('planReddCredentials blocks cross-version system/app ACL username collisions after merging previous lock', () => {
    const dir = makeTmp();
    const lockFile = join(dir, 'redis-demo.lock.json');
    const firstManifest: DeployManifest = {
      mode: 'single',
      name: 'demo',
      auth: { adminUsername: 'opsadmin' },
      apps: [{ name: 'api', user: 'apiuser' }],
      nodes: [{ os: 'linux', backupDir: '/srv/backups' }],
    };
    const firstRes = generateBundle({
      workDir: dir,
      lockFile,
      globalStateDir: join(dir, '.xdg-state'),
      manifest: firstManifest,
      locale: 'en',
    });
    expect(firstRes.lockFile).toBe(lockFile);
    const prevLock = readInstanceLock(lockFile, 'en');
    expect(prevLock).not.toBeNull();

    const collideSystem: DeployManifest = {
      ...firstManifest,
      auth: { backupUsername: 'opsadmin' },
    };
    expect(() =>
      planReddCredentials({
        prevLock,
        manifest: collideSystem,
        rotate: 'none',
        newFingerprint: false,
        locale: 'en',
      }),
    ).toThrow(ConfigError);

    const collideApp: DeployManifest = {
      mode: 'single',
      name: 'demo',
      apps: [{ name: 'ops', user: 'opsadmin' }],
      nodes: [{ os: 'linux', backupDir: '/srv/backups' }],
    };
    expect(() =>
      planReddCredentials({
        prevLock,
        manifest: collideApp,
        rotate: 'none',
        newFingerprint: false,
        locale: 'en',
      }),
    ).toThrow(ConfigError);
  });

  test('computeSizing guarantees K8s CPU QoS on >2C, aligns 2C/1G and <2C formula texts, and validate-nodes formats bindIp prefix cleanly', () => {
    const s4 = computeSizing(
      { cpuCores: 4, memoryGb: 8, diskGb: 50 },
      { persistence: 'aof', locale: 'en' },
    );
    expect(s4.k8sRequestCpu).toBe(s4.cpuLimit);
    expect(s4.k8sRequestCpu).toBe(4);
    expect(s4.steps[0]!.plainReason).not.toContain('<2C');

    const s21 = computeSizing(
      { cpuCores: 2, memoryGb: 1, diskGb: 20 },
      { persistence: 'memory-only', locale: 'en' },
    );
    expect(s21.activedefrag).toBe(false);
    expect(s21.steps[2]!.value).toContain('defrag=no');
    expect(s21.steps[2]!.formula).toContain(
      'cpu >= 2 && RAM >= 2G -> defrag=yes',
    );

    const sHalf = computeSizing(
      { cpuCores: 0.5, memoryGb: 1, diskGb: 10 },
      { persistence: 'memory-only', locale: 'en' },
    );
    expect(sHalf.steps[0]!.formula).toContain('reserve 10% for OS');
    expect(sHalf.steps[0]!.formula).not.toContain('0.1C');

    const badSentinel: DeployManifest = {
      mode: 'sentinel',
      name: 'bad-ip',
      apps: [{ name: 'api', user: 'apiuser' }],
      nodes: [
        { os: 'linux', bindIp: '127.0.0.1', backupDir: '/srv/backups' },
        { os: 'linux', bindIp: '10.0.0.12', backupDir: '/srv/backups' },
        { os: 'linux', bindIp: '10.0.0.13', backupDir: '/srv/backups' },
      ],
    };
    let errMsg = '';
    try {
      validateManifest(badSentinel, 'en');
    } catch (err) {
      errMsg = err instanceof Error ? err.message : String(err);
    }
    expect(errMsg).toContain('nodes[0].bindIp cannot be 127.0.0.1');
    expect(errMsg).not.toContain('nodes[0].sentinel');
  });

  test('macOS case-insensitive /TMP, /Var, and outDir=/tmp are accepted by state-guard and generateBundle', () => {
    if (process.platform === 'darwin') {
      const sub = makeTmp();
      const upperVar = sub.replace(/^\/var\b/i, '/Var');
      expect(() => assertSafeStateDir(upperVar, 'en', 'darwin')).not.toThrow();
      expect(() =>
        assertSafeStateDir('/tmp', 'en', 'darwin', true),
      ).not.toThrow();

      const outTarget = join(sub, 'out');
      mkdirSync(outTarget, { recursive: true });
      const upperOut = outTarget.replace(/^\/var\b/i, '/Var');
      const res = generateBundle({
        workDir: sub,
        outDir: upperOut,
        globalStateDir: join(sub, '.xdg-state'),
        manifest: {
          mode: 'k8s-single',
          name: 'mac-case',
          apps: [{ name: 'api', user: 'apiuser' }],
        },
        locale: 'en',
      });
      expect(res.bundleDirs).toHaveLength(1);
    } else {
      expect(() =>
        assertSafeStateDir('/TMP/redd-ci-case-check', 'en', 'darwin'),
      ).not.toThrow();
    }
  });
});

/**
 * `@iyowei/db-state` 全局 XDG 索引、跨工具端口冲突检测与服务优先命名/无参探测单测。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  buildEndpointsFromTargets,
  dedupeStackNameSegment,
  defaultManifestFileName,
  detectEndpointConflicts,
  detectManifestsInDir,
  extractConflictSummary,
  findManifestInGlobalIndex,
  formatDefaultReleaseName,
  formatEndpointConflictWarning,
  formatScopedStackBase,
  normalizeHostKey,
  queryGlobalInstances,
  readGlobalIndex,
  resolveGlobalDataDir,
  resolveGlobalIndexPath,
  resolveGlobalStateDir,
  resolvePeerToolStateDir,
  suggestConflictFileName,
  upsertGlobalIndexEntry,
} from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'db-state-idx-'): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('state-dirs & conflicts: XDG 目录解析与跨工具端口冲突', () => {
  test('目录解析优先级: <TOOL>_STATE_HOME > <TOOL>_HOME/state > XDG_STATE_HOME / LOCALAPPDATA', () => {
    expect(
      resolveGlobalStateDir('codd', {
        platform: 'linux',
        env: { CODD_STATE_HOME: '/srv/state/codd', CODD_HOME: '/srv/home' },
      }),
    ).toBe('/srv/state/codd');

    expect(
      resolveGlobalStateDir('codd', {
        platform: 'linux',
        env: { CODD_HOME: '/srv/home' },
      }),
    ).toBe('/srv/home/state');

    expect(
      resolveGlobalStateDir('redd', {
        platform: 'linux',
        env: { XDG_STATE_HOME: '/home/u/.xdg-state', HOME: '/home/u' },
      }),
    ).toBe('/home/u/.xdg-state/redd');

    expect(
      resolveGlobalStateDir('redd', {
        platform: 'win32',
        env: { LOCALAPPDATA: 'C:\\Users\\u\\AppData\\Local' },
      }),
    ).toBe('C:\\Users\\u\\AppData\\Local\\redd\\state');

    expect(
      resolveGlobalDataDir('codd', {
        platform: 'linux',
        env: { HOME: '/home/u' },
      }),
    ).toBe('/home/u/.local/share/codd');

    expect(
      resolvePeerToolStateDir('codd', {
        platform: 'linux',
        env: { CODD_HOME: '/tmp/isolated-codd', HOME: '/home/u' },
      }),
    ).toBeNull();

    expect(
      resolvePeerToolStateDir('codd', {
        platform: 'linux',
        env: { CODD_STATE_HOME: '/tmp/s/codd' },
      }),
    ).toBe('/tmp/s/redd');
  });

  test('hostKey 归一化与跨实例/跨工具端口碰撞 (含多网卡豁免、sentinelPort 与 K8s NodePort)', () => {
    expect(normalizeHostKey({ sshTarget: 'ssh -p 2222 ops@10.0.0.10' })).toBe(
      'host:10.0.0.10',
    );
    expect(normalizeHostKey({ host: '10.0.0.10' })).toBe('host:10.0.0.10');
    expect(normalizeHostKey({ sshTarget: 'woz' })).toBe('host:woz');
    expect(normalizeHostKey({ host: '127.0.0.1' })).toBe('local');
    expect(normalizeHostKey({ sshTarget: 'ops@127.0.0.1' })).toBe('local');
    expect(normalizeHostKey({ sshTarget: 'ops@localhost' })).toBe('local');

    // K8s NodePort 与 ClusterIP 同 namespace+releaseName 也应触发 Release 冲突预警
    const k8sNodePortEps = buildEndpointsFromTargets([
      {
        kind: 'k8s',
        namespace: 'data',
        releaseName: 'shared-db',
        secretName: 'shared-db-auth',
        usesExternalSecret: false,
        port: 6479,
        nodePort: 30479,
      },
    ]);
    const k8sClusterIpEps = buildEndpointsFromTargets([
      {
        kind: 'k8s',
        namespace: 'data',
        releaseName: 'shared-db',
        secretName: 'shared-db-auth',
        usesExternalSecret: false,
        port: 27117,
      },
    ]);
    const k8sMixedHits = detectEndpointConflicts({
      currentTool: 'codd',
      currentFingerprint: 'fp-a1',
      currentEndpoints: k8sClusterIpEps,
      candidates: [
        {
          fingerprint: 'fp-b2',
          tool: 'redd',
          name: 'shared-db',
          manifestPath: '/infra/redis-shared.json',
          endpoints: k8sNodePortEps,
        },
      ],
    });
    expect(k8sMixedHits.length).toBe(1);
    expect(k8sMixedHits[0]!.kind).toBe('k8s-clusterip');

    const coddEndpoints = buildEndpointsFromTargets([
      {
        kind: 'podman',
        nodeName: 'main',
        os: 'linux',
        sshTarget: 'ops@10.0.0.10',
        host: '10.0.0.10',
        bindIp: '10.0.0.11',
        networkMode: 'bridge',
        port: 27117,
        hostPort: 27117,
        bundleDirName: 'mongo-a',
        stackDir: '/s/a',
        backupDir: '/b/a',
      },
    ]);

    const noConflict = detectEndpointConflicts({
      currentTool: 'codd',
      currentFingerprint: 'fp1111',
      currentEndpoints: coddEndpoints,
      candidates: [
        {
          fingerprint: 'fp2222',
          tool: 'codd',
          name: 'other',
          manifestPath: '/infra/other.json',
          endpoints: [
            {
              hostKey: 'host:10.0.0.10',
              host: '10.0.0.10',
              bindIp: '10.0.0.12',
              networkMode: 'bridge',
              port: 27117,
              kind: 'data',
            },
          ],
        },
      ],
    });
    expect(noConflict).toEqual([]);

    const crossTool = detectEndpointConflicts({
      currentTool: 'codd',
      currentFingerprint: 'fp1111',
      currentEndpoints: coddEndpoints,
      candidates: [
        {
          fingerprint: 'fp9999',
          tool: 'redd',
          name: 'cache',
          manifestPath: '/infra/redis-cache.json',
          endpoints: [
            {
              hostKey: 'host:10.0.0.10',
              host: '10.0.0.10',
              bindIp: '0.0.0.0',
              networkMode: 'bridge',
              port: 27117,
              kind: 'sentinel',
            },
          ],
        },
      ],
    });
    expect(crossTool.length).toBe(1);
    expect(crossTool[0]!.otherTool).toBe('redd');
    expect(formatEndpointConflictWarning(crossTool[0]!, 'en')).toContain(
      'host:10.0.0.10:27117',
    );
  });
});

describe('global-index: 索引读写、状态巡检与裸名回退', () => {
  test('upsertGlobalIndexEntry + queryGlobalInstances + findManifestInGlobalIndex', () => {
    const dir = makeTmp();
    const coddStateDir = join(dir, 'state', 'codd');
    const reddStateDir = join(dir, 'state', 'redd');
    const coddIndex = resolveGlobalIndexPath(coddStateDir);
    const reddIndex = resolveGlobalIndexPath(reddStateDir);

    const manifestA = join(dir, 'mongodb-shared.json');
    const lockA = join(dir, 'mongodb-shared.lock.json');
    writeFileSync(manifestA, '{}\n');
    writeFileSync(lockA, '{}\n');

    const lockMissingManifest = join(dir, 'mongodb-old.lock.json');
    writeFileSync(lockMissingManifest, '{}\n');

    upsertGlobalIndexEntry(coddIndex, 'codd', {
      fingerprint: 'aaaaaa111111',
      tool: 'codd',
      name: 'shared',
      mode: 'single',
      storage: 'local-lock',
      manifestPath: manifestA,
      lockPath: lockA,
      endpoints: [
        {
          hostKey: 'local',
          host: '127.0.0.1',
          bindIp: '127.0.0.1',
          networkMode: 'bridge',
          port: 27117,
          kind: 'data',
        },
      ],
      updatedAt: '2026-12-08T00:00:00.000Z',
    });

    upsertGlobalIndexEntry(coddIndex, 'codd', {
      fingerprint: 'bbbbbb222222',
      tool: 'codd',
      name: 'old',
      mode: 'single',
      storage: 'local-lock',
      manifestPath: join(dir, 'deleted.json'),
      lockPath: lockMissingManifest,
      endpoints: [],
      updatedAt: '2026-12-08T00:00:00.000Z',
    });

    const reddLock = join(dir, 'redis-shared.lock.json');
    writeFileSync(reddLock, '{}\n');
    upsertGlobalIndexEntry(reddIndex, 'redd', {
      fingerprint: 'cccccc333333',
      tool: 'redd',
      name: 'shared',
      mode: 'single',
      storage: 'local-lock',
      manifestPath: null,
      lockPath: reddLock,
      endpoints: [
        {
          hostKey: 'local',
          host: '127.0.0.1',
          bindIp: '127.0.0.1',
          networkMode: 'bridge',
          port: 27117,
          kind: 'data',
        },
      ],
      updatedAt: '2026-12-08T00:00:00.000Z',
    });

    const loaded = readGlobalIndex(coddIndex, 'codd');
    expect(Object.keys(loaded.entries)).toEqual([
      'aaaaaa111111',
      'bbbbbb222222',
    ]);

    const queried = queryGlobalInstances({
      tool: 'codd',
      stateDir: coddStateDir,
      peerStateDir: reddStateDir,
    });
    expect(queried.instances.map((i) => i.status)).toEqual([
      'manifest-missing',
      'active',
    ]);
    expect(queried.conflicts.length).toBe(1);
    expect(queried.conflicts[0]!.otherTool).toBe('redd');

    const found = findManifestInGlobalIndex(
      coddIndex,
      'codd',
      'mongodb-shared',
    );
    expect(found.kind).toBe('found');
    if (found.kind === 'found') expect(found.manifestPath).toBe(manifestA);
  });
});

describe('naming: 服务优先命名、前缀去重、4 级冲突推导与无参探测', () => {
  test('defaultManifestFileName 与 dedupeStackNameSegment 完整去重', () => {
    expect(defaultManifestFileName('codd', 'shared')).toBe(
      'mongodb-shared.json',
    );
    expect(defaultManifestFileName('codd', 'mongo')).toBe('mongodb.json');
    expect(defaultManifestFileName('codd', 'mongodb')).toBe('mongodb.json');
    expect(defaultManifestFileName('codd', 'mongodb-shared')).toBe(
      'mongodb-shared.json',
    );
    expect(defaultManifestFileName('codd', 'mongo-prod')).toBe(
      'mongodb-prod.json',
    );
    expect(defaultManifestFileName('redd', 'shared')).toBe('redis-shared.json');
    expect(defaultManifestFileName('redd', 'redis')).toBe('redis.json');
    expect(defaultManifestFileName('redd', 'redis-cache')).toBe(
      'redis-cache.json',
    );

    expect(dedupeStackNameSegment('mongo', 'mongo')).toBe('mongo');
    expect(dedupeStackNameSegment('mongo', 'mongodb-shared')).toBe(
      'mongo-shared',
    );
    expect(dedupeStackNameSegment('mongo', 'mongo-prod')).toBe('mongo-prod');
    expect(dedupeStackNameSegment('redis', 'redis-cache')).toBe('redis-cache');
    expect(formatScopedStackBase('mongo', 'mongodb-shared', 'a1b2c3')).toBe(
      'mongo-shared-a1b2c3',
    );
    expect(
      formatDefaultReleaseName('redis', 'redis-cache', '112233445566'),
    ).toBe('redis-cache-112233445566');
  });

  test('suggestConflictFileName 按 4 级优先级推导并自动避让已有文件', () => {
    const taken = new Set<string>(['mongodb-shared.json']);
    const exists = (f: string) => taken.has(f);

    const r1 = suggestConflictFileName({
      tool: 'codd',
      name: 'shared',
      targetDir: '/tmp',
      existing: { host: 'box1', memoryGb: 2, workload: 'balanced' },
      next: { host: 'woz', memoryGb: 4, workload: 'write-heavy' },
      exists,
    });
    expect(r1).toEqual({ fileName: 'mongodb-shared-woz.json', reason: 'host' });

    taken.add('mongodb-shared-woz.json');
    const r2 = suggestConflictFileName({
      tool: 'codd',
      name: 'shared',
      targetDir: '/tmp',
      existing: { host: 'box1', memoryGb: 2, workload: 'balanced' },
      next: { host: 'woz', memoryGb: 0.5, workload: 'write-heavy' },
      exists,
    });
    expect(r2).toEqual({
      fileName: 'mongodb-shared-512m.json',
      reason: 'memory',
    });

    const r3 = suggestConflictFileName({
      tool: 'codd',
      name: 'shared',
      targetDir: '/tmp',
      existing: { host: 'box1', memoryGb: 2, workload: 'balanced' },
      next: { host: 'box1', memoryGb: 2, workload: 'write-heavy' },
      exists,
    });
    expect(r3).toEqual({
      fileName: 'mongodb-shared-write-heavy.json',
      reason: 'workload',
    });

    const r4 = suggestConflictFileName({
      tool: 'codd',
      name: 'shared',
      targetDir: '/tmp',
      existing: { host: 'box1', memoryGb: 2, workload: 'balanced' },
      next: { host: 'box1', memoryGb: 2, workload: 'balanced' },
      exists,
    });
    expect(r4).toEqual({
      fileName: 'mongodb-shared-2.json',
      reason: 'sequence',
    });

    expect(
      extractConflictSummary({
        nodes: [{ sshTarget: 'ops@woz' }],
        hardware: { memoryGb: 8, workload: 'cache' },
      }),
    ).toEqual({ host: 'woz', memoryGb: 8, workload: 'cache' });
  });

  test('detectManifestsInDir 严格遵循优先级并排除 lock/schema/example 与符号链接', () => {
    const dir = makeTmp();
    writeFileSync(join(dir, 'mongodb-shared.lock.json'), '{}\n');
    writeFileSync(join(dir, 'mongodb-2c2g.example.json'), '{}\n');
    writeFileSync(join(dir, 'mongodb-custom.schema.json'), '{}\n');
    expect(detectManifestsInDir('codd', dir)).toEqual({ kind: 'none' });

    if (process.platform !== 'win32') {
      const ext = join(makeTmp(), 'ext.json');
      writeFileSync(ext, '{}\n');
      symlinkSync(ext, join(dir, 'mongodb-link.json'));
      expect(detectManifestsInDir('codd', dir)).toEqual({ kind: 'none' });
    }

    const single = join(dir, 'mongodb-shared.json');
    writeFileSync(single, '{}\n');
    expect(detectManifestsInDir('codd', dir)).toEqual({
      kind: 'single',
      fileName: 'mongodb-shared.json',
      filePath: single,
    });

    const second = join(dir, 'mongodb-analytics.json');
    writeFileSync(second, '{}\n');
    const multi = detectManifestsInDir('codd', dir);
    expect(multi.kind).toBe('multiple');
    if (multi.kind === 'multiple') {
      expect(multi.candidates.map((c) => c.fileName)).toEqual([
        'mongodb-analytics.json',
        'mongodb-shared.json',
      ]);
    }

    const exact = join(dir, 'mongodb.json');
    writeFileSync(exact, '{}\n');
    expect(detectManifestsInDir('codd', dir)).toEqual({
      kind: 'exact',
      fileName: 'mongodb.json',
      filePath: exact,
    });
  });
});

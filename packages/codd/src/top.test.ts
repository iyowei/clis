/**
 * `@iyowei/codd` `top` 引擎单元测试:
 * 覆盖清单+伴生锁只读解析、哨兵 JSON 解析、差分 QPS/延迟/驱逐速率、
 * 单应用连接预算阈值、$indexStats 死索引与膨胀比、以及英文零 CJK 契约。
 */
import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { computeAppPoolBudget } from './formulas.ts';
import {
  buildMongoIndexAudit,
  buildMongoTopSnapshot,
} from './top-collector.ts';
import { execWithStdin } from './top-exec.ts';
import { parseMongoSentinelJson } from './top-probe.ts';
import { createMongoTopSampler } from './top-sampler.ts';
import { MONGO_TOP_SENTINEL } from './top-scripts.ts';
import { loadMongoTopTarget } from './top-target.ts';
import {
  type MongoDeadIndexEntry,
  MongoTopError,
  type MongoTopRawIndexScan,
  type MongoTopRawTick,
  type MongoTopTarget,
} from './top-types.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

const makeDeadIdx = (
  name: string,
  overrides?: Partial<MongoDeadIndexEntry>,
): MongoDeadIndexEntry => ({
  db: 'world',
  collection: 'posts',
  name,
  keySpec: `{"${name}":1}`,
  ops: 0,
  since: '2026-12-01T00:00:00.000Z',
  sizeBytes: 65536,
  collectionObjects: 400,
  unique: false,
  ttl: false,
  partial: false,
  ...overrides,
});

const makeTarget = (): MongoTopTarget => ({
  deployId: 'single-shared',
  name: 'shared',
  mode: 'single',
  fingerprint: '8e278154a0d7',
  hostLabel: 'woz:17517',
  port: 17517,
  declaredApps: [
    { db: 'insight', user: 'insight' },
    { db: 'links', user: 'links' },
    { db: 'users', user: 'users' },
    { db: 'guide', user: 'guide' },
    { db: 'world', user: 'world' },
    { db: 'reactor', user: 'reactor' },
  ],
  sizing: {
    maxIncomingConnections: 100,
    wtCacheGb: 0.5,
    memoryLimitMb: 1536,
  },
  appPoolBudget: computeAppPoolBudget(100, 6, 'zh'),
  transport: {
    kind: 'uri',
    uri: 'mongodb://127.0.0.1:17517/admin',
    displayHost: '127.0.0.1:17517',
  },
});

const makeRawTick = (
  overrides?: Partial<MongoTopRawTick>,
): MongoTopRawTick => ({
  version: '9.0.8',
  host: 'mongo-8e278154a0d7:17517',
  uptimeSec: 3600,
  pid: 1,
  rsName: 'rs0',
  role: 'PRIMARY',
  connections: { current: 44, available: 56, active: 4, totalCreated: 1200 },
  wiredTiger: {
    usedBytes: 56 * 1024 * 1024,
    maxBytes: 512 * 1024 * 1024,
    dirtyBytes: 4 * 1024 * 1024,
    modifiedEvicted: 100,
    unmodifiedEvicted: 50,
    appThreadEvicted: 0,
    pagesRead: 200,
    pagesWritten: 100,
  },
  tickets: {
    source: 'queues.execution',
    read: { out: 1, available: 127, totalTickets: 128, queueLength: 0 },
    write: { out: 0, available: 128, totalTickets: 128, queueLength: 0 },
    globalLockQueue: { total: 0, readers: 0, writers: 0 },
  },
  oplog: {
    available: true,
    usedBytes: 128 * 1024 * 1024,
    maxBytes: 512 * 1024 * 1024,
    windowSeconds: 86_400,
    firstTs: '2026-12-12T00:00:00.000Z',
    lastTs: '2026-12-13T00:00:00.000Z',
  },
  opcounters: {
    insert: 100,
    query: 1000,
    update: 200,
    delete: 10,
    getmore: 50,
    command: 500,
  },
  opLatencies: {
    reads: { latencyMicros: 100_000, ops: 100 },
    writes: { latencyMicros: 50_000, ops: 25 },
    commands: { latencyMicros: 200_000, ops: 400 },
  },
  apps: [
    {
      appName: 'api.qipao.world',
      total: 11,
      active: 2,
      idle: 9,
      users: ['world'],
    },
    { appName: 'qipao.link', total: 15, active: 1, idle: 14, users: ['links'] },
    {
      appName: 'MongoDB Compass',
      total: 14,
      active: 1,
      idle: 13,
      users: ['root'],
    },
    {
      appName: 'id.qipao.world',
      total: 6,
      active: 0,
      idle: 6,
      users: ['users'],
    },
    { appName: '<unnamed>', total: 2, active: 0, idle: 2, users: ['root'] },
    { appName: 'codd-top', total: 1, active: 1, idle: 0, users: ['root'] },
  ],
  slowOps: [],
  ...overrides,
});

describe('codd top engine', () => {
  test('parseMongoSentinelJson ignores noisy preamble and extracts payload', () => {
    const noisy = `Current Mongosh Log ID: 123\n${MONGO_TOP_SENTINEL}{"version":"9.0.8"}\n`;
    expect(parseMongoSentinelJson<{ version: string }>(noisy)).toEqual({
      version: '9.0.8',
    });
    expect(() => parseMongoSentinelJson('no sentinel here', 'en')).toThrow(
      MongoTopError,
    );
  });

  test('buildMongoTopSnapshot computes delta QPS, latency, WT eviction rates and app budget statuses', () => {
    const target = makeTarget();
    const tick1 = makeRawTick();
    const tick2 = makeRawTick({
      wiredTiger: {
        ...tick1.wiredTiger,
        modifiedEvicted: 120,
        unmodifiedEvicted: 70,
        appThreadEvicted: 4,
        pagesRead: 240,
        pagesWritten: 120,
      },
      opcounters: {
        insert: 120,
        query: 1200,
        update: 240,
        delete: 14,
        getmore: 60,
        command: 600,
      },
      opLatencies: {
        reads: { latencyMicros: 300_000, ops: 200 },
        writes: { latencyMicros: 150_000, ops: 50 },
        commands: { latencyMicros: 300_000, ops: 500 },
      },
    });

    const snap = buildMongoTopSnapshot({
      target,
      rawTick: tick2,
      prevRawTick: tick1,
      prevTimestampMs: 1_700_000_000_000,
      nowMs: 1_700_000_002_000,
      durationMs: 42,
      locale: 'en',
    });

    expect(snap.connections.total).toBe(100);
    expect(snap.connections.usedPct).toBe(44);
    expect(snap.wiredTiger.usedPct).toBe(10.9);
    expect(snap.wiredTiger.modifiedEvictedPerSec).toBe(10);
    expect(snap.wiredTiger.appThreadEvictedPerSec).toBe(2);
    expect(snap.ops.isDelta).toBe(true);
    expect(snap.ops.queryPerSec).toBe(100);
    expect(snap.ops.insertPerSec).toBe(10);
    expect(snap.ops.updatePerSec).toBe(20);
    expect(snap.ops.readLatencyMs).toBe(2);
    expect(snap.ops.writeLatencyMs).toBe(4);
    expect(snap.ops.commandLatencyMs).toBe(1);

    // 6 apps on 100 conns => maxPoolSize=11 + 2 SDAM = 13 sockets budget
    expect(snap.appBudget?.recommendedMaxPoolSize).toBe(11);
    expect(snap.appBudget?.maxSocketsPerApp).toBe(13);

    const byName = new Map(snap.apps.map((a) => [a.appName, a]));
    expect(byName.get('qipao.link')?.budgetStatus).toBe('over'); // 15 > 13
    expect(byName.get('api.qipao.world')?.budgetStatus).toBe('warn'); // 11/13 = 84.6% >= 80%
    expect(byName.get('id.qipao.world')?.budgetStatus).toBe('ok'); // 6/13 = 46.2%
    expect(byName.get('codd-top')?.isSelfProbe).toBe(true);
    expect(byName.get('codd-top')?.budgetStatus).toBe('unknown');

    // English warnings must contain zero CJK and include actionable Compass hint
    expect(snap.warnings.length).toBeGreaterThanOrEqual(4);
    expect(
      snap.warnings.some((w) =>
        w.includes('maxPoolSize=4&maxIdleTimeMS=60000'),
      ),
    ).toBe(true);
    for (const w of snap.warnings) {
      expect(CJK_RE.test(w)).toBe(false);
    }
  });
});

describe('codd top index audit', () => {
  test('classifies structural/fresh/candidate zero-hit indexes and suppresses non-actionable alerts', () => {
    const rawScan: MongoTopRawIndexScan = {
      databases: [
        {
          db: 'world',
          collections: 5,
          objects: 1000,
          dataSizeBytes: 1_000_000,
          storageSizeBytes: 500_000,
          indexSizeBytes: 1_500_000,
          indexesTotal: 12,
          deadIndexes: [
            makeDeadIdx('expiresAt_ttl', { ttl: true, sizeBytes: 32768 }),
            makeDeadIdx('email_unique', { unique: true, sizeBytes: 131072 }),
            makeDeadIdx('fresh_idx', { since: '2026-12-10T18:00:00.000Z' }),
            makeDeadIdx('tiny_idx', { collectionObjects: 4, sizeBytes: 20480 }),
            makeDeadIdx('old_idx', { since: '2026-12-01T00:00:00.000Z' }),
          ],
        },
        {
          db: 'links',
          collections: 2,
          objects: 500,
          dataSizeBytes: 500_000,
          storageSizeBytes: 250_000,
          indexSizeBytes: 100_000,
          indexesTotal: 4,
          deadIndexes: [],
        },
      ],
    };

    const audit = buildMongoIndexAudit(
      rawScan,
      '2026-12-13T00:00:00.000Z',
      180,
    );
    expect(audit.totalDatabases).toBe(2);
    expect(audit.totalIndexes).toBe(16);
    expect(audit.totalDeadIndexes).toBe(5);
    expect(audit.actionableDeadIndexes).toBe(1);
    expect(audit.structuralZeroHitIndexes).toBe(2);
    expect(audit.freshZeroHitIndexes).toBe(2);
    expect(audit.overallIndexToDataRatio).toBe(1.07);
    expect(audit.databases[0]?.db).toBe('world');
    expect(audit.databases[0]?.actionableDeadIndexCount).toBe(1);
    expect(audit.databases[0]?.deadIndexes[0]?.name).toBe('old_idx');
    expect(audit.databases[0]?.deadIndexes[0]?.classification).toBe(
      'candidate',
    );
    expect(audit.databases[0]?.indexToDataRatio).toBe(1.5);

    const noActionAudit = buildMongoIndexAudit(
      {
        databases: [
          {
            ...rawScan.databases[0]!,
            deadIndexes: rawScan.databases[0]!.deadIndexes.filter(
              (i) => i.name !== 'old_idx',
            ),
          },
        ],
      },
      '2026-12-13T00:00:00.000Z',
      50,
    );
    expect(noActionAudit.totalDeadIndexes).toBe(4);
    expect(noActionAudit.actionableDeadIndexes).toBe(0);
    const quietSnap = buildMongoTopSnapshot({
      target: makeTarget(),
      rawTick: makeRawTick({ apps: [] }),
      nowMs: 1_700_000_000_000,
      durationMs: 10,
      indexAudit: noActionAudit,
      locale: 'en',
    });
    expect(quietSnap.warnings.some((w) => w.includes('$indexStats'))).toBe(
      false,
    );
  });
});

describe('codd top sampler & target loader', () => {
  test('createMongoTopSampler maintains delta baseline and caches index audits', async () => {
    let call = 0;
    const sampler = createMongoTopSampler(makeTarget(), {
      locale: 'en',
      executeTick: async () => {
        call += 1;
        return makeRawTick({
          opcounters: {
            insert: call * 10,
            query: call * 100,
            update: 0,
            delete: 0,
            getmore: 0,
            command: 0,
          },
        });
      },
      executeIndexScan: async () => ({
        databases: [
          {
            db: 'guide',
            collections: 1,
            objects: 10,
            dataSizeBytes: 1000,
            storageSizeBytes: 1000,
            indexSizeBytes: 2000,
            indexesTotal: 2,
            deadIndexes: [],
          },
        ],
      }),
    });

    const first = await sampler.sample({
      includeIndexes: true,
      awaitIndexes: true,
    });
    expect(first.ops.isDelta).toBe(false);
    expect(first.indexAudit?.totalDatabases).toBe(1);

    await new Promise((r) => setTimeout(r, 15));
    const second = await sampler.sample();
    expect(second.ops.isDelta).toBe(true);
    expect(second.ops.queryPerSec).toBeGreaterThan(0);
    expect(second.indexAudit?.totalDatabases).toBe(1);
    await sampler.close();
  });

  test('loadMongoTopTarget reads manifest + zero-secret companion lock read-only', () => {
    const dir = mkdtempSync(join(tmpdir(), 'codd-top-target-'));
    try {
      const manifestPath = join(dir, 'mongodb-shared.json');
      const lockPath = join(dir, 'mongodb-shared.lock.json');
      writeFileSync(
        manifestPath,
        JSON.stringify({
          mode: 'single',
          name: 'shared',
          port: 17517,
          hardware: {
            cpuCores: 2,
            memoryGb: 2,
            diskGb: 64,
            workload: 'read-heavy',
          },
          apps: [
            { db: 'world', user: 'world' },
            { db: 'links', user: 'links' },
          ],
          nodes: [
            {
              name: 'main',
              os: 'macos',
              bindIp: '127.0.0.1',
              host: '127.0.0.1',
              backupDir: '/Users/demo/srv/backups',
              sshTarget: 'woz',
            },
          ],
        }),
      );
      writeFileSync(
        lockPath,
        JSON.stringify({
          schemaVersion: 2,
          tool: 'codd',
          mode: 'single',
          name: 'shared',
          stackPrefix: 'mongo',
          fingerprint: '8e278154a0d7',
          targets: [
            {
              kind: 'podman',
              nodeName: 'main',
              os: 'macos',
              host: '127.0.0.1',
              bindIp: '127.0.0.1',
              networkMode: 'bridge',
              port: 17517,
              hostPort: 17517,
              bundleDirName: 'mongo-shared-8e278154a0d7',
              stackDir: '~/srv/stacks/mongo-shared-8e278154a0d7',
              backupDir: '/Users/demo/srv/backups/mongo-shared-8e278154a0d7',
              sshTarget: 'woz',
            },
          ],
          updatedAt: '2026-12-13T00:00:00.000Z',
          rootUsername: 'root',
          backupUsername: 'backup',
          primaryAppDb: 'world',
          provisionedApps: [
            { db: 'world', user: 'world' },
            { db: 'links', user: 'links' },
          ],
        }),
      );

      const target = loadMongoTopTarget({ manifestPath, locale: 'en' });
      expect(target.deployId).toBe('single-shared');
      expect(target.fingerprint).toBe('8e278154a0d7');
      expect(target.transport.kind).toBe('podman-ssh');
      if (target.transport.kind === 'podman-ssh') {
        expect(target.transport.containerName).toBe('mongo-8e278154a0d7');
        expect(target.transport.stackDir).toBe(
          '~/srv/stacks/mongo-shared-8e278154a0d7',
        );
        expect(target.transport.podmanBin).toBe('/opt/homebrew/bin/podman');
      }
      expect(target.appPoolBudget?.appCount).toBe(2);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('codd top probe runner hardening', () => {
  test('execWithStdin kills child and rejects when output exceeds maxOutputBytes', async () => {
    let caught: unknown;
    try {
      await execWithStdin({
        bin: process.execPath,
        args: ['-e', 'process.stdout.write("x".repeat(2 * 1024 * 1024))'],
        stdinData: '',
        timeoutMs: 10_000,
        maxOutputBytes: 1024 * 1024,
      });
    } catch (err) {
      caught = err;
    }
    expect(caught).toBeInstanceOf(Error);
    expect(String((caught as Error).message)).toContain('output exceeded');
  });
});

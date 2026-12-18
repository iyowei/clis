/**
 * `codd top` 采样器后台索引审计非阻塞回归测试。
 */
import { describe, expect, test } from 'bun:test';

import { createMongoTopSampler } from './top-sampler.ts';
import type {
  MongoTopRawIndexScan,
  MongoTopRawTick,
  MongoTopTarget,
} from './top-types.ts';

const makeTarget = (): MongoTopTarget => ({
  deployId: 'single-shared',
  name: 'shared',
  mode: 'single',
  fingerprint: '8e278154a0d7',
  hostLabel: 'woz:17517',
  port: 17517,
  declaredApps: [{ db: 'guide', user: 'guide' }],
  transport: {
    kind: 'uri',
    uri: 'mongodb://127.0.0.1:17517/admin',
    displayHost: '127.0.0.1:17517',
  },
});

const makeRawTick = (): MongoTopRawTick => ({
  version: '9.0.8',
  host: 'mongo:17517',
  uptimeSec: 3600,
  pid: 1,
  role: 'PRIMARY',
  connections: { current: 44, available: 56, active: 4, totalCreated: 1200 },
  wiredTiger: {
    usedBytes: 1024,
    maxBytes: 2048,
    dirtyBytes: 0,
    modifiedEvicted: 0,
    unmodifiedEvicted: 0,
    appThreadEvicted: 0,
    pagesRead: 0,
    pagesWritten: 0,
  },
  tickets: {
    source: 'queues.execution',
    read: { out: 0, available: 128, totalTickets: 128, queueLength: 0 },
    write: { out: 0, available: 128, totalTickets: 128, queueLength: 0 },
    globalLockQueue: { total: 0, readers: 0, writers: 0 },
  },
  oplog: { available: false, usedBytes: 0, maxBytes: 0, windowSeconds: 0 },
  opcounters: {
    insert: 0,
    query: 0,
    update: 0,
    delete: 0,
    getmore: 0,
    command: 0,
  },
  opLatencies: {
    reads: { latencyMicros: 0, ops: 0 },
    writes: { latencyMicros: 0, ops: 0 },
    commands: { latencyMicros: 0, ops: 0 },
  },
  apps: [],
  slowOps: [],
});

describe('codd top sampler async index audit', () => {
  test('includeIndexes 扫描后台执行不阻塞主 tick, 完成后通过回调与下一帧反映', async () => {
    let resolveScan: ((v: MongoTopRawIndexScan) => void) | undefined;
    const updates: number[] = [];
    const sampler = createMongoTopSampler(makeTarget(), {
      locale: 'en',
      executeTick: async () => makeRawTick(),
      executeIndexScan: () =>
        new Promise<MongoTopRawIndexScan>((r) => {
          resolveScan = r;
        }),
      onIndexAuditUpdated: (audit) => updates.push(audit.totalDatabases),
    });
    const first = await sampler.sample({ includeIndexes: true });
    expect(first.indexAudit).toBeUndefined();
    expect(updates).toEqual([]);
    resolveScan!({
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
    });
    await new Promise((r) => setTimeout(r, 0));
    expect(updates).toEqual([1]);
    const second = await sampler.sample();
    expect(second.indexAudit?.totalDatabases).toBe(1);
    await sampler.close();
  });
});

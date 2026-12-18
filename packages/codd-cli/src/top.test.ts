/**
 * `@iyowei/codd-cli` `codd top` 参数解析、双语帮助宽度与终端渲染单元测试。
 */
import { describe, expect, test } from 'bun:test';

import { displayWidth, stripAnsi } from '@iyowei/cli-tty';
import type { MongoTopSnapshot } from '@iyowei/codd';

import { CliArgError, parseCliArgs } from './args.ts';
import { parseCoddTopArgs, printCoddTopUsage } from './top-args.ts';
import { renderMongoTopFrame } from './top-render.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const ESC = String.fromCharCode(0x1b);
const SGR_RE = new RegExp(`${ESC}\\[[0-9;]*m`, 'g');
const hasForbiddenControl = (text: string): boolean => {
  for (const ch of text) {
    const code = ch.codePointAt(0) ?? 0;
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
};

const makeSnapshot = (): MongoTopSnapshot => ({
  collectedAt: '2026-12-13T12:00:00.000Z',
  durationMs: 38,
  target: {
    deployId: 'single-shared',
    name: 'shared',
    hostLabel: 'woz:17517',
    port: 17517,
    mode: 'single',
    fingerprint: '8e278154a0d7',
  },
  server: {
    version: '9.0.8',
    host: 'mongo-8e278154a0d7:17517',
    uptimeSec: 90_000,
    pid: 1,
    rsName: 'rs0',
    role: 'PRIMARY',
  },
  connections: {
    current: 44,
    available: 56,
    total: 100,
    usedPct: 44,
    active: 4,
    totalCreated: 500,
  },
  wiredTiger: {
    usedBytes: 56 * 1024 * 1024,
    maxBytes: 512 * 1024 * 1024,
    usedPct: 10.9,
    dirtyBytes: 2 * 1024 * 1024,
    dirtyPct: 0.39,
    modifiedEvictedTotal: 10,
    unmodifiedEvictedTotal: 5,
    appThreadEvictedTotal: 0,
    modifiedEvictedPerSec: 0,
    unmodifiedEvictedPerSec: 0,
    appThreadEvictedPerSec: 0,
    pagesReadPerSec: 1.5,
    pagesWrittenPerSec: 0.5,
  },
  tickets: {
    source: 'queues.execution',
    read: { out: 1, available: 127, totalTickets: 128, queueLength: 0 },
    write: { out: 0, available: 128, totalTickets: 128, queueLength: 0 },
    globalLockQueue: { total: 0, readers: 0, writers: 0 },
  },
  oplog: {
    available: true,
    rsName: 'rs0',
    role: 'PRIMARY',
    usedBytes: 64 * 1024 * 1024,
    maxBytes: 512 * 1024 * 1024,
    usedPct: 12.5,
    windowSeconds: 72_000,
  },
  ops: {
    insertPerSec: 5,
    queryPerSec: 80,
    updatePerSec: 12,
    deletePerSec: 1,
    getmorePerSec: 2,
    commandPerSec: 20,
    totalPerSec: 120,
    readLatencyMs: 1.2,
    writeLatencyMs: 2.5,
    commandLatencyMs: 0.4,
    isDelta: true,
  },
  appBudget: {
    maxIncomingConnections: 100,
    appCount: 6,
    reservedSystemConnections: 20,
    sdamConnectionsPerApp: 2,
    recommendedMaxPoolSize: 11,
    maxSocketsPerApp: 13,
  },
  apps: [
    {
      appName: 'api.qipao.world',
      isUnnamed: false,
      isSelfProbe: false,
      total: 10,
      active: 1,
      idle: 9,
      users: ['world'],
      budgetMaxPoolSize: 11,
      budgetMaxSockets: 13,
      budgetUsedPct: 76.9,
      budgetStatus: 'ok',
    },
    {
      appName: 'qipao.link',
      isUnnamed: false,
      isSelfProbe: false,
      total: 15,
      active: 2,
      idle: 13,
      users: ['links'],
      budgetMaxPoolSize: 11,
      budgetMaxSockets: 13,
      budgetUsedPct: 115.4,
      budgetStatus: 'over',
    },
  ],
  slowOps: [
    {
      opid: '99',
      appName: 'api.qipao.world',
      ns: 'world.posts',
      op: 'query',
      secsRunning: 2,
      microsecsRunning: 2_000_000,
      planSummary: 'COLLSCAN',
      isCollscan: true,
      waitingForLock: false,
      desc: 'conn99',
    },
  ],
  indexAudit: {
    scannedAt: '2026-12-13T12:00:00.000Z',
    durationMs: 120,
    totalDatabases: 1,
    totalIndexes: 8,
    totalDeadIndexes: 1,
    actionableDeadIndexes: 1,
    structuralZeroHitIndexes: 0,
    freshZeroHitIndexes: 0,
    totalDataBytes: 1_000_000,
    totalIndexBytes: 2_000_000,
    overallIndexToDataRatio: 2,
    databases: [
      {
        db: 'world',
        collections: 4,
        objects: 500,
        dataSizeBytes: 1_000_000,
        storageSizeBytes: 500_000,
        indexSizeBytes: 2_000_000,
        indexToDataRatio: 2,
        indexesTotal: 8,
        deadIndexCount: 1,
        actionableDeadIndexCount: 1,
        deadIndexes: [
          {
            db: 'world',
            collection: 'posts',
            name: 'unused_idx',
            keySpec: '{"legacy":1}',
            ops: 0,
            sizeBytes: 32_768,
            unique: false,
            ttl: false,
            partial: false,
            classification: 'candidate',
          },
        ],
      },
    ],
  },
  warnings: ["App 'qipao.link' exceeds pool budget: 15 > 13"],
});

describe('codd top args & help', () => {
  test('parseCliArgs routes leading top subcommand and peels --json', () => {
    const parsed = parseCliArgs([
      'top',
      'mongodb-shared.json',
      '--once',
      '--include-indexes',
      '--json',
    ]);
    expect(parsed.top).toBe(true);
    expect(parsed.json).toBe(true);
    expect(parsed.topArgs).toEqual([
      'mongodb-shared.json',
      '--once',
      '--include-indexes',
    ]);
  });

  test('parseCoddTopArgs validates options and rejects conflicts', () => {
    const ok = parseCoddTopArgs(
      ['mongodb-shared.json', '-n', '5', '--include-indexes', '--tab', '3'],
      'en',
      false,
    );
    expect(ok.manifestPath).toBe('mongodb-shared.json');
    expect(ok.intervalSec).toBe(5);
    expect(ok.includeIndexes).toBe(true);
    expect(ok.tab).toBe(3);

    expect(() => parseCoddTopArgs(['--interval', '0'], 'en', false)).toThrow(
      CliArgError,
    );
    expect(() =>
      parseCoddTopArgs(
        ['app.json', '--uri', 'mongodb://127.0.0.1'],
        'en',
        false,
      ),
    ).toThrow(CliArgError);
  });

  test('printCoddTopUsage fits <= 80 columns in both zh and en with zero CJK in en', () => {
    const desc = Object.getOwnPropertyDescriptor(process.stdout, 'columns');
    const origLog = console.log;
    try {
      for (const columns of [80, 120]) {
        Object.defineProperty(process.stdout, 'columns', {
          value: columns,
          configurable: true,
        });
        for (const loc of ['zh', 'en'] as const) {
          const lines: string[] = [];
          console.log = (...args: unknown[]) => {
            lines.push(stripAnsi(args.map(String).join(' ')));
          };
          try {
            printCoddTopUsage(loc);
          } finally {
            console.log = origLog;
          }
          const joined = lines.join('\n');
          if (loc === 'en') expect(CJK_RE.test(joined)).toBe(false);
          for (const line of lines) {
            expect(displayWidth(line)).toBeLessThanOrEqual(80);
          }
        }
      }
    } finally {
      console.log = origLog;
      if (desc) Object.defineProperty(process.stdout, 'columns', desc);
      else Reflect.deleteProperty(process.stdout, 'columns');
    }
  });
});

describe('codd top renderer', () => {
  test('renderMongoTopFrame renders gauges, app budget, COLLSCAN and dead indexes with zero CJK in en', () => {
    const snap = makeSnapshot();
    const onceFrame = stripAnsi(
      renderMongoTopFrame({
        snapshot: snap,
        tab: 1,
        paused: false,
        intervalSec: 2,
        locale: 'en',
        cols: 100,
        isLive: false,
      }),
    );
    expect(CJK_RE.test(onceFrame)).toBe(false);
    expect(onceFrame).toContain('44/100');
    expect(onceFrame).toContain('WT Cache');
    expect(onceFrame).toContain('Tickets');
    expect(onceFrame).toContain('Oplog');
    expect(onceFrame).toContain('120.0/s');
    expect(onceFrame).toContain('qipao.link');
    expect(onceFrame).toContain('OVER');
    expect(onceFrame).toContain('COLLSCAN');
    expect(onceFrame).toContain('unused_idx');

    const liveTab3 = stripAnsi(
      renderMongoTopFrame({
        snapshot: snap,
        tab: 3,
        paused: true,
        intervalSec: 2,
        locale: 'en',
        cols: 100,
        isLive: true,
      }),
    );
    expect(CJK_RE.test(liveTab3)).toBe(false);
    expect(liveTab3).toContain('[PAUSED]');
    expect(liveTab3).toContain('unused_idx');
    expect(liveTab3).toContain('[q] Quit');
  });

  test('renderMongoTopFrame neutralizes terminal escape injection from server-controlled fields', () => {
    const osc52 = '\x1b]52;c;cHduZWQ=\x07spoof';
    const bidi = '\u202e';
    const snap = makeSnapshot();
    snap.target.deployId = `single-${osc52}`;
    snap.target.hostLabel = `host${osc52}`;
    snap.server.version = `9.0${osc52}`;
    snap.server.rsName = `rs0${osc52}`;
    snap.server.role = `PRIMARY\x1b[31m`;
    snap.apps[0] = {
      ...snap.apps[0]!,
      appName: `api${osc52}${bidi}`,
      users: [`world${osc52}`],
    };
    snap.slowOps[0] = {
      ...snap.slowOps[0]!,
      appName: `api${osc52}`,
      ns: `w${osc52}`,
      op: `query${osc52}`,
      planSummary: `COLLSCAN${osc52}`,
      desc: `d${osc52}`,
    };
    const db = snap.indexAudit!.databases[0]!;
    db.db = `w${osc52}`;
    db.deadIndexes[0] = {
      ...db.deadIndexes[0]!,
      db: `w${osc52}`,
      collection: `p${osc52}`,
      name: `idx${osc52}`,
    };
    snap.warnings = [`warn${osc52}`];

    for (const tab of [1, 2, 3] as const) {
      for (const isLive of [true, false]) {
        const frame = renderMongoTopFrame({
          snapshot: snap,
          tab,
          paused: false,
          intervalSec: 2,
          locale: 'en',
          cols: 120,
          isLive,
          lastError: `err${osc52}`,
        });
        expect(frame).not.toContain(']52;');
        expect(frame).not.toContain('\x1b]52');
        expect(frame).not.toContain(bidi);
        // 仅允许 palette 自身生成的 SGR 序列 (ESC[...m)
        const withoutOwnSgr = frame.replace(SGR_RE, '');
        for (const line of withoutOwnSgr.split('\n')) {
          expect(hasForbiddenControl(line)).toBe(false);
        }
        expect(withoutOwnSgr).toContain('spoof');
      }
    }
  });
});

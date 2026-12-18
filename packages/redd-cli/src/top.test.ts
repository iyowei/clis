/**
 * `@iyowei/redd-cli` `redd top` 参数解析、双语帮助宽度与终端渲染单元测试。
 */
import { describe, expect, test } from 'bun:test';

import { displayWidth, stripAnsi } from '@iyowei/cli-tty';
import type { RedisTopSnapshot } from '@iyowei/redd';

import { CliArgError, parseCliArgs } from './args.ts';
import { parseReddTopArgs, printReddTopUsage } from './top-args.ts';
import { renderRedisTopFrame } from './top-render.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

const makeSnapshot = (): RedisTopSnapshot => ({
  collectedAt: '2026-12-13T12:00:00.000Z',
  durationMs: 22,
  target: {
    deployId: 'single-shared',
    name: 'shared',
    hostLabel: 'woz:25317',
    port: 25317,
    mode: 'single',
    fingerprint: '947ab11d5ed3',
    persistence: 'memory-only',
  },
  server: {
    version: '8.12.1',
    mode: 'standalone',
    uptimeSec: 444_997,
    pid: 1,
    hz: 10,
    ioThreadsActive: 0,
  },
  memory: {
    usedBytes: 12 * 1024 * 1024,
    rssBytes: 18 * 1024 * 1024,
    peakBytes: 15 * 1024 * 1024,
    maxBytes: 512 * 1024 * 1024,
    usedPct: 2.3,
    maxmemoryPolicy: 'allkeys-lru',
    fragRatio: 1.5,
    allocatorFragRatio: 1.1,
    fragBytes: 6 * 1024 * 1024,
  },
  stats: {
    opsPerSec: 120,
    inputKbps: 12.5,
    outputKbps: 48.2,
    keyspaceHits: 950,
    keyspaceMisses: 50,
    cumulativeHitRatePct: 95,
    intervalHitRatePct: 97.5,
    intervalLookups: 40,
    evictedKeysTotal: 0,
    evictedKeysPerSec: 0,
    expiredKeysTotal: 200,
    expiredKeysPerSec: 1.5,
    rejectedConnections: 0,
    totalCommandsProcessed: 99_000,
    isDelta: true,
  },
  clients: {
    connected: 11,
    maxclients: 2000,
    usedPct: 0.6,
    blocked: 0,
    pubsub: 5,
    tracking: 0,
  },
  persistence: {
    aofEnabled: false,
    rdbLastBgsaveStatus: 'ok',
    rdbChangesSinceLastSave: 0,
    role: 'master',
    connectedSlaves: 0,
  },
  keyspace: [{ db: 'db0', keys: 1234, expires: 567, avgTtlMs: 60_000 }],
  aclUsers: [
    {
      user: 'links',
      appName: 'links',
      keyPrefix: 'links',
      isSystem: false,
      total: 3,
      normal: 2,
      pubsub: 1,
      maxIdleSec: 12,
      totalMemBytes: 12_288,
    },
  ],
  pubsubChannels: [
    { channel: 'users:auth:revoked', subscribers: 4 },
    { channel: 'links:cache:purge', subscribers: 1 },
  ],
  commandStats: [
    {
      command: 'get',
      calls: 1000,
      callsPerSec: 45,
      usec: 20_000,
      usecPerCall: 20,
      intervalUsecPerCall: 18.5,
    },
  ],
  slowlog: [
    {
      id: 1,
      timestampSec: 1_700_000_000,
      durationMicros: 12_500,
      command: 'SCAN 0 COUNT 5000',
      clientAddr: '10.0.0.2:44321',
      clientName: '',
    },
  ],
  warnings: ['Slowlog entry >=10ms: 12.5ms (SCAN 0 COUNT 5000)'],
});

describe('redd top args & help', () => {
  test('parseCliArgs routes leading top subcommand and peels --json', () => {
    const parsed = parseCliArgs([
      'top',
      'redis-shared.json',
      '--once',
      '--json',
    ]);
    expect(parsed.top).toBe(true);
    expect(parsed.json).toBe(true);
    expect(parsed.topArgs).toEqual(['redis-shared.json', '--once']);
  });

  test('parseReddTopArgs validates options and rejects conflicts', () => {
    const ok = parseReddTopArgs(
      ['redis-shared.json', '-n', '3', '--tab', '2'],
      'en',
      false,
    );
    expect(ok.manifestPath).toBe('redis-shared.json');
    expect(ok.intervalSec).toBe(3);
    expect(ok.tab).toBe(2);

    expect(() => parseReddTopArgs(['--interval', '0.1'], 'en', false)).toThrow(
      CliArgError,
    );
    expect(() =>
      parseReddTopArgs(
        ['redis.json', '--uri', 'redis://127.0.0.1'],
        'en',
        false,
      ),
    ).toThrow(CliArgError);
  });

  test('printReddTopUsage fits <= 80 columns in both zh and en with zero CJK in en', () => {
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
            printReddTopUsage(loc);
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

describe('redd top renderer', () => {
  test('renderRedisTopFrame renders memory, hit rate, ACL, Pub/Sub, cmd stats and slowlog with zero CJK in en', () => {
    const snap = makeSnapshot();
    const onceFrame = stripAnsi(
      renderRedisTopFrame({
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
    expect(onceFrame).toContain('12.0 MiB / 512.0 MiB');
    expect(onceFrame).toContain('11/2000');
    expect(onceFrame).toContain('95.0%');
    expect(onceFrame).toContain('users:auth:revoked');
    expect(onceFrame).toContain('SCAN 0 COUNT 5000');
    expect(onceFrame).toContain('db0');

    const liveTab2 = stripAnsi(
      renderRedisTopFrame({
        snapshot: snap,
        tab: 2,
        paused: true,
        intervalSec: 2,
        locale: 'en',
        cols: 100,
        isLive: true,
      }),
    );
    expect(CJK_RE.test(liveTab2)).toBe(false);
    expect(liveTab2).toContain('[PAUSED]');
    expect(liveTab2).toContain('45.0/s');
    expect(liveTab2).toContain('[q] Quit');
  });
});

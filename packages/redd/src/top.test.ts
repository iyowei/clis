/**
 * `@iyowei/redd` `top` 引擎单元测试:
 * 覆盖 INFO/CLIENT LIST/PUBSUB/SLOWLOG/RESP2 解析、凭据脱敏、
 * 差分命中率/驱逐速率/命令耗时、ACL 用户分组、清单+锁只读加载及英文零 CJK。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { type AddressInfo, type Socket, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  buildRedisTopSnapshot,
  createRedisTopSampler,
} from './top-collector.ts';
import { runReddExec } from './top-exec.ts';
import {
  parseRedisClientList,
  parseRedisInfo,
  parseRedisPubsubNumsub,
  parseRedisSlowlogText,
  redactRedisSecrets,
} from './top-parser.ts';
import {
  CONTAINER_PROBE_PUBSUB_BATCH_SIZE,
  CONTAINER_PROBE_SCRIPT,
  parseReddProbeOutput,
} from './top-probe.ts';
import {
  MAX_RESP_BUFFER_BYTES,
  probeRedisOverTcp,
  tryParseRespValue,
} from './top-resp.ts';
import { loadRedisTopTarget } from './top-target.ts';
import { type RedisTopRawSample, type RedisTopTarget } from './top-types.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const onSocketError = (): void => {};

const makeTarget = (): RedisTopTarget => ({
  deployId: 'single-shared',
  name: 'shared',
  mode: 'single',
  fingerprint: '947ab11d5ed3',
  persistence: 'memory-only',
  hostLabel: 'woz:25317',
  port: 25317,
  declaredApps: [
    { name: 'links', user: 'links', keyPrefix: 'links' },
    { name: 'users', user: 'users', keyPrefix: 'users' },
  ],
  systemUsers: ['default', 'admin', 'probe', 'backup', 'repl', 'sentinel'],
  sizing: { maxmemoryMb: 512, maxclients: 2000 },
  transport: {
    kind: 'tcp',
    host: '127.0.0.1',
    port: 25317,
    displayHost: '127.0.0.1:25317',
  },
});

const SAMPLE_INFO = `# Server
redis_version:8.12.1
redis_mode:standalone
uptime_in_seconds:444997
process_id:1
hz:10
io_threads_active:0
# Clients
connected_clients:11
maxclients:2000
blocked_clients:0
pubsub_clients:5
tracking_clients:0
# Memory
used_memory:104857600
used_memory_rss:157286400
used_memory_peak:125829120
maxmemory:536870912
maxmemory_policy:allkeys-lru
mem_fragmentation_ratio:1.50
allocator_frag_ratio:1.12
mem_fragmentation_bytes:52428800
# Stats
instantaneous_ops_per_sec:120
instantaneous_input_kbps:12.5
instantaneous_output_kbps:48.2
keyspace_hits:900
keyspace_misses:100
evicted_keys:10
expired_keys:200
rejected_connections:0
total_commands_processed:5000
# Commandstats
cmdstat_get:calls=800,usec=16000,usec_per_call=20.00
cmdstat_set:calls=200,usec=6000,usec_per_call=30.00
# Persistence
aof_enabled:0
rdb_last_bgsave_status:ok
rdb_changes_since_last_save:0
# Replication
role:master
connected_slaves:0
# Keyspace
db0:keys=1234,expires=567,avg_ttl=60000
`;

describe('redd top parsers & RESP2', () => {
  test('parses INFO, CLIENT LIST, PUBSUB NUMSUB, SLOWLOG and redacts secrets', () => {
    const info = parseRedisInfo(SAMPLE_INFO);
    expect(info.kv.redis_version).toBe('8.12.1');
    expect(info.commandStats.length).toBe(2);
    expect(info.keyspace[0]).toEqual({
      db: 'db0',
      keys: 1234,
      expires: 567,
      avgTtlMs: 60000,
    });

    const clients = parseRedisClientList(
      'id=1 addr=10.0.0.2:1234 user=links flags=N sub=0 psub=0 idle=3 cmd=get tot-mem=2048\n' +
        'id=2 addr=10.0.0.2:1235 user=links flags=P sub=1 psub=0 idle=10 cmd=subscribe tot-mem=4096\n',
    );
    expect(clients.length).toBe(2);
    expect(clients[1]?.flags).toBe('P');

    const channels = parseRedisPubsubNumsub(
      'links:cache:purge\n1\nusers:auth:revoked\n4\n',
    );
    expect(channels[0]).toEqual({
      channel: 'users:auth:revoked',
      subscribers: 4,
    });

    const slow = parseRedisSlowlogText(
      [
        '1) 1) (integer) 42',
        '   2) (integer) 1700000000',
        '   3) (integer) 15200',
        '   4) 1) "KEYS"',
        '      2) "users:*"',
        '   5) "127.0.0.1:50000"',
        '   6) "app1"',
        '2) 1) (integer) 43',
        '   2) (integer) 1700000001',
        '   3) (integer) 12000',
        '   4) 1) "AUTH"',
        '      2) "admin"',
        '      3) "supersecret123"',
        '   5) "127.0.0.1:50001"',
        '   6) ""',
      ].join('\n'),
    );
    expect(slow.length).toBe(2);
    expect(slow[0]?.command).toBe('KEYS users:*');
    expect(slow[1]?.command).toBe('AUTH admin <redacted>');
    expect(slow[1]?.command).not.toContain('supersecret123');

    expect(
      redactRedisSecrets('failed redis://admin:s3cr3t@127.0.0.1:25317', [
        's3cr3t',
      ]),
    ).toBe('failed redis://admin:***@127.0.0.1:25317');
  });

  test('tryParseRespValue parses nested RESP2 arrays and waits on partial buffers', () => {
    const buf = Buffer.from('*2\r\n$3\r\nfoo\r\n:42\r\n', 'utf8');
    const partial = tryParseRespValue(buf.subarray(0, 8), 0);
    expect(partial.ok).toBe(false);
    const full = tryParseRespValue(buf, 0);
    expect(full.ok).toBe(true);
    expect(full.value).toEqual(['foo', 42]);
  });

  test('RESP/TCP/exec enforce depth, malformed header and output size limits', async () => {
    const cases: Array<[string, string]> = [
      ['*1\r\n'.repeat(5000), 'depth'],
      ['$abc\r\n', 'bulk'],
      ['*xyz\r\n', 'array'],
      [':nope\r\n', 'integer'],
      [`$${String(MAX_RESP_BUFFER_BYTES + 1)}\r\n`, 'exceeds'],
    ];
    for (const [raw, msg] of cases)
      expect(tryParseRespValue(Buffer.from(raw), 0).error).toContain(msg);
    const server = createServer((socket: Socket): void => {
      socket.on('error', onSocketError);
      socket.write(Buffer.alloc(MAX_RESP_BUFFER_BYTES + 4096, 0x78));
    });
    await new Promise<void>((r) => server.listen(0, '127.0.0.1', r));
    const port = (server.address() as AddressInfo).port;
    await expect(
      probeRedisOverTcp({ host: '127.0.0.1', port, timeoutMs: 5_000 }),
    ).rejects.toThrow('size limit');
    await new Promise<void>((r) => server.close(() => r()));
    const script = 'process.stdout.write("x".repeat(2 * 1024 * 1024))';
    await expect(
      runReddExec({
        bin: process.execPath,
        args: ['-e', script],
        timeoutMs: 10_000,
        maxOutputBytes: 1024 * 1024,
      }),
    ).rejects.toThrow('output exceeded');
  });

  test('container probe batches PUBSUB NUMSUB with safe arbitrary channel names', () => {
    if (process.platform === 'win32') return;
    const dir = mkdtempSync(join(tmpdir(), 'redd-probe-batch-'));
    try {
      const channels = ['plain', 'a b', '$H', '-x', "'q'", '`b`', 'a;|*?'];
      const total = CONTAINER_PROBE_PUBSUB_BATCH_SIZE * 2 + 5;
      for (let i = channels.length; i < total; i += 1)
        channels.push(`ch:${String(i)}`);
      const channelsFile = join(dir, 'channels.txt');
      writeFileSync(channelsFile, `${channels.join('\n')}\n`, 'utf8');
      const fakeCli = join(dir, 'redis-cli');
      writeFileSync(
        fakeCli,
        '#!/bin/sh\nwhile [ $# -gt 0 ] && [ "$1" != PUBSUB ]; do shift; done\nif [ $# -gt 0 ]; then shift; fi\nif [ "${1:-}" = CHANNELS ]; then cat "$FAKE_CHANNELS_FILE"; elif [ "${1:-}" = NUMSUB ]; then shift; echo __B__; printf "%s\\n" "$@"; fi\n',
        'utf8',
      );
      chmodSync(fakeCli, 0o755);
      const env = {
        ...process.env,
        PATH: `${dir}:${process.env.PATH ?? ''}`,
        REDISCLI_AUTH: 'p',
        FAKE_CHANNELS_FILE: channelsFile,
      };
      const res = spawnSync(
        'sh',
        ['-eu', '-c', CONTAINER_PROBE_SCRIPT, '_', '6379', 'admin'],
        { encoding: 'utf8', timeout: 10_000, env },
      );
      expect(res.status).toBe(0);
      const pub =
        (res.stdout ?? '').split('===REDD_TOP_SECTION:PUBSUB===\n')[1] ?? '';
      const body = (
        pub.split('===REDD_TOP_SECTION:SLOWLOG===')[0] ?? ''
      ).trimEnd();
      const batches = body
        .split('__B__\n')
        .slice(1)
        .map((b) => b.trimEnd().split('\n'));
      expect(batches.map((b) => b.length)).toEqual([200, 200, total - 400]);
      expect(batches.flat()).toEqual(channels);
      expect(CONTAINER_PROBE_SCRIPT).not.toContain('PUBSUB NUMSUB "$ch"');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  test('parseReddProbeOutput parses sectioned sentinel output', () => {
    const raw = [
      '===REDD_TOP_SECTION:INFO===',
      SAMPLE_INFO,
      '===REDD_TOP_SECTION:CLIENTS===',
      'id=1 addr=10.0.0.1:10 user=users flags=N sub=0 idle=1 cmd=get tot-mem=1024',
      '===REDD_TOP_SECTION:PUBSUB===',
      'users:auth:revoked',
      '4',
      '===REDD_TOP_SECTION:SLOWLOG===',
      '===REDD_TOP_SECTION:END===',
    ].join('\n');
    const parsed = parseReddProbeOutput(raw, 'en');
    expect(parsed.info.redis_version).toBe('8.12.1');
    expect(parsed.clients.length).toBe(1);
    expect(parsed.pubsubChannels[0]?.subscribers).toBe(4);
  });
});

describe('redd top collector & target loader', () => {
  test('buildRedisTopSnapshot computes delta hit rate, eviction rate, cmd QPS and zero-CJK English warnings', () => {
    const target = makeTarget();
    const parsed = parseRedisInfo(SAMPLE_INFO);
    const raw1: RedisTopRawSample = {
      info: { ...parsed.kv },
      commandStats: parsed.commandStats,
      keyspace: parsed.keyspace,
      clients: [
        {
          id: '1',
          addr: '10.0.0.2:1',
          user: 'links',
          flags: 'N',
          sub: 0,
          psub: 0,
          ssub: 0,
          idle: 2,
          cmd: 'get',
          totMem: 2048,
        },
        {
          id: '2',
          addr: '10.0.0.2:2',
          user: 'links',
          flags: 'P',
          sub: 1,
          psub: 0,
          ssub: 0,
          idle: 5,
          cmd: 'subscribe',
          totMem: 4096,
        },
        {
          id: '3',
          addr: '10.0.0.1:3',
          user: 'admin',
          flags: 'N',
          sub: 0,
          psub: 0,
          ssub: 0,
          idle: 0,
          cmd: 'info',
          totMem: 1024,
        },
      ],
      pubsubChannels: [{ channel: 'links:cache:purge', subscribers: 1 }],
      slowlog: [],
    };
    const raw2: RedisTopRawSample = {
      ...raw1,
      info: {
        ...raw1.info,
        keyspace_hits: '960',
        keyspace_misses: '140',
        evicted_keys: '14',
        expired_keys: '210',
      },
      commandStats: [
        { command: 'get', calls: 900, usec: 21_000, usecPerCall: 23.33 },
        { command: 'set', calls: 220, usec: 6_800, usecPerCall: 30.91 },
      ],
    };

    const snap = buildRedisTopSnapshot({
      target,
      raw: raw2,
      prevRaw: raw1,
      prevTimestampMs: 1_700_000_000_000,
      nowMs: 1_700_000_002_000,
      durationMs: 25,
      locale: 'en',
    });

    expect(snap.memory.usedPct).toBe(19.5);
    expect(snap.stats.isDelta).toBe(true);
    expect(snap.stats.intervalHitRatePct).toBe(60); // 60 / (60+40)
    expect(snap.stats.intervalLookups).toBe(100);
    expect(snap.stats.evictedKeysPerSec).toBe(2);
    expect(snap.commandStats[0]?.command).toBe('get');
    expect(snap.commandStats[0]?.callsPerSec).toBe(50);
    expect(snap.commandStats[0]?.intervalUsecPerCall).toBe(50); // 5000 / 100
    expect(snap.aclUsers[0]?.user).toBe('links');
    expect(snap.aclUsers[0]?.normal).toBe(1);
    expect(snap.aclUsers[0]?.pubsub).toBe(1);
    expect(snap.aclUsers[0]?.keyPrefix).toBe('links');

    expect(snap.warnings.length).toBeGreaterThanOrEqual(2);
    expect(snap.warnings.some((w) => w.includes('hit rate'))).toBe(true);
    for (const w of snap.warnings) {
      expect(CJK_RE.test(w)).toBe(false);
    }

    // Low-sample cold lookups (<20) must NOT fire a false low hit-rate warning
    const quietRaw2: RedisTopRawSample = {
      ...raw1,
      info: {
        ...raw1.info,
        keyspace_hits: '900',
        keyspace_misses: '101',
        evicted_keys: '10',
      },
    };
    const quietSnap = buildRedisTopSnapshot({
      target,
      raw: quietRaw2,
      prevRaw: raw1,
      prevTimestampMs: 1_700_000_000_000,
      nowMs: 1_700_000_015_000,
      durationMs: 12,
      locale: 'en',
    });
    expect(quietSnap.stats.intervalHitRatePct).toBe(0);
    expect(quietSnap.stats.intervalLookups).toBe(1);
    expect(quietSnap.warnings.some((w) => w.includes('hit rate'))).toBe(false);
  });

  test('createRedisTopSampler & loadRedisTopTarget read manifest + lock read-only', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'redd-top-target-'));
    try {
      const manifestPath = join(dir, 'redis-shared.json');
      const lockPath = join(dir, 'redis-shared.lock.json');
      writeFileSync(
        manifestPath,
        JSON.stringify({
          mode: 'single',
          name: 'shared',
          port: 25317,
          hardware: { cpuCores: 1, memoryGb: 2, diskGb: 20, workload: 'cache' },
          persistence: 'memory-only',
          apps: [{ name: 'links', user: 'links', keyPrefix: 'links' }],
          nodes: [
            {
              os: 'macos',
              bindIp: '127.0.0.1',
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
          tool: 'redd',
          mode: 'single',
          name: 'shared',
          stackPrefix: 'redis',
          fingerprint: '947ab11d5ed3',
          persistence: 'memory-only',
          targets: [
            {
              kind: 'podman',
              nodeName: 'main',
              os: 'macos',
              host: '127.0.0.1',
              bindIp: '127.0.0.1',
              networkMode: 'bridge',
              port: 25317,
              hostPort: 25317,
              bundleDirName: 'redis-shared-947ab11d5ed3',
              stackDir: '~/srv/stacks/redis-shared-947ab11d5ed3',
              backupDir: '/Users/demo/srv/backups/redis-shared-947ab11d5ed3',
              sshTarget: 'woz',
            },
          ],
          adminUsername: 'admin',
          backupUsername: 'backup',
          probeUsername: 'probe',
          replUsername: 'repl',
          sentinelUsername: 'sentinel',
          provisionedApps: [
            { name: 'links', user: 'links', keyPrefix: 'links' },
          ],
          updatedAt: '2026-12-13T00:00:00.000Z',
        }),
      );

      const target = loadRedisTopTarget({ manifestPath, locale: 'en' });
      expect(target.transport.kind).toBe('podman-ssh');
      if (target.transport.kind === 'podman-ssh') {
        expect(target.transport.containerName).toBe('redis-947ab11d5ed3-redis');
      }

      const parsed = parseRedisInfo(SAMPLE_INFO);
      const sampler = createRedisTopSampler(target, {
        locale: 'en',
        executeSample: async () => ({
          info: parsed.kv,
          commandStats: parsed.commandStats,
          keyspace: parsed.keyspace,
          clients: [],
          pubsubChannels: [],
          slowlog: [],
        }),
      });
      const snap = await sampler.sample();
      expect(snap.server.version).toBe('8.12.1');
      await sampler.close();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

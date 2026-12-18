/**
 * `redd top` 指标归约、差分命中率/驱逐速率/命令 QPS 计算与状态化采样器:
 * - 纯函数 `buildRedisTopSnapshot` 支持 100% 离线单测;
 * - 采样器 `createRedisTopSampler` 维护前后帧基线以计算区间命中率、驱逐速率与命令级 QPS/平均耗时。
 */
import { type ReddLocale, loc } from './locale.ts';
import { createRedisTopProbeRunner } from './top-probe.ts';
import { loadRedisTopTarget } from './top-target.ts';
import type {
  CollectRedisTopOptions,
  RedisAclUserEntry,
  RedisCommandStatEntry,
  RedisTopRawSample,
  RedisTopSampler,
  RedisTopSamplerOptions,
  RedisTopSnapshot,
  RedisTopTarget,
} from './top-types.ts';

const round1 = (v: number): number => Math.round(v * 10) / 10;
const round2 = (v: number): number => Math.round(v * 100) / 100;

const numInfo = (
  info: Record<string, string>,
  key: string,
  fallback = 0,
): number => {
  const raw = info[key];
  if (raw === undefined) return fallback;
  const parsed = Number(raw);
  return Number.isFinite(parsed) ? parsed : fallback;
};

const deltaRate = (
  curr: number,
  prev: number | undefined,
  dtSec: number,
): number => {
  if (prev === undefined || dtSec <= 0) return 0;
  const diff = curr - prev;
  return diff > 0 ? round2(diff / dtSec) : 0;
};

const buildAclUsers = (
  raw: RedisTopRawSample,
  target: RedisTopTarget,
): RedisAclUserEntry[] => {
  const appByUser = new Map(target.declaredApps.map((a) => [a.user, a]));
  const sysSet = new Set(target.systemUsers);
  const groups = new Map<
    string,
    {
      total: number;
      normal: number;
      pubsub: number;
      maxIdleSec: number;
      totalMemBytes: number;
    }
  >();

  for (const c of raw.clients) {
    const user = c.user || 'default';
    let g = groups.get(user);
    if (!g) {
      g = { total: 0, normal: 0, pubsub: 0, maxIdleSec: 0, totalMemBytes: 0 };
      groups.set(user, g);
    }
    const isPubsub =
      c.flags.includes('P') || c.sub > 0 || c.psub > 0 || c.ssub > 0;
    g.total += 1;
    if (isPubsub) g.pubsub += 1;
    else g.normal += 1;
    if (c.idle > g.maxIdleSec) g.maxIdleSec = c.idle;
    g.totalMemBytes += c.totMem;
  }

  const out: RedisAclUserEntry[] = [];
  for (const [user, g] of groups.entries()) {
    const app = appByUser.get(user);
    out.push({
      user,
      ...(app ? { appName: app.name } : {}),
      ...(app?.keyPrefix ? { keyPrefix: app.keyPrefix } : {}),
      ...(app?.readOnly !== undefined ? { readOnly: app.readOnly } : {}),
      isSystem: sysSet.has(user) && !app,
      ...g,
    });
  }
  out.sort((a, b) => {
    if (a.isSystem !== b.isSystem) return a.isSystem ? 1 : -1;
    return b.total - a.total || a.user.localeCompare(b.user);
  });
  return out;
};

const buildCommandStats = (
  raw: RedisTopRawSample,
  prev: RedisTopRawSample | undefined,
  dtSec: number,
): RedisCommandStatEntry[] => {
  const prevByCmd = new Map(
    (prev?.commandStats ?? []).map((c) => [c.command, c]),
  );
  const entries: RedisCommandStatEntry[] = raw.commandStats.map((c) => {
    const p = prevByCmd.get(c.command);
    const dCalls = p !== undefined ? c.calls - p.calls : 0;
    const dUsec = p !== undefined ? c.usec - p.usec : 0;
    const callsPerSec =
      p !== undefined && dtSec > 0 && dCalls > 0 ? round2(dCalls / dtSec) : 0;
    const intervalUsecPerCall =
      p !== undefined && dCalls > 0 && dUsec >= 0
        ? round2(dUsec / dCalls)
        : null;
    return {
      command: c.command,
      calls: c.calls,
      callsPerSec,
      usec: c.usec,
      usecPerCall: round2(c.usecPerCall),
      intervalUsecPerCall,
    };
  });
  entries.sort(
    (a, b) =>
      b.callsPerSec - a.callsPerSec ||
      b.usecPerCall - a.usecPerCall ||
      b.calls - a.calls,
  );
  return entries.slice(0, 20);
};

const buildRedisWarnings = (
  s: Omit<RedisTopSnapshot, 'warnings'>,
  locale?: ReddLocale,
): string[] => {
  const warnings: string[] = [];
  if (s.memory.maxBytes > 0 && s.memory.usedPct >= 80) {
    warnings.push(
      loc(
        locale,
        `Redis 内存使用率偏高: ${s.memory.usedPct}% (策略 ${s.memory.maxmemoryPolicy})`,
        `High Redis memory usage: ${s.memory.usedPct}% (policy ${s.memory.maxmemoryPolicy})`,
      ),
    );
  }
  if (s.memory.usedBytes >= 32 * 1024 * 1024 && s.memory.fragRatio > 1.5) {
    warnings.push(
      loc(
        locale,
        `内存碎片率偏高: mem_fragmentation_ratio=${s.memory.fragRatio}`,
        `High memory fragmentation: mem_fragmentation_ratio=${s.memory.fragRatio}`,
      ),
    );
  } else if (s.memory.fragRatio > 0 && s.memory.fragRatio < 1.0) {
    warnings.push(
      loc(
        locale,
        `内存碎片率 < 1.0 (${s.memory.fragRatio}), 可能发生 OS Swap 抖动`,
        `Memory fragmentation ratio < 1.0 (${s.memory.fragRatio}); OS swapping risk`,
      ),
    );
  }
  if (s.stats.evictedKeysPerSec > 0) {
    warnings.push(
      loc(
        locale,
        `正在发生内存淘汰: ${s.stats.evictedKeysPerSec} keys/s (累计 ${s.stats.evictedKeysTotal})`,
        `Active key evictions: ${s.stats.evictedKeysPerSec} keys/s (total ${s.stats.evictedKeysTotal})`,
      ),
    );
  }
  if (s.clients.usedPct >= 80) {
    warnings.push(
      loc(
        locale,
        `客户端连接数偏高: ${s.clients.connected}/${s.clients.maxclients} (${s.clients.usedPct}%)`,
        `High client connections: ${s.clients.connected}/${s.clients.maxclients} (${s.clients.usedPct}%)`,
      ),
    );
  }
  if (s.clients.blocked > 0) {
    warnings.push(
      loc(
        locale,
        `存在 ${s.clients.blocked} 个阻塞中的客户端连接`,
        `${s.clients.blocked} blocked client connection(s)`,
      ),
    );
  }
  if (s.stats.rejectedConnections > 0) {
    warnings.push(
      loc(
        locale,
        `累计已拒绝连接 ${s.stats.rejectedConnections} 次 (请检查 maxclients)`,
        `${s.stats.rejectedConnections} rejected connection(s) recorded (check maxclients)`,
      ),
    );
  }
  if (
    s.stats.intervalHitRatePct !== null &&
    s.stats.intervalLookups >= 20 &&
    s.stats.intervalHitRatePct < 80
  ) {
    warnings.push(
      loc(
        locale,
        `区间缓存命中率偏低: ${s.stats.intervalHitRatePct}% (${s.stats.intervalLookups} 次查询)`,
        `Low interval cache hit rate: ${s.stats.intervalHitRatePct}% (${s.stats.intervalLookups} lookups)`,
      ),
    );
  }
  const heavySlow = s.slowlog.find((e) => e.durationMicros >= 10_000);
  if (heavySlow) {
    warnings.push(
      loc(
        locale,
        `Slowlog 检出耗时命令: ${(heavySlow.durationMicros / 1000).toFixed(1)}ms (${heavySlow.command})`,
        `Slowlog entry >=10ms: ${(heavySlow.durationMicros / 1000).toFixed(1)}ms (${heavySlow.command})`,
      ),
    );
  }
  return warnings;
};

/** 纯函数: 将原始 Redis 采样结果与上一帧基线归约为 `RedisTopSnapshot` */
export const buildRedisTopSnapshot = (input: {
  target: RedisTopTarget;
  raw: RedisTopRawSample;
  prevRaw?: RedisTopRawSample;
  prevTimestampMs?: number;
  nowMs: number;
  durationMs: number;
  locale?: ReddLocale;
}): RedisTopSnapshot => {
  const { target, raw, prevRaw, prevTimestampMs, nowMs, durationMs } = input;
  const dtSec =
    prevTimestampMs !== undefined && nowMs > prevTimestampMs
      ? (nowMs - prevTimestampMs) / 1000
      : 0;
  const info = raw.info;
  const pInfo = prevRaw?.info;

  const usedBytes = numInfo(info, 'used_memory');
  const rssBytes = numInfo(info, 'used_memory_rss');
  const peakBytes = numInfo(info, 'used_memory_peak');
  const maxBytes = numInfo(info, 'maxmemory');
  const memUsedPct = maxBytes > 0 ? round1((usedBytes / maxBytes) * 100) : 0;

  const hits = numInfo(info, 'keyspace_hits');
  const misses = numInfo(info, 'keyspace_misses');
  const cumTotal = hits + misses;
  const cumulativeHitRatePct =
    cumTotal > 0 ? round1((hits / cumTotal) * 100) : 100;

  let intervalHitRatePct: number | null = null;
  let intervalLookups = 0;
  if (pInfo !== undefined) {
    const dHits = hits - numInfo(pInfo, 'keyspace_hits');
    const dMisses = misses - numInfo(pInfo, 'keyspace_misses');
    if (dHits >= 0 && dMisses >= 0 && dHits + dMisses > 0) {
      intervalLookups = dHits + dMisses;
      intervalHitRatePct = round1((dHits / intervalLookups) * 100);
    }
  }

  const evictedTotal = numInfo(info, 'evicted_keys');
  const expiredTotal = numInfo(info, 'expired_keys');
  const connected = numInfo(info, 'connected_clients');
  const maxclients = numInfo(
    info,
    'maxclients',
    target.sizing?.maxclients ?? 0,
  );
  const clientsUsedPct =
    maxclients > 0 ? round1((connected / maxclients) * 100) : 0;

  const base: Omit<RedisTopSnapshot, 'warnings'> = {
    collectedAt: new Date(nowMs).toISOString(),
    durationMs,
    target: {
      deployId: target.deployId,
      name: target.name,
      hostLabel: target.hostLabel,
      port: target.port,
      mode: target.mode,
      ...(target.fingerprint ? { fingerprint: target.fingerprint } : {}),
      ...(target.persistence ? { persistence: target.persistence } : {}),
    },
    server: {
      version: info.redis_version ?? '',
      mode: info.redis_mode ?? 'standalone',
      uptimeSec: numInfo(info, 'uptime_in_seconds'),
      pid: numInfo(info, 'process_id'),
      hz: numInfo(info, 'hz', 10),
      ioThreadsActive: numInfo(info, 'io_threads_active'),
    },
    memory: {
      usedBytes,
      rssBytes,
      peakBytes,
      maxBytes,
      usedPct: memUsedPct,
      maxmemoryPolicy: info.maxmemory_policy ?? 'noeviction',
      fragRatio: round2(numInfo(info, 'mem_fragmentation_ratio')),
      allocatorFragRatio: round2(numInfo(info, 'allocator_frag_ratio')),
      fragBytes: numInfo(info, 'mem_fragmentation_bytes'),
    },
    stats: {
      opsPerSec: numInfo(info, 'instantaneous_ops_per_sec'),
      inputKbps: round2(numInfo(info, 'instantaneous_input_kbps')),
      outputKbps: round2(numInfo(info, 'instantaneous_output_kbps')),
      keyspaceHits: hits,
      keyspaceMisses: misses,
      cumulativeHitRatePct,
      intervalHitRatePct,
      intervalLookups,
      evictedKeysTotal: evictedTotal,
      evictedKeysPerSec: deltaRate(
        evictedTotal,
        pInfo ? numInfo(pInfo, 'evicted_keys') : undefined,
        dtSec,
      ),
      expiredKeysTotal: expiredTotal,
      expiredKeysPerSec: deltaRate(
        expiredTotal,
        pInfo ? numInfo(pInfo, 'expired_keys') : undefined,
        dtSec,
      ),
      rejectedConnections: numInfo(info, 'rejected_connections'),
      totalCommandsProcessed: numInfo(info, 'total_commands_processed'),
      isDelta: prevRaw !== undefined && dtSec > 0,
    },
    clients: {
      connected,
      maxclients,
      usedPct: clientsUsedPct,
      blocked: numInfo(info, 'blocked_clients'),
      pubsub: numInfo(info, 'pubsub_clients'),
      tracking: numInfo(info, 'tracking_clients'),
    },
    persistence: {
      aofEnabled: info.aof_enabled === '1',
      rdbLastBgsaveStatus: info.rdb_last_bgsave_status ?? 'ok',
      rdbChangesSinceLastSave: numInfo(info, 'rdb_changes_since_last_save'),
      role: info.role ?? 'master',
      connectedSlaves: numInfo(info, 'connected_slaves'),
    },
    keyspace: raw.keyspace,
    aclUsers: buildAclUsers(raw, target),
    pubsubChannels: raw.pubsubChannels,
    commandStats: buildCommandStats(raw, prevRaw, dtSec),
    slowlog: raw.slowlog,
  };

  return {
    ...base,
    warnings: buildRedisWarnings(base, input.locale),
  };
};

/** 创建带 SSH 连接复用与前后帧差分基线的 Redis 采样器 */
export const createRedisTopSampler = (
  target: RedisTopTarget,
  opts?: RedisTopSamplerOptions,
): RedisTopSampler => {
  const timeoutMs = opts?.timeoutMs ?? 12_000;
  const runner = opts?.executeSample
    ? null
    : createRedisTopProbeRunner(target, opts?.locale);

  let prevRaw: RedisTopRawSample | undefined;
  let prevMs: number | undefined;

  return {
    target,
    async sample(sampleOpts) {
      const start = Date.now();
      const raw = opts?.executeSample
        ? await opts.executeSample(sampleOpts?.signal)
        : await runner!.runSample(timeoutMs, sampleOpts?.signal);
      const end = Date.now();
      const snap = buildRedisTopSnapshot({
        target,
        raw,
        prevRaw,
        prevTimestampMs: prevMs,
        nowMs: end,
        durationMs: end - start,
        locale: opts?.locale,
      });
      prevRaw = raw;
      prevMs = end;
      return snap;
    },
    async close() {
      if (runner) await runner.close();
    },
  };
};

/** 一次性采集 Redis 运行快照 (自动管理连接回收) */
export const collectRedisTopSnapshot = async (
  opts: CollectRedisTopOptions,
): Promise<RedisTopSnapshot> => {
  const target = loadRedisTopTarget(opts);
  const sampler = createRedisTopSampler(target, {
    locale: opts.locale,
    timeoutMs: opts.timeoutMs,
  });
  try {
    return await sampler.sample({ signal: opts.signal });
  } finally {
    await sampler.close();
  }
};

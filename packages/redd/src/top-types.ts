/**
 * `@iyowei/redd` Redis 实时监控数据契约 (`redd top` 与编程式采样器共用)。
 * 严禁携带任何明文密码或 ACL 密钥至快照输出。
 */
import type { ReddLocale } from './locale.ts';
import type { DeployMode, ParsedSshTarget, PersistenceMode } from './types.ts';

export type RedisTopErrorCode =
  'TARGET_ERROR' | 'PROBE_ERROR' | 'PARSE_ERROR' | 'CANCELLED';

/** `redd top` 探针与解析异常 */
export class RedisTopError extends Error {
  readonly code: RedisTopErrorCode;

  constructor(code: RedisTopErrorCode, message: string) {
    super(message);
    this.name = 'RedisTopError';
    this.code = code;
  }
}

export type RedisTopTransport =
  | {
      kind: 'podman-ssh';
      sshTarget: ParsedSshTarget;
      stackDir: string;
      containerName: string;
      podmanBin: string;
      port: number;
      adminUsername: string;
    }
  | {
      kind: 'podman-local';
      stackDir: string;
      containerName: string;
      podmanBin: string;
      port: number;
      adminUsername: string;
    }
  | {
      kind: 'tcp';
      host: string;
      port: number;
      username?: string;
      password?: string;
      displayHost: string;
    };

export interface RedisTopDeclaredApp {
  name: string;
  user: string;
  keyPrefix?: string;
  readOnly?: boolean;
}

export interface RedisTopTarget {
  deployId: string;
  name: string;
  mode: DeployMode | 'uri';
  fingerprint?: string;
  persistence?: PersistenceMode;
  hostLabel: string;
  port: number;
  declaredApps: readonly RedisTopDeclaredApp[];
  systemUsers: readonly string[];
  sizing?: {
    maxmemoryMb: number;
    maxclients: number;
  };
  transport: RedisTopTransport;
}

export interface LoadRedisTopTargetOptions {
  manifestPath?: string;
  uri?: string;
  workDir?: string;
  lockFile?: string;
  sshTargetOverride?: string;
  nodeName?: string;
  locale?: ReddLocale;
}

export interface RedisMemoryMetrics {
  usedBytes: number;
  rssBytes: number;
  peakBytes: number;
  maxBytes: number;
  usedPct: number;
  maxmemoryPolicy: string;
  fragRatio: number;
  allocatorFragRatio: number;
  fragBytes: number;
}

export interface RedisStatsMetrics {
  opsPerSec: number;
  inputKbps: number;
  outputKbps: number;
  keyspaceHits: number;
  keyspaceMisses: number;
  cumulativeHitRatePct: number;
  intervalHitRatePct: number | null;
  intervalLookups: number;
  evictedKeysTotal: number;
  evictedKeysPerSec: number;
  expiredKeysTotal: number;
  expiredKeysPerSec: number;
  rejectedConnections: number;
  totalCommandsProcessed: number;
  isDelta: boolean;
}

export interface RedisClientsMetrics {
  connected: number;
  maxclients: number;
  usedPct: number;
  blocked: number;
  pubsub: number;
  tracking: number;
}

export interface RedisCommandStatEntry {
  command: string;
  calls: number;
  callsPerSec: number;
  usec: number;
  usecPerCall: number;
  intervalUsecPerCall: number | null;
}

export interface RedisSlowlogEntry {
  id: number;
  timestampSec: number;
  durationMicros: number;
  command: string;
  clientAddr: string;
  clientName: string;
}

export interface RedisAclUserEntry {
  user: string;
  appName?: string;
  keyPrefix?: string;
  readOnly?: boolean;
  isSystem: boolean;
  total: number;
  normal: number;
  pubsub: number;
  maxIdleSec: number;
  totalMemBytes: number;
}

export interface RedisPubsubChannelEntry {
  channel: string;
  subscribers: number;
}

export interface RedisKeyspaceDbEntry {
  db: string;
  keys: number;
  expires: number;
  avgTtlMs: number;
}

export interface RedisPersistenceMetrics {
  aofEnabled: boolean;
  rdbLastBgsaveStatus: string;
  rdbChangesSinceLastSave: number;
  role: string;
  connectedSlaves: number;
}

export interface RedisTopSnapshot {
  collectedAt: string;
  durationMs: number;
  target: {
    deployId: string;
    name: string;
    hostLabel: string;
    port: number;
    mode: string;
    fingerprint?: string;
    persistence?: string;
  };
  server: {
    version: string;
    mode: string;
    uptimeSec: number;
    pid: number;
    hz: number;
    ioThreadsActive: number;
  };
  memory: RedisMemoryMetrics;
  stats: RedisStatsMetrics;
  clients: RedisClientsMetrics;
  persistence: RedisPersistenceMetrics;
  keyspace: RedisKeyspaceDbEntry[];
  aclUsers: RedisAclUserEntry[];
  pubsubChannels: RedisPubsubChannelEntry[];
  commandStats: RedisCommandStatEntry[];
  slowlog: RedisSlowlogEntry[];
  warnings: string[];
}

export interface RedisTopRawClient {
  id: string;
  addr: string;
  user: string;
  flags: string;
  sub: number;
  psub: number;
  ssub: number;
  idle: number;
  cmd: string;
  totMem: number;
}

export interface RedisTopRawCommandStat {
  command: string;
  calls: number;
  usec: number;
  usecPerCall: number;
}

export interface RedisTopRawSample {
  info: Record<string, string>;
  commandStats: RedisTopRawCommandStat[];
  keyspace: RedisKeyspaceDbEntry[];
  clients: RedisTopRawClient[];
  pubsubChannels: RedisPubsubChannelEntry[];
  slowlog: RedisSlowlogEntry[];
}

export interface RedisTopSamplerOptions {
  locale?: ReddLocale;
  timeoutMs?: number;
  /** 可选自定义探针执行器 (供单元测试离线注入) */
  executeSample?: (signal?: AbortSignal) => Promise<RedisTopRawSample>;
}

export interface RedisTopSampler {
  readonly target: RedisTopTarget;
  sample: (opts?: { signal?: AbortSignal }) => Promise<RedisTopSnapshot>;
  close: () => Promise<void>;
}

export interface CollectRedisTopOptions extends LoadRedisTopTargetOptions {
  timeoutMs?: number;
  signal?: AbortSignal;
}

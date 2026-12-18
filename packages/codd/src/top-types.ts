/**
 * `@iyowei/codd` MongoDB 实时监控与索引体检数据契约 (`codd top` 与编程式采样器共用)。
 * 所有数值字段均为标准 JS `number` (已剥离 BSON `Long`), 严禁携带任何明文密码。
 */
import type { AppPoolBudget } from './formulas.ts';
import type { CoddLocale } from './locale.ts';
import type { DeployMode, ParsedSshTarget } from './types.ts';

export type MongoTopErrorCode =
  'TARGET_ERROR' | 'PROBE_ERROR' | 'PARSE_ERROR' | 'CANCELLED';

/** `codd top` 探针与解析异常 */
export class MongoTopError extends Error {
  readonly code: MongoTopErrorCode;

  constructor(code: MongoTopErrorCode, message: string) {
    super(message);
    this.name = 'MongoTopError';
    this.code = code;
  }
}

export type MongoTopTransport =
  | {
      kind: 'podman-ssh';
      sshTarget: ParsedSshTarget;
      stackDir: string;
      containerName: string;
      podmanBin: string;
      port: number;
      rootUsername: string;
    }
  | {
      kind: 'podman-local';
      stackDir: string;
      containerName: string;
      podmanBin: string;
      port: number;
      rootUsername: string;
    }
  | {
      kind: 'uri';
      uri: string;
      displayHost: string;
    };

export interface MongoTopTarget {
  deployId: string;
  name: string;
  mode: DeployMode | 'uri';
  fingerprint?: string;
  hostLabel: string;
  port: number;
  declaredApps: ReadonlyArray<{ db: string; user: string }>;
  sizing?: {
    maxIncomingConnections: number;
    wtCacheGb: number;
    memoryLimitMb: number;
  };
  appPoolBudget?: AppPoolBudget;
  transport: MongoTopTransport;
}

export interface LoadMongoTopTargetOptions {
  manifestPath?: string;
  uri?: string;
  workDir?: string;
  lockFile?: string;
  sshTargetOverride?: string;
  nodeName?: string;
  locale?: CoddLocale;
}

export interface MongoConnectionsMetrics {
  current: number;
  available: number;
  total: number;
  usedPct: number;
  active: number;
  totalCreated: number;
}

export interface MongoWiredTigerMetrics {
  usedBytes: number;
  maxBytes: number;
  usedPct: number;
  dirtyBytes: number;
  dirtyPct: number;
  modifiedEvictedTotal: number;
  unmodifiedEvictedTotal: number;
  appThreadEvictedTotal: number;
  modifiedEvictedPerSec: number;
  unmodifiedEvictedPerSec: number;
  appThreadEvictedPerSec: number;
  pagesReadPerSec: number;
  pagesWrittenPerSec: number;
}

export interface MongoTicketBucket {
  out: number;
  available: number;
  totalTickets: number;
  queueLength: number;
}

export interface MongoTicketsMetrics {
  source:
    'queues.execution' | 'wiredTiger.concurrentTransactions' | 'unavailable';
  read: MongoTicketBucket;
  write: MongoTicketBucket;
  globalLockQueue: {
    total: number;
    readers: number;
    writers: number;
  };
}

export interface MongoOplogMetrics {
  available: boolean;
  rsName?: string;
  role?: string;
  usedBytes: number;
  maxBytes: number;
  usedPct: number;
  windowSeconds: number;
  firstTs?: string;
  lastTs?: string;
}

export interface MongoOpRatesMetrics {
  insertPerSec: number;
  queryPerSec: number;
  updatePerSec: number;
  deletePerSec: number;
  getmorePerSec: number;
  commandPerSec: number;
  totalPerSec: number;
  readLatencyMs: number;
  writeLatencyMs: number;
  commandLatencyMs: number;
  isDelta: boolean;
}

export type MongoAppBudgetStatus = 'ok' | 'warn' | 'over' | 'unknown';

export interface MongoAppConnectionEntry {
  appName: string;
  isUnnamed: boolean;
  isSelfProbe: boolean;
  total: number;
  active: number;
  idle: number;
  users: string[];
  budgetMaxPoolSize?: number;
  budgetMaxSockets?: number;
  budgetUsedPct?: number;
  budgetStatus: MongoAppBudgetStatus;
}

export interface MongoSlowOpEntry {
  opid: string;
  appName: string;
  ns: string;
  op: string;
  secsRunning: number;
  microsecsRunning: number;
  planSummary: string;
  isCollscan: boolean;
  waitingForLock: boolean;
  desc: string;
}

export type MongoDeadIndexClass = 'candidate' | 'structural' | 'fresh';

export interface MongoDeadIndexEntry {
  db: string;
  collection: string;
  name: string;
  keySpec: string;
  ops: number;
  since?: string;
  sizeBytes?: number;
  collectionObjects?: number;
  unique: boolean;
  ttl: boolean;
  partial: boolean;
  classification?: MongoDeadIndexClass;
}

export interface MongoDbIndexReport {
  db: string;
  collections: number;
  objects: number;
  dataSizeBytes: number;
  storageSizeBytes: number;
  indexSizeBytes: number;
  indexToDataRatio: number;
  indexesTotal: number;
  deadIndexCount: number;
  actionableDeadIndexCount: number;
  deadIndexes: MongoDeadIndexEntry[];
}

export interface MongoIndexAuditSnapshot {
  scannedAt: string;
  durationMs: number;
  totalDatabases: number;
  totalIndexes: number;
  totalDeadIndexes: number;
  actionableDeadIndexes: number;
  structuralZeroHitIndexes: number;
  freshZeroHitIndexes: number;
  totalDataBytes: number;
  totalIndexBytes: number;
  overallIndexToDataRatio: number;
  databases: MongoDbIndexReport[];
}

export interface MongoTopSnapshot {
  collectedAt: string;
  durationMs: number;
  target: {
    deployId: string;
    name: string;
    hostLabel: string;
    port: number;
    mode: string;
    fingerprint?: string;
  };
  server: {
    version: string;
    host: string;
    uptimeSec: number;
    pid: number;
    rsName?: string;
    role: string;
  };
  connections: MongoConnectionsMetrics;
  wiredTiger: MongoWiredTigerMetrics;
  tickets: MongoTicketsMetrics;
  oplog: MongoOplogMetrics;
  ops: MongoOpRatesMetrics;
  appBudget?: {
    maxIncomingConnections: number;
    appCount: number;
    reservedSystemConnections: number;
    sdamConnectionsPerApp: number;
    recommendedMaxPoolSize: number;
    maxSocketsPerApp: number;
  };
  apps: MongoAppConnectionEntry[];
  slowOps: MongoSlowOpEntry[];
  indexAudit?: MongoIndexAuditSnapshot;
  warnings: string[];
}

/** 内部原始探针 tick 负载 (供纯函数单元测试注入) */
export interface MongoTopRawTick {
  version: string;
  host: string;
  uptimeSec: number;
  pid: number;
  rsName?: string;
  role: string;
  connections: {
    current: number;
    available: number;
    active: number;
    totalCreated: number;
  };
  wiredTiger: {
    usedBytes: number;
    maxBytes: number;
    dirtyBytes: number;
    modifiedEvicted: number;
    unmodifiedEvicted: number;
    appThreadEvicted: number;
    pagesRead: number;
    pagesWritten: number;
  };
  tickets: {
    source:
      'queues.execution' | 'wiredTiger.concurrentTransactions' | 'unavailable';
    read: MongoTicketBucket;
    write: MongoTicketBucket;
    globalLockQueue: { total: number; readers: number; writers: number };
  };
  oplog: {
    available: boolean;
    usedBytes: number;
    maxBytes: number;
    windowSeconds: number;
    firstTs?: string;
    lastTs?: string;
  };
  opcounters: {
    insert: number;
    query: number;
    update: number;
    delete: number;
    getmore: number;
    command: number;
  };
  opLatencies: {
    reads: { latencyMicros: number; ops: number };
    writes: { latencyMicros: number; ops: number };
    commands: { latencyMicros: number; ops: number };
  };
  apps: Array<{
    appName: string;
    total: number;
    active: number;
    idle: number;
    users: string[];
  }>;
  slowOps: MongoSlowOpEntry[];
}

/** 内部原始索引审计负载 */
export interface MongoTopRawIndexScan {
  databases: Array<{
    db: string;
    collections: number;
    objects: number;
    dataSizeBytes: number;
    storageSizeBytes: number;
    indexSizeBytes: number;
    indexesTotal: number;
    deadIndexes: MongoDeadIndexEntry[];
  }>;
}

export interface MongoTopSamplerOptions {
  locale?: CoddLocale;
  timeoutMs?: number;
  indexTimeoutMs?: number;
  /** 可选自定义探针执行器 (供单元测试离线注入) */
  executeTick?: (signal?: AbortSignal) => Promise<MongoTopRawTick>;
  executeIndexScan?: (signal?: AbortSignal) => Promise<MongoTopRawIndexScan>;
  /** 后台索引审计完成后回调 (供 TUI 刷新画面) */
  onIndexAuditUpdated?: (audit: MongoIndexAuditSnapshot) => void;
  /** 后台索引审计失败时回调 */
  onIndexAuditError?: (err: unknown) => void;
}

export interface MongoTopSampler {
  readonly target: MongoTopTarget;
  sample: (opts?: {
    includeIndexes?: boolean;
    /** 为 true 时阻塞等待本次索引扫描完成 (供 --once 一次性报告); 默认后台异步刷新 */
    awaitIndexes?: boolean;
    signal?: AbortSignal;
  }) => Promise<MongoTopSnapshot>;
  scanIndexes: (signal?: AbortSignal) => Promise<MongoIndexAuditSnapshot>;
  close: () => Promise<void>;
}

export interface CollectMongoTopOptions extends LoadMongoTopTargetOptions {
  includeIndexes?: boolean;
  timeoutMs?: number;
  indexTimeoutMs?: number;
  signal?: AbortSignal;
}

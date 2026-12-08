/**
 * `@iyowei/codd` 数据库迁移 (`codd migrate`) 公共类型与异常契约。
 * 本文件进入公开 `.d.ts` 发行面, 供 `@iyowei/codd-cli` 与编程式调用方消费。
 */
import type { CoddLocale } from './locale.ts';
import type { DeployMode, NodeOs, ParsedSshTarget } from './types.ts';

export type MigrateErrorCode =
  | 'INVALID_ARGUMENT'
  | 'INSECURE_URI'
  | 'SYSTEM_DB_FORBIDDEN'
  | 'ORPHAN_DB_FORBIDDEN'
  | 'TARGET_NOT_EMPTY'
  | 'UNSUPPORTED_SOURCE_VERSION'
  | 'INCOMPATIBLE_INDEX'
  | 'INSUFFICIENT_DISK_SPACE'
  | 'SSH_TUNNEL_FAILED'
  | 'TOOLS_UNAVAILABLE'
  | 'DUMP_FAILED'
  | 'INTEGRITY_FAILED'
  | 'RESTORE_FAILED'
  | 'RECONCILE_FAILED'
  | 'POST_BACKUP_FAILED'
  | 'CONFIRMATION_REQUIRED'
  | 'CANCELLED'
  | 'MIGRATE_ERROR';

export class MigrateError extends Error {
  readonly code: MigrateErrorCode;
  readonly details?: Readonly<Record<string, unknown>>;

  constructor(
    code: MigrateErrorCode,
    message: string,
    details?: Readonly<Record<string, unknown>>,
  ) {
    super(message);
    this.name = 'MigrateError';
    this.code = code;
    if (details !== undefined) this.details = details;
  }
}

export interface MongoHostPort {
  host: string;
  port?: number;
}

export interface ParsedMongoUri {
  scheme: 'mongodb' | 'mongodb+srv';
  hosts: MongoHostPort[];
  username?: string;
  hasInlinePassword: boolean;
  defaultDb?: string;
  params: Record<string, string>;
  redacted: string;
}

export interface DbMapping {
  fromDb: string;
  toDb: string;
}

export type MigrateToolStrategy = 'auto' | 'local' | 'container';
export type MigrateToolBackendKind =
  'local-bin' | 'local-container' | 'remote-codd-container';

export interface MigrateSourceUri {
  kind: 'uri';
  uri: string;
  username?: string;
  password?: string;
  authSource?: string;
  authMechanism?: string;
  sshTarget?: string;
}

export interface MigrateSourceArchive {
  kind: 'archive';
  archivePath: string;
}

export type MigrateSource = MigrateSourceUri | MigrateSourceArchive;

export interface MigrateTargetUri {
  kind: 'uri';
  uri: string;
  username?: string;
  password?: string;
  authSource?: string;
  sshTarget?: string;
}

export interface MigrateTargetCoddManifest {
  kind: 'codd-manifest';
  manifestPath: string;
  workDir?: string;
  /** 显式覆盖伴生锁路径 (缺省锚定清单同目录 `<stem>.lock.json`) */
  lockFile?: string;
  sshTarget?: string;
  hostOverride?: string;
  /** 运行期显式 root 密码 (优先级 1: CODD_TO_PASSWORD / TTY 输入) */
  rootPassword?: string;
  /** 运行期可选业务库密码映射 (优先级: CODD_TO_APP_PASSWORD / TTY 输入) */
  appPasswords?: Record<string, string>;
  /** 可选环境变量覆盖 (供单测注入 CODD_TO_PASSWORD / CODD_TO_APP_PASSWORD) */
  env?: Record<string, string | undefined>;
  /** 可选远端 `.env.secrets` 只读钩子 (供测试注入) */
  readRemoteSecrets?: (opts: {
    sshTarget: ParsedSshTarget;
    stackDir: string;
  }) => string | null;
  /** 可选 K8s Secret 只读钩子 (供测试注入) */
  readK8sSecret?: (opts: {
    namespace: string;
    secretName: string;
  }) => Record<string, string> | null;
}

export type MigrateTarget = MigrateTargetUri | MigrateTargetCoddManifest;

export interface ResolvedCoddTargetApp {
  db: string;
  user: string;
  /** 运行期从 .env.secrets / K8s Secret / CODD_TO_APP_PASSWORD 解析; 缺失时阶段 4 降级以 root 验真并告警 */
  password?: string;
}

export interface ResolvedCoddMigrationTarget {
  deployId: string;
  mode: DeployMode;
  name: string;
  fingerprint: string;
  manifestPath: string;
  lockFile: string;
  primaryAppDb: string;
  port: number;
  hostPort: number;
  connectHost: string;
  rsName: string;
  rootUsername: string;
  rootPassword: string;
  apps: Record<string, ResolvedCoddTargetApp>;
  declaredAppDbs: string[];
  namespace?: string;
  secretName?: string;
  nodeOs?: NodeOs;
  sshTarget?: ParsedSshTarget;
  stackDir?: string;
  backupDir?: string;
  containerName?: string;
  containerHost?: string;
  toolsImage?: string;
  podmanBin?: string;
  networkName?: string;
  networkMode?: 'bridge' | 'host';
  backupMinFreeMb: number;
}

export interface MongoSemver {
  major: number;
  minor: number;
  patch: number;
  raw: string;
}

export type MongoTopologyKind =
  'standalone' | 'replica-set' | 'sharded' | 'unknown';

export interface MongoIndexInfo {
  name: string;
  v?: number;
  key: Record<string, unknown>;
  unique?: boolean;
  sparse?: boolean;
  background?: boolean;
  expireAfterSeconds?: number;
  partialFilterExpression?: Record<string, unknown>;
  collation?: Record<string, unknown>;
  weights?: Record<string, unknown>;
  default_language?: string;
  language_override?: string;
  textIndexVersion?: number;
  '2dsphereIndexVersion'?: number;
  bits?: number;
  min?: number;
  max?: number;
  dropDups?: boolean;
  safe?: unknown;
  ns?: string;
  bucketSize?: number;
  hidden?: boolean;
  clustered?: boolean;
  wildcardProjection?: Record<string, unknown>;
  [key: string]: unknown;
}

export interface MongoCollectionInfo {
  name: string;
  type: 'collection' | 'view' | 'timeseries';
  docCount: number | null;
  indexes: MongoIndexInfo[];
  options: {
    capped?: boolean;
    validator?: Record<string, unknown>;
    timeseries?: Record<string, unknown>;
    collation?: Record<string, unknown>;
    viewOn?: string;
    pipeline?: unknown[];
  };
}

export interface MongoDbInspectInfo {
  db: string;
  collections: MongoCollectionInfo[];
  dataSizeBytes: number;
  storageSizeBytes: number;
  fsTotalSizeBytes?: number;
  fsUsedSizeBytes?: number;
}

export interface MongoEndpointProbe {
  version: MongoSemver;
  topology: MongoTopologyKind;
  replicaSetName?: string;
  replicaSetHosts?: string[];
  isWritablePrimary: boolean;
  isSecondary: boolean;
  primaryHost?: string;
  allDatabaseNames?: string[];
  databases: Record<string, MongoDbInspectInfo>;
}

export type RiskSeverity = 'block' | 'warn' | 'info';

export interface MigrateRiskItem {
  severity: RiskSeverity;
  code: string;
  db?: string;
  collection?: string;
  index?: string;
  message: string;
  suggestion?: string;
}

export interface MigrateToolsInfo {
  backend: MigrateToolBackendKind;
  mongodumpVersion?: string;
  mongorestoreVersion?: string;
  mongoshVersion?: string;
  containerRuntime?: string;
  toolsImage?: string;
}

export interface DiskSpaceCheck {
  location: 'local-temp' | 'target-storage' | 'remote-staging';
  pathOrLabel: string;
  availableBytes: number;
  requiredBytes: number;
  sufficient: boolean;
}

export interface MigratePreflightReport {
  sourceKind: 'uri' | 'archive';
  sourceDisplay: string;
  targetKind: 'uri' | 'codd-manifest';
  targetDisplay: string;
  sourceTunnelUsed: boolean;
  targetTunnelUsed: boolean;
  mappings: DbMapping[];
  includePatterns: string[];
  excludePatterns: string[];
  tools: MigrateToolsInfo;
  sourceVersion?: string;
  sourceTopology?: MongoTopologyKind;
  sourceReplicaSetName?: string;
  targetVersion: string;
  targetTopology: MongoTopologyKind;
  targetReplicaSetName?: string;
  crossMajorVersion: boolean;
  targetExistingCollections: Record<string, string[]>;
  sourceCollections: Record<string, MongoCollectionInfo[]>;
  diskChecks: DiskSpaceCheck[];
  risks: MigrateRiskItem[];
  archiveMeta?: {
    path: string;
    sizeBytes: number;
    gzipped: boolean;
    sha256: string;
  };
}

export interface ArchiveTransferResult {
  fromDb: string;
  toDb: string;
  mode: 'staged' | 'stream' | 'offline-archive';
  localArchivePath?: string;
  preservedArchivePath?: string;
  sizeBytes: number;
  gzipVerified: boolean;
  localSha256: string;
  remoteSha256?: string;
  remoteSha256Matched?: boolean;
}

export interface CollectionReconcileEntry {
  collection: string;
  type: 'collection' | 'view' | 'timeseries';
  expectedDocs: number | null;
  actualDocs: number | null;
  expectedIndexCount: number;
  actualIndexCount: number;
  expectedIndexNames: string[];
  actualIndexNames: string[];
  missingIndexes: string[];
  extraIndexes: string[];
  docsMatched: boolean;
  indexesMatched: boolean;
  ok: boolean;
}

export interface DbReconcileReport {
  fromDb: string;
  toDb: string;
  verifiedWithUser: string;
  verifiedWithAuthSource: string;
  ok: boolean;
  missingCollections: string[];
  extraCollections: string[];
  collections: CollectionReconcileEntry[];
}

export interface PostBackupResult {
  executed: boolean;
  stackDir?: string;
  output?: string;
}

export interface MigrateProgressEvent {
  stage: 1 | 2 | 3 | 4 | 5;
  phase: 'preflight' | 'export' | 'restore' | 'reconcile' | 'cleanup';
  message: string;
}

export interface MigrateOptions {
  source: MigrateSource;
  target: MigrateTarget;
  mappings: DbMapping[];
  include?: string[];
  exclude?: string[];
  dryRun?: boolean;
  stream?: boolean;
  oplog?: boolean;
  drop?: boolean;
  stripDeprecatedIndexOptions?: boolean;
  noIndexRestore?: boolean;
  keepArchive?: boolean;
  postBackup?: boolean;
  tools?: MigrateToolStrategy;
  toolsImage?: string;
  minFreeMb?: number;
  locale?: CoddLocale;
  signal?: AbortSignal;
  onProgress?: (event: MigrateProgressEvent) => void;
  /** 仅用于 CLI 安全边界校验: 禁止 URI 串内联明文密码 */
  rejectInlineUriPassword?: boolean;
  /** 可选二次确认回调 (用于 --drop 且非 --yes 的交互确认) */
  confirmDrop?: (existingByDb: Record<string, string[]>) => Promise<boolean>;
}

export interface MigrateResult {
  ok: true;
  dryRun: boolean;
  preflight: MigratePreflightReport;
  transfers: ArchiveTransferResult[];
  crossVersionWarnings: string[];
  reconciled: DbReconcileReport[];
  postBackup?: PostBackupResult;
  preservedArchives: string[];
  warnings: string[];
  durationMs: number;
}

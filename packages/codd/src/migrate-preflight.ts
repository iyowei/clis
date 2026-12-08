/**
 * `codd migrate` 阶段 1 (Preflight 体检与安全闸门) 实现:
 * 探测版本 (`>= 4.4` 硬门槛)、部署拓扑、集合与索引元数据风险、目标非空拒绝、磁盘可用空间守卫。
 */
import { type CoddLocale, loc } from './locale.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import {
  analyzeCrossVersionRisks,
  assertSupportedSourceVersion,
} from './migrate-compat.ts';
import { buildPreflightUris, openEndpointTunnels } from './migrate-connect.ts';
import type { CleanupManager } from './migrate-exec.ts';
import type { FsStatLike } from './migrate-io.ts';
import { SYSTEM_DBS, filterDbCollections } from './migrate-namespace.ts';
import { probeMongoEndpoint } from './migrate-probe.ts';
import { resolveMigrateToolBackend } from './migrate-tools.ts';
import type { SshTunnelHandle, openSshTunnel } from './migrate-tunnel.ts';
import {
  MigrateError,
  type MigrateOptions,
  type MigratePreflightReport,
  type MigrateRiskItem,
  type MongoCollectionInfo,
  type MongoEndpointProbe,
  type ParsedMongoUri,
  type ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import {
  type ValidatedMigrateInputs,
  assertNotCancelled,
  enforcePreflightGuards,
  runPreflightDiskChecks,
  validateArchiveFile,
} from './migrate-validate.ts';

export interface MigratePipelineDeps {
  resolveBackend?: (opts: {
    strategy: NonNullable<MigrateOptions['tools']>;
    toolsImage?: string;
    coddTarget?: ResolvedCoddMigrationTarget;
    cleanup: CleanupManager;
    locale?: CoddLocale;
  }) => Promise<ToolBackend>;
  openTunnel?: typeof openSshTunnel;
  readFs?: (path: string) => Promise<FsStatLike>;
}

export interface PreflightContext {
  backend: ToolBackend;
  preflight: MigratePreflightReport;
  sourceUri?: string;
  targetAdminUri: string;
  dstParsed?: ParsedMongoUri;
  coddTarget?: ResolvedCoddMigrationTarget;
  targetTunnel?: SshTunnelHandle;
  tunnels: SshTunnelHandle[];
  knownSrcDbs: Set<string>;
  filteredSourceColls: Record<string, MongoCollectionInfo[]>;
  nonEmptyTargets: string[];
  archiveMeta?: {
    path: string;
    sizeBytes: number;
    gzipped: boolean;
    sha256: string;
  };
  warnings: string[];
  secrets: string[];
}

const evaluateSourceTopologyRisks = (opts: {
  sourceProbe: MongoEndpointProbe;
  sourceTunnel?: SshTunnelHandle;
  oplog: boolean;
  locale?: CoddLocale;
  risks: MigrateRiskItem[];
}): void => {
  const { sourceProbe, sourceTunnel, oplog, locale, risks } = opts;
  if (sourceProbe.topology === 'standalone') {
    if (oplog) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          '源库为单机拓扑 (standalone, 无 oplog), 无法启用 --oplog; 请改在维护停写窗口内执行冷迁移',
          'Source is a standalone mongod (no oplog); --oplog cannot be used — run a cold migration in a write-freeze window',
        ),
      );
    }
    risks.push({
      severity: 'warn',
      code: 'SOURCE_STANDALONE_NO_OPLOG',
      message: loc(
        locale,
        '源库为单机模式 (无 oplog): codd migrate 定位为冷迁移/维护窗口迁移, 若迁移期间源库持续写入可能导致跨集合数据不一致, 建议先停写再迁移',
        'Source is standalone (no oplog): codd migrate is designed for cold/maintenance-window migrations; concurrent writes during dump may cause cross-collection inconsistency',
      ),
    });
    return;
  }
  if (sourceProbe.topology !== 'replica-set') return;
  if (sourceTunnel && (sourceProbe.replicaSetHosts?.length ?? 0) > 1) {
    risks.push({
      severity: 'info',
      code: 'SOURCE_RS_OVER_TUNNEL',
      message: loc(
        locale,
        `源端为多节点副本集 (${sourceProbe.replicaSetName ?? 'rs'}), 经 SSH 隧道已补齐 directConnection=true 直连当前${sourceProbe.isSecondary ? '只读从节点 (SECONDARY)' : '节点'}`,
        `Source is a multi-node replica set (${sourceProbe.replicaSetName ?? 'rs'}); directConnection=true is applied over SSH tunnel (${sourceProbe.isSecondary ? 'read-only SECONDARY' : 'direct node'})`,
      ),
    });
  }
  if (!oplog) {
    risks.push({
      severity: 'info',
      code: 'SOURCE_RS_SNAPSHOT_HINT',
      message: loc(
        locale,
        `源端为副本集 (${sourceProbe.replicaSetName ?? 'rs'}): 建议在维护停写窗口迁移或优先连接只读从节点 (同库名全量迁移可传 --oplog 获取一致快照)`,
        `Source is a replica set (${sourceProbe.replicaSetName ?? 'rs'}): prefer a write-freeze window or read-only secondary (pass --oplog for same-name full-DB snapshot)`,
      ),
    });
  }
};

const inspectLiveSource = async (opts: {
  options: MigrateOptions;
  validated: ValidatedMigrateInputs;
  backend: ToolBackend;
  sourceUri: string;
  sourceTunnel?: SshTunnelHandle;
  knownSrcDbs: ReadonlySet<string>;
  secrets: readonly string[];
  risks: MigrateRiskItem[];
}): Promise<{
  sourceProbe: MongoEndpointProbe;
  filteredSourceColls: Record<string, MongoCollectionInfo[]>;
  totalEstimatedBytes: number;
}> => {
  const {
    options,
    validated,
    backend,
    sourceUri,
    sourceTunnel,
    knownSrcDbs,
    secrets,
    risks,
  } = opts;
  const { mappings, srcParsed } = validated;
  const locale = options.locale;

  if (sourceTunnel && srcParsed && srcParsed.hosts.length > 1) {
    risks.push({
      severity: 'warn',
      code: 'SOURCE_MULTI_HOST_SSH_TUNNEL',
      message: loc(
        locale,
        `源 URI 包含 ${srcParsed.hosts.length} 个主机, SSH 隧道仅转发至首个节点 (${srcParsed.hosts[0]!.host}) 并启用 directConnection=true`,
        `Source URI lists ${srcParsed.hosts.length} hosts; SSH tunnel forwards to the first seed host (${srcParsed.hosts[0]!.host}) with directConnection=true`,
      ),
    });
  }

  const sourceProbe = await probeMongoEndpoint({
    backend,
    uri: sourceUri,
    dbNames: mappings.map((m) => m.fromDb),
    secrets,
    side: 'source',
    locale,
  });
  assertSupportedSourceVersion(sourceProbe.version, locale);
  evaluateSourceTopologyRisks({
    sourceProbe,
    sourceTunnel,
    oplog: Boolean(options.oplog),
    locale,
    risks,
  });

  if (options.oplog) {
    if (!sourceProbe.allDatabaseNames) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          '启用 --oplog 需具备集群级 listDatabases 与全实例读取权限 (mongodump --oplog 仅支持全实例导出); 若为单库最小权限账号请省略 --oplog 改用停写窗口冷迁移',
          '--oplog requires cluster-level listDatabases and full-instance read privileges (mongodump --oplog only supports full dumps); omit --oplog and use a write-freeze cold migration for DB-scoped credentials',
        ),
      );
    }
    const extraSourceDbs = sourceProbe.allDatabaseNames.filter(
      (db) => !SYSTEM_DBS.has(db.toLowerCase()) && !knownSrcDbs.has(db),
    );
    if (extraSourceDbs.length > 0) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `源实例包含未在映射中声明的业务库 [${extraSourceDbs.join(', ')}]。因 MongoDB mongorestore --oplogReplay 严禁搭配 --nsInclude / --nsExclude, 直接执行会把上述库一并恢复到目标端! 请用 --map 覆盖全部源库, 或省略 --oplog 改用维护窗口停写冷迁移`,
          `Source instance contains unmapped user database(s) [${extraSourceDbs.join(', ')}]. Because mongorestore --oplogReplay forbids --nsInclude/--nsExclude, running --oplog would also restore those databases onto the target! Map all source DBs via --map or omit --oplog for a write-freeze cold migration`,
        ),
        { unmappedSourceDbs: extraSourceDbs },
      );
    }
  }

  const filteredSourceColls: Record<string, MongoCollectionInfo[]> = {};
  let totalEstimatedBytes = 0;
  let totalMatchedCollections = 0;
  for (const m of mappings) {
    const dbInfo = sourceProbe.databases[m.fromDb];
    totalEstimatedBytes += dbInfo?.dataSizeBytes ?? 0;
    const matched = filterDbCollections({
      fromDb: m.fromDb,
      collections: dbInfo?.collections ?? [],
      knownSrcDbs,
      includePatterns: options.include ?? [],
      excludePatterns: options.exclude ?? [],
    });
    filteredSourceColls[m.fromDb] = matched;
    totalMatchedCollections += matched.length;
  }
  if ((options.include?.length ?? 0) > 0 && totalMatchedCollections === 0) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `源库中未找到任何匹配 --include 过滤规则 [${(options.include ?? []).join(', ')}] 的集合, 已中止以防空迁或误操作`,
        `No collections matched --include filter(s) [${(options.include ?? []).join(', ')}] in source database(s); aborted`,
      ),
    );
  }
  return { sourceProbe, filteredSourceColls, totalEstimatedBytes };
};

/** 执行完整阶段 1 Preflight (零写入副作用) */
export const executePreflightStage = async (opts: {
  options: MigrateOptions;
  validated: ValidatedMigrateInputs;
  cleanup: CleanupManager;
  tunnels: SshTunnelHandle[];
  secrets: string[];
  deps: MigratePipelineDeps;
}): Promise<PreflightContext> => {
  const { options, validated, cleanup, tunnels, secrets, deps } = opts;
  const { mappings, srcParsed, dstParsed, coddTarget } = validated;
  const locale = options.locale;
  const warnings: string[] = [];

  const archiveMeta =
    options.source.kind === 'archive'
      ? await validateArchiveFile(
          options.source.archivePath,
          locale,
          cleanup.signal,
        )
      : undefined;
  assertNotCancelled(cleanup, locale);

  const resolveBackendFn = deps.resolveBackend ?? resolveMigrateToolBackend;
  const backend = await resolveBackendFn({
    strategy: options.tools ?? 'auto',
    toolsImage: options.toolsImage,
    coddTarget,
    cleanup,
    locale,
  });
  assertNotCancelled(cleanup, locale);

  const { sourceTunnel, targetTunnel } = await openEndpointTunnels({
    options,
    validated,
    backend,
    cleanup,
    tunnels,
    openTunnel: deps.openTunnel,
  });
  const { sourceUri, targetAdminUri } = buildPreflightUris({
    options,
    validated,
    backend,
    sourceTunnel,
    targetTunnel,
  });

  const knownSrcDbs = new Set(mappings.map((m) => m.fromDb));
  const renamedSrcDbs = new Set(
    mappings.filter((m) => m.fromDb !== m.toDb).map((m) => m.fromDb),
  );
  const risks: MigrateRiskItem[] = [];

  let sourceProbe: MongoEndpointProbe | undefined;
  let filteredSourceColls: Record<string, MongoCollectionInfo[]> = {};
  let totalEstimatedBytes = archiveMeta?.sizeBytes ?? 0;

  if (options.source.kind === 'uri' && sourceUri) {
    const inspected = await inspectLiveSource({
      options,
      validated,
      backend,
      sourceUri,
      sourceTunnel,
      knownSrcDbs,
      secrets,
      risks,
    });
    sourceProbe = inspected.sourceProbe;
    filteredSourceColls = inspected.filteredSourceColls;
    totalEstimatedBytes = inspected.totalEstimatedBytes;
  }

  const targetProbe = await probeMongoEndpoint({
    backend,
    uri: targetAdminUri,
    dbNames: mappings.map((m) => m.toDb),
    secrets,
    side: 'target',
    locale,
  });
  if (
    targetProbe.topology === 'replica-set' &&
    !targetProbe.isWritablePrimary
  ) {
    throw new MigrateError(
      'MIGRATE_ERROR',
      loc(
        locale,
        `目标端连接到了副本集从节点 (非可写主节点${targetProbe.primaryHost ? `, 当前主节点: ${targetProbe.primaryHost}` : ''}), 请将目标连接 (--to / --to-ssh / --to-host) 指向当前 PRIMARY 节点`,
        `Target endpoint reached a non-writable replica-set secondary${targetProbe.primaryHost ? ` (current primary: ${targetProbe.primaryHost})` : ''}; point the target connection (--to / --to-ssh / --to-host) to the writable PRIMARY`,
      ),
    );
  }

  risks.push(
    ...analyzeCrossVersionRisks({
      sourceVersion: sourceProbe?.version,
      targetVersion: targetProbe.version,
      collectionsByDb: filteredSourceColls,
      renamedDbs: renamedSrcDbs,
      stripDeprecatedIndexOptions: Boolean(options.stripDeprecatedIndexOptions),
      noIndexRestore: Boolean(options.noIndexRestore),
      locale,
    }),
  );

  const targetExistingCollections: Record<string, string[]> = {};
  const nonEmptyTargets: string[] = [];
  for (const m of mappings) {
    const existing = (targetProbe.databases[m.toDb]?.collections ?? []).map(
      (c) => c.name,
    );
    targetExistingCollections[m.toDb] = existing;
    if (existing.length > 0) nonEmptyTargets.push(m.toDb);
  }

  const diskChecks = await runPreflightDiskChecks({
    options,
    backend,
    coddTarget,
    targetProbe,
    firstTargetDb: mappings[0]!.toDb,
    totalEstimatedBytes,
    readFs: deps.readFs,
  });

  const preflight: MigratePreflightReport = {
    sourceKind: options.source.kind,
    sourceDisplay:
      options.source.kind === 'archive'
        ? archiveMeta!.path
        : srcParsed!.redacted,
    targetKind: options.target.kind,
    targetDisplay:
      options.target.kind === 'codd-manifest'
        ? `${coddTarget!.deployId} (${coddTarget!.manifestPath})`
        : dstParsed!.redacted,
    sourceTunnelUsed: sourceTunnel !== undefined,
    targetTunnelUsed: targetTunnel !== undefined,
    mappings,
    includePatterns: [...(options.include ?? [])],
    excludePatterns: [...(options.exclude ?? [])],
    tools: backend.info,
    ...(sourceProbe ? { sourceVersion: sourceProbe.version.raw } : {}),
    ...(sourceProbe ? { sourceTopology: sourceProbe.topology } : {}),
    ...(sourceProbe?.replicaSetName
      ? { sourceReplicaSetName: sourceProbe.replicaSetName }
      : {}),
    targetVersion: targetProbe.version.raw,
    targetTopology: targetProbe.topology,
    ...(targetProbe.replicaSetName
      ? { targetReplicaSetName: targetProbe.replicaSetName }
      : {}),
    crossMajorVersion:
      sourceProbe !== undefined &&
      sourceProbe.version.major !== targetProbe.version.major,
    targetExistingCollections,
    sourceCollections: filteredSourceColls,
    diskChecks,
    risks,
    ...(archiveMeta ? { archiveMeta } : {}),
  };

  enforcePreflightGuards({
    preflight,
    risks,
    nonEmptyTargets,
    targetExistingCollections,
    diskChecks,
    drop: Boolean(options.drop),
    warnings,
    locale,
  });

  return {
    backend,
    preflight,
    sourceUri,
    targetAdminUri,
    dstParsed,
    coddTarget,
    targetTunnel,
    tunnels,
    knownSrcDbs,
    filteredSourceColls,
    nonEmptyTargets,
    archiveMeta,
    warnings,
    secrets,
  };
};

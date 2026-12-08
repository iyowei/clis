/**
 * `codd migrate` 参数与离线归档前置校验模块 (阶段 1 前置纯校验, 零网络与写入副作用)。
 */
import { lstatSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import { loadCoddMigrationTarget } from './migrate-codd-target.ts';
import type { CleanupManager } from './migrate-exec.ts';
import {
  type FsStatLike,
  checkDirectoryDiskSpace,
  computeFileSha256,
  formatBytes,
  isGzipFile,
  verifyGzipFile,
} from './migrate-io.ts';
import { validateDbNameForMigrate } from './migrate-namespace.ts';
import {
  type DbMapping,
  type DiskSpaceCheck,
  MigrateError,
  type MigrateOptions,
  type MigratePreflightReport,
  type MigrateRiskItem,
  type MongoEndpointProbe,
  type ParsedMongoUri,
  type ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import { parseMongoUri } from './migrate-uri.ts';

export interface ValidatedMigrateInputs {
  mappings: DbMapping[];
  srcParsed?: ParsedMongoUri;
  dstParsed?: ParsedMongoUri;
  coddTarget?: ResolvedCoddMigrationTarget;
}

export const assertNotCancelled = (
  cleanup: CleanupManager,
  locale?: CoddLocale,
): void => {
  if (cleanup.cancelled) {
    throw new MigrateError(
      'CANCELLED',
      loc(locale, '迁移已取消', 'Migration cancelled'),
    );
  }
};

export const validateArchiveFile = async (
  rawPath: string,
  locale?: CoddLocale,
  signal?: AbortSignal,
): Promise<{
  path: string;
  sizeBytes: number;
  gzipped: boolean;
  sha256: string;
}> => {
  const absPath = resolve(rawPath);
  let lst;
  try {
    lst = lstatSync(absPath);
  } catch {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `找不到离线归档文件: ${absPath}`,
        `Offline archive file not found: ${absPath}`,
      ),
    );
  }
  const st = lst.isSymbolicLink() ? statSync(absPath) : lst;
  if (!st.isFile() || st.size === 0) {
    throw new MigrateError(
      'INTEGRITY_FAILED',
      loc(
        locale,
        `离线归档文件必须是大小 > 0 的普通文件: ${absPath}`,
        `Offline archive must be a non-empty regular file: ${absPath}`,
      ),
    );
  }
  const gzipped = isGzipFile(absPath);
  if (gzipped) {
    try {
      await verifyGzipFile(absPath, signal);
    } catch (err) {
      if (signal?.aborted) {
        throw new MigrateError(
          'CANCELLED',
          loc(locale, '迁移已取消', 'Migration cancelled'),
        );
      }
      const detail = err instanceof Error ? err.message : String(err);
      throw new MigrateError(
        'INTEGRITY_FAILED',
        loc(
          locale,
          `离线归档 gzip 完整性校验失败 (${absPath}): ${detail}`,
          `Offline archive gzip integrity check failed (${absPath}): ${detail}`,
        ),
      );
    }
  }
  let sha256: string;
  try {
    sha256 = await computeFileSha256(absPath, signal);
  } catch (err) {
    if (signal?.aborted) {
      throw new MigrateError(
        'CANCELLED',
        loc(locale, '迁移已取消', 'Migration cancelled'),
      );
    }
    throw err;
  }
  return { path: absPath, sizeBytes: st.size, gzipped, sha256 };
};

const validateSourceInput = (
  opts: MigrateOptions,
): ParsedMongoUri | undefined => {
  const { locale } = opts;
  if (opts.source.kind === 'archive') {
    if (opts.stream) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          '--from-archive 离线归档模式不支持与 --stream 同时使用',
          '--from-archive cannot be combined with --stream',
        ),
      );
    }
    if (opts.oplog) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          '--from-archive 离线归档模式不支持与 --oplog 同时使用',
          '--from-archive cannot be combined with --oplog',
        ),
      );
    }
    if (opts.stripDeprecatedIndexOptions) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          '--from-archive 离线归档模式无法预读在线源库索引定义, 不支持 --strip-deprecated-index-options; 如遇旧索引选项不兼容请使用 --no-index-restore 并于恢复后手动重建索引',
          '--from-archive cannot inspect live source index specs, so --strip-deprecated-index-options is unsupported; use --no-index-restore and recreate indexes after restore',
        ),
      );
    }
    return undefined;
  }
  const srcParsed = parseMongoUri(opts.source.uri, locale);
  if (opts.rejectInlineUriPassword !== false && srcParsed.hasInlinePassword) {
    throw new MigrateError(
      'INSECURE_URI',
      loc(
        locale,
        `禁止在命令行 --from URI 中内联明文密码 (${srcParsed.redacted}); 请改用环境变量 CODD_FROM_PASSWORD 或交互无回显输入`,
        `Inline passwords in --from URI are forbidden (${srcParsed.redacted}); supply the password via CODD_FROM_PASSWORD or interactive no-echo prompt`,
      ),
    );
  }
  if (opts.source.sshTarget && srcParsed.scheme === 'mongodb+srv') {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'mongodb+srv:// 动态 DNS 集群不支持直接走 --from-ssh 单点隧道, 请改用具体主机 mongodb://<host>:<port>',
        'mongodb+srv:// cannot be combined with --from-ssh; specify a concrete mongodb://<host>:<port> seed host',
      ),
    );
  }
  return srcParsed;
};

const validateTargetInput = (
  opts: MigrateOptions,
  mappings: readonly DbMapping[],
): { dstParsed?: ParsedMongoUri; coddTarget?: ResolvedCoddMigrationTarget } => {
  const { locale } = opts;
  if (opts.target.kind === 'uri') {
    const dstParsed = parseMongoUri(opts.target.uri, locale);
    if (opts.rejectInlineUriPassword !== false && dstParsed.hasInlinePassword) {
      throw new MigrateError(
        'INSECURE_URI',
        loc(
          locale,
          `禁止在命令行 --to URI 中内联明文密码 (${dstParsed.redacted}); 请改用环境变量 CODD_TO_PASSWORD 或交互无回显输入`,
          `Inline passwords in --to URI are forbidden (${dstParsed.redacted}); supply the password via CODD_TO_PASSWORD or interactive no-echo prompt`,
        ),
      );
    }
    if (opts.target.sshTarget && dstParsed.scheme === 'mongodb+srv') {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          'mongodb+srv:// 动态 DNS 集群不支持直接走 --to-ssh 单点隧道, 请改用具体主机 mongodb://<host>:<port>',
          'mongodb+srv:// cannot be combined with --to-ssh; specify a concrete mongodb://<host>:<port> seed host',
        ),
      );
    }
    if (opts.postBackup) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          '--post-backup 仅在 --to 指向 codd Podman 部署清单时可用',
          '--post-backup is only supported when --to points to a codd Podman deploy manifest',
        ),
      );
    }
    return { dstParsed };
  }

  const coddTarget = loadCoddMigrationTarget({
    ...opts.target,
    sshTargetOverride: opts.target.sshTarget,
    mappings,
    locale,
  });
  if (
    opts.postBackup &&
    coddTarget.mode !== 'single' &&
    coddTarget.mode !== 'replica-set'
  ) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `--post-backup 仅支持 codd Podman 拓扑 (single / replica-set), 当前目标为 ${coddTarget.mode}`,
        `--post-backup only supports codd Podman topologies (single / replica-set), got ${coddTarget.mode}`,
      ),
    );
  }
  return { coddTarget };
};

export const validateCoreInputs = (
  opts: MigrateOptions,
): ValidatedMigrateInputs => {
  const { locale } = opts;
  if (!opts.mappings || opts.mappings.length === 0) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        '至少需要指定 1 组数据库迁移映射 (--from-db / --map)',
        'At least one database mapping (--from-db / --map) is required',
      ),
    );
  }

  const seenFrom = new Set<string>();
  const seenTo = new Set<string>();
  const mappings: DbMapping[] = [];
  for (const m of opts.mappings) {
    const fromDb = validateDbNameForMigrate(m.fromDb, 'source', locale);
    const toDb = validateDbNameForMigrate(m.toDb, 'target', locale);
    if (seenFrom.has(fromDb)) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `存在重复源库名: '${fromDb}'`,
          `Duplicate source DB: '${fromDb}'`,
        ),
      );
    }
    if (seenTo.has(toDb)) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `存在重复目标库名: '${toDb}'`,
          `Duplicate target DB: '${toDb}'`,
        ),
      );
    }
    seenFrom.add(fromDb);
    seenTo.add(toDb);
    mappings.push({ fromDb, toDb });
  }

  const srcParsed = validateSourceInput(opts);
  const { dstParsed, coddTarget } = validateTargetInput(opts, mappings);

  if (opts.oplog) {
    const anyRenamed = mappings.some((m) => m.fromDb !== m.toDb);
    const hasFilter =
      (opts.include?.length ?? 0) > 0 || (opts.exclude?.length ?? 0) > 0;
    if (anyRenamed || hasFilter) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          'MongoDB --oplog / --oplogReplay 无法与改库名 (--to-db / --map) 或集合过滤 (--include / --exclude) 同时使用; 请改为维护窗口停写冷迁移后省略 --oplog',
          'MongoDB --oplog / --oplogReplay cannot be combined with DB rename or collection filters (--include/--exclude); use a maintenance write-freeze window without --oplog',
        ),
      );
    }
  }

  return { mappings, srcParsed, dstParsed, coddTarget };
};

export const runPreflightDiskChecks = async (opts: {
  options: MigrateOptions;
  backend?: ToolBackend;
  coddTarget?: ResolvedCoddMigrationTarget;
  targetProbe: MongoEndpointProbe;
  firstTargetDb: string;
  totalEstimatedBytes: number;
  readFs?: (path: string) => Promise<FsStatLike>;
}): Promise<DiskSpaceCheck[]> => {
  const {
    options,
    backend,
    coddTarget,
    targetProbe,
    firstTargetDb,
    totalEstimatedBytes,
    readFs,
  } = opts;
  const diskChecks: DiskSpaceCheck[] = [];
  const minFreeMb = options.minFreeMb ?? coddTarget?.backupMinFreeMb ?? 256;
  const usesRemoteDirectDump = Boolean(backend?.runMongodumpRemote);
  if (
    !options.stream &&
    options.source.kind === 'uri' &&
    !usesRemoteDirectDump
  ) {
    const localCheck = await checkDirectoryDiskSpace({
      dir: tmpdir(),
      minFreeMb,
      estimatedBytes: Math.ceil(totalEstimatedBytes * 1.5),
      readFs,
    });
    diskChecks.push({
      location: 'local-temp',
      pathOrLabel: tmpdir(),
      ...localCheck,
    });
  }
  if (!options.stream && backend?.checkRemoteStagingDiskSpace) {
    const remoteCheck = await backend.checkRemoteStagingDiskSpace({
      minFreeMb,
      estimatedBytes: Math.ceil(totalEstimatedBytes * 1.5),
    });
    if (remoteCheck !== null) {
      diskChecks.push(remoteCheck);
    }
  }
  const dbStats = targetProbe.databases[firstTargetDb];
  if (
    dbStats?.fsTotalSizeBytes !== undefined &&
    dbStats.fsTotalSizeBytes > 0 &&
    dbStats?.fsUsedSizeBytes !== undefined
  ) {
    const avail = Math.max(
      0,
      dbStats.fsTotalSizeBytes - dbStats.fsUsedSizeBytes,
    );
    const reqBytes = Math.ceil(totalEstimatedBytes * 1.5);
    diskChecks.push({
      location: 'target-storage',
      pathOrLabel: 'target mongod storage',
      availableBytes: avail,
      requiredBytes: reqBytes,
      sufficient: avail >= reqBytes,
    });
  }
  return diskChecks;
};

export const enforcePreflightGuards = (opts: {
  preflight: MigratePreflightReport;
  risks: readonly MigrateRiskItem[];
  nonEmptyTargets: readonly string[];
  targetExistingCollections: Readonly<Record<string, string[]>>;
  diskChecks: readonly DiskSpaceCheck[];
  drop: boolean;
  warnings: string[];
  locale?: CoddLocale;
}): void => {
  const {
    preflight,
    risks,
    nonEmptyTargets,
    targetExistingCollections,
    diskChecks,
    drop,
    warnings,
    locale,
  } = opts;

  const blockingRisks = risks.filter((r) => r.severity === 'block');
  if (blockingRisks.length > 0) {
    const lines = blockingRisks.map(
      (r) => `- ${r.message}${r.suggestion ? ` (${r.suggestion})` : ''}`,
    );
    throw new MigrateError(
      'INCOMPATIBLE_INDEX',
      loc(
        locale,
        `Preflight 检出 ${blockingRisks.length} 项跨版本不兼容索引, 已拦截迁移:\n${lines.join('\n')}`,
        `Preflight blocked migration due to ${blockingRisks.length} incompatible index issue(s):\n${lines.join('\n')}`,
      ),
      { risks: blockingRisks, preflight },
    );
  }

  if (nonEmptyTargets.length > 0 && !drop) {
    const detail = nonEmptyTargets
      .map(
        (db) =>
          `${db}: [${(targetExistingCollections[db] ?? []).slice(0, 6).join(', ')}]`,
      )
      .join('; ');
    throw new MigrateError(
      'TARGET_NOT_EMPTY',
      loc(
        locale,
        `目标数据库非空, 默认拒绝写入以防覆盖生产数据 (${detail})。如需清空同名集合后覆写请显式传入 --drop (绝不执行 dropDatabase)`,
        `Target database is not empty; refused to write by default (${detail}). Pass --drop to drop matching collections before restore (dropDatabase is never executed)`,
      ),
      { targetExistingCollections, preflight },
    );
  }
  if (nonEmptyTargets.length > 0 && drop) {
    warnings.push(
      loc(
        locale,
        `已启用 --drop: 将仅清空目标库同名集合后覆写 (不执行 dropDatabase): ${nonEmptyTargets.join(', ')}`,
        `--drop enabled: matching collections in target DB(s) will be dropped before restore (dropDatabase is never executed): ${nonEmptyTargets.join(', ')}`,
      ),
    );
  }

  const failedDisk = diskChecks.find((d) => !d.sufficient);
  if (failedDisk) {
    throw new MigrateError(
      'INSUFFICIENT_DISK_SPACE',
      loc(
        locale,
        `磁盘空间不足 (${failedDisk.pathOrLabel}): 当前剩余 ${formatBytes(failedDisk.availableBytes)}, 低于安全下限 ${formatBytes(failedDisk.requiredBytes)}`,
        `Insufficient disk space (${failedDisk.pathOrLabel}): ${formatBytes(failedDisk.availableBytes)} available, required ${formatBytes(failedDisk.requiredBytes)}`,
      ),
      { diskCheck: failedDisk, preflight },
    );
  }

  for (const r of risks) {
    if (r.severity === 'warn') warnings.push(r.message);
  }
};

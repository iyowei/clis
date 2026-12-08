/**
 * `codd migrate` 阶段 2-3 (安全导出/完整性校验与命名空间映射恢复) 执行模块:
 * - 单库/多库常规模式: 按映射独立导出与 `--nsInclude`/`--nsFrom`/`--nsTo` 精确恢复, 零匹配集合安全跳过 (绝不空参调 `mongorestore`);
 * - 副本集 `--oplog` 模式: 全实例仅执行一次 `mongodump --oplog` 与一次 `mongorestore --oplogReplay` (`nsArgs: []`);
 * - 远端容器直导模式 (`runMongodumpRemote`): 在远端 `mongo-tools` 容器直接安全落盘验通并恢复, 省去跨机二次中转。
 */
import { chmod, stat } from 'node:fs/promises';
import { join } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { extractCrossVersionWarnings } from './migrate-compat.ts';
import type { CleanupManager } from './migrate-exec.ts';
import { computeFileSha256, verifyGzipFile } from './migrate-io.ts';
import { buildMongorestoreNsArgs } from './migrate-namespace.ts';
import type { PreflightContext } from './migrate-preflight.ts';
import { recreateSanitizedDbIndexes } from './migrate-probe.ts';
import {
  type ArchiveTransferResult,
  type DbMapping,
  MigrateError,
  type MigrateOptions,
} from './migrate-types.ts';

const emitStageProgress = (
  opts: MigrateOptions,
  stage: 2 | 3,
  phase: 'export' | 'restore',
  message: string,
): void => {
  opts.onProgress?.({ stage, phase, message });
};

const verifyLocalStagedArchive = async (opts: {
  archivePath: string;
  label: string;
  cleanup: CleanupManager;
  locale?: CoddLocale;
}): Promise<{ sizeBytes: number; sha256: string }> => {
  const { archivePath, label, cleanup, locale } = opts;
  const throwIfCancelled = (): void => {
    if (cleanup.cancelled) {
      throw new MigrateError(
        'CANCELLED',
        loc(locale, '迁移已取消', 'Migration cancelled'),
      );
    }
  };
  await chmod(archivePath, 0o600).catch(() => undefined);
  const st = await stat(archivePath);
  if (st.size === 0) {
    throw new MigrateError(
      'INTEGRITY_FAILED',
      loc(
        locale,
        `导出的归档文件为空 (0 字节): ${label}`,
        `Dumped archive is empty (0 bytes): ${label}`,
      ),
    );
  }
  try {
    await verifyGzipFile(archivePath, cleanup.signal);
  } catch (err) {
    throwIfCancelled();
    const detail = err instanceof Error ? err.message : String(err);
    throw new MigrateError(
      'INTEGRITY_FAILED',
      loc(
        locale,
        `导出归档 gzip 完整性校验失败 (${label}): ${detail}`,
        `Dumped archive gzip integrity check failed (${label}): ${detail}`,
      ),
    );
  }
  try {
    return {
      sizeBytes: st.size,
      sha256: await computeFileSha256(archivePath, cleanup.signal),
    };
  } catch (err) {
    throwIfCancelled();
    throw err;
  }
};

interface CoreTransferInput {
  options: MigrateOptions;
  ctx: PreflightContext;
  cleanup: CleanupManager;
  label: string;
  fromDb?: string;
  archiveFileName: string;
  stagedDirPath: string | null;
  nsArgs: readonly string[];
  oplog: boolean;
  effectiveNoIndexRestore: boolean;
  crossVersionWarnings: string[];
}

interface CoreTransferSummary {
  mode: 'staged' | 'stream' | 'offline-archive';
  localArchivePath?: string;
  sizeBytes: number;
  gzipVerified: boolean;
  localSha256: string;
  remoteSha256?: string;
  remoteSha256Matched?: boolean;
}

const executeRestoreWithWarnings = async (
  input: CoreTransferInput,
  archivePath: string,
  gzipped: boolean,
  stageMsgZh: string,
  stageMsgEn: string,
): Promise<void> => {
  emitStageProgress(
    input.options,
    3,
    'restore',
    loc(input.options.locale, stageMsgZh, stageMsgEn),
  );
  const restoreRes = await input.ctx.backend.runMongorestore({
    uri: input.ctx.targetAdminUri,
    archivePath,
    gzipped,
    nsArgs: input.nsArgs,
    drop: Boolean(input.options.drop),
    noIndexRestore: input.effectiveNoIndexRestore,
    oplogReplay: input.oplog,
    secrets: input.ctx.secrets,
  });
  input.crossVersionWarnings.push(
    ...extractCrossVersionWarnings(restoreRes.stderr),
  );
};

const runRemoteDirectDumpRestore = async (
  input: CoreTransferInput,
): Promise<CoreTransferSummary> => {
  const { options, ctx, label, fromDb, oplog } = input;
  emitStageProgress(
    options,
    2,
    'export',
    loc(
      options.locale,
      `阶段 2/5: 远端容器安全导出 ${label} 并校验 gzip 与 SHA-256...`,
      `Stage 2/5: Dumping ${label} in remote mongo-tools container and verifying gzip + SHA-256...`,
    ),
  );
  const dumped = await ctx.backend.runMongodumpRemote!({
    uri: ctx.sourceUri!,
    fromDb: oplog ? undefined : fromDb,
    oplog,
    secrets: ctx.secrets,
  });
  try {
    await executeRestoreWithWarnings(
      input,
      dumped.remotePath,
      true,
      `阶段 3/5: 远端容器恢复 ${label}...`,
      `Stage 3/5: Restoring ${label} in remote mongo-tools container...`,
    );
  } finally {
    await dumped.cleanupRemote();
  }
  return {
    mode: 'staged',
    sizeBytes: dumped.sizeBytes,
    gzipVerified: true,
    localSha256: dumped.sha256,
    remoteSha256: dumped.sha256,
    remoteSha256Matched: true,
  };
};

const runStagedOrOfflineTransfer = async (
  input: CoreTransferInput,
): Promise<CoreTransferSummary> => {
  const {
    options,
    ctx,
    cleanup,
    label,
    fromDb,
    archiveFileName,
    stagedDirPath,
    oplog,
  } = input;
  const locale = options.locale;
  let localArchivePath: string;
  let gzipped: boolean;
  let sizeBytes: number;
  let localSha256: string;

  if (options.source.kind === 'archive' && ctx.archiveMeta) {
    emitStageProgress(
      options,
      2,
      'export',
      loc(
        locale,
        `阶段 2/5: 离线归档完整性校验通过 (${label})`,
        `Stage 2/5: Offline archive integrity verified (${label})`,
      ),
    );
    localArchivePath = ctx.archiveMeta.path;
    gzipped = ctx.archiveMeta.gzipped;
    sizeBytes = ctx.archiveMeta.sizeBytes;
    localSha256 = ctx.archiveMeta.sha256;
  } else {
    emitStageProgress(
      options,
      2,
      'export',
      loc(
        locale,
        `阶段 2/5: 安全导出 ${label} 并校验 gzip 与 SHA-256...`,
        `Stage 2/5: Dumping ${label} and verifying gzip + SHA-256...`,
      ),
    );
    localArchivePath = join(stagedDirPath!, archiveFileName);
    await ctx.backend.runMongodump({
      uri: ctx.sourceUri!,
      fromDb: oplog ? undefined : fromDb,
      archivePath: localArchivePath,
      oplog,
      secrets: ctx.secrets,
    });
    const verified = await verifyLocalStagedArchive({
      archivePath: localArchivePath,
      label,
      cleanup,
      locale,
    });
    sizeBytes = verified.sizeBytes;
    localSha256 = verified.sha256;
    gzipped = true;
  }

  let restoreArchivePath = localArchivePath;
  let remoteSha256: string | undefined;
  let remoteSha256Matched: boolean | undefined;
  let cleanupRemote: (() => Promise<void>) | undefined;

  if (
    ctx.backend.requiresRemoteArchiveTransfer &&
    ctx.backend.transferArchiveToRemote
  ) {
    const transferred = await ctx.backend.transferArchiveToRemote({
      localPath: localArchivePath,
      expectedSha256: localSha256,
    });
    restoreArchivePath = transferred.remotePath;
    remoteSha256 = transferred.remoteSha256;
    remoteSha256Matched =
      transferred.remoteSha256.toLowerCase() === localSha256.toLowerCase();
    cleanupRemote = transferred.cleanupRemote;
    if (!remoteSha256Matched) {
      await cleanupRemote();
      throw new MigrateError(
        'INTEGRITY_FAILED',
        loc(
          locale,
          `跨主机归档 SHA-256 校验不一致! 本地=${localSha256}, 远端=${remoteSha256 || '(空)'}; 已中止恢复`,
          `Cross-host archive SHA-256 mismatch! local=${localSha256}, remote=${remoteSha256 || '(empty)'}; aborted restore`,
        ),
        { localSha256, remoteSha256 },
      );
    }
  }

  try {
    await executeRestoreWithWarnings(
      input,
      restoreArchivePath,
      gzipped,
      `阶段 3/5: 命名空间映射恢复 ${label}...`,
      `Stage 3/5: Restoring ${label}...`,
    );
  } finally {
    await cleanupRemote?.();
  }

  return {
    mode: options.source.kind === 'archive' ? 'offline-archive' : 'staged',
    ...(options.source.kind === 'uri' ? { localArchivePath } : {}),
    sizeBytes,
    gzipVerified: gzipped,
    localSha256,
    ...(remoteSha256 !== undefined ? { remoteSha256 } : {}),
    ...(remoteSha256Matched !== undefined ? { remoteSha256Matched } : {}),
  };
};

const runCoreDumpAndRestore = async (
  input: CoreTransferInput,
): Promise<CoreTransferSummary> => {
  const {
    options,
    ctx,
    label,
    fromDb,
    nsArgs,
    oplog,
    effectiveNoIndexRestore,
    crossVersionWarnings,
  } = input;
  const locale = options.locale;

  if (!oplog && nsArgs.length === 0) {
    throw new MigrateError(
      'MIGRATE_ERROR',
      loc(
        locale,
        `内部防线拦截: 缺少命名空间过滤参数 (${label}), 拒绝调用 mongorestore`,
        `Internal guard: refusing to run mongorestore with empty namespace args (${label})`,
      ),
    );
  }

  if (options.stream && ctx.sourceUri) {
    emitStageProgress(
      options,
      2,
      'export',
      loc(
        locale,
        `阶段 2-3/5: 流式迁移 ${label}...`,
        `Stages 2-3/5: Streaming ${label}...`,
      ),
    );
    const streamed = await ctx.backend.runStreamDumpRestore({
      sourceUri: ctx.sourceUri,
      targetUri: ctx.targetAdminUri,
      fromDb: oplog ? undefined : fromDb,
      oplog,
      nsArgs,
      drop: Boolean(options.drop),
      noIndexRestore: effectiveNoIndexRestore,
      oplogReplay: oplog,
      secrets: ctx.secrets,
    });
    crossVersionWarnings.push(
      ...extractCrossVersionWarnings(streamed.restoreStderr),
    );
    return {
      mode: 'stream',
      sizeBytes: streamed.bytesStreamed,
      gzipVerified: true,
      localSha256: streamed.sha256,
    };
  }

  if (options.source.kind === 'uri' && ctx.backend.runMongodumpRemote) {
    return await runRemoteDirectDumpRestore(input);
  }
  return await runStagedOrOfflineTransfer(input);
};

const recreateIndexesIfRequested = async (
  options: MigrateOptions,
  ctx: PreflightContext,
  mappings: readonly DbMapping[],
): Promise<void> => {
  if (!options.stripDeprecatedIndexOptions || options.noIndexRestore) return;
  for (const m of mappings) {
    const discovered = ctx.filteredSourceColls[m.fromDb];
    if (discovered === undefined) continue;
    await recreateSanitizedDbIndexes({
      backend: ctx.backend,
      adminUri: ctx.targetAdminUri,
      toDb: m.toDb,
      sourceCollections: discovered,
      secrets: ctx.secrets,
    });
  }
};

/** 副本集 `--oplog` 全实例一致快照单次导出与 `--oplogReplay` 恢复 */
export const executeOplogTransferAndRestore = async (opts: {
  options: MigrateOptions;
  ctx: PreflightContext;
  cleanup: CleanupManager;
  mappings: readonly DbMapping[];
  stagedDirPath: string | null;
  crossVersionWarnings: string[];
}): Promise<ArchiveTransferResult[]> => {
  const { options, ctx, mappings } = opts;
  const effectiveNoIndexRestore = Boolean(
    options.noIndexRestore || options.stripDeprecatedIndexOptions,
  );
  const core = await runCoreDumpAndRestore({
    ...opts,
    label: `${mappings.map((m) => m.fromDb).join(', ')} (--oplog)`,
    archiveFileName: 'mig-oplog-snapshot.archive.gz',
    nsArgs: [],
    oplog: true,
    effectiveNoIndexRestore,
  });
  await recreateIndexesIfRequested(options, ctx, mappings);
  return mappings.map((m) => ({ fromDb: m.fromDb, toDb: m.toDb, ...core }));
};

/** 常规按库导出与精确命名空间映射恢复 (空匹配集合直接安全跳过) */
export const executeMappingTransferAndRestore = async (opts: {
  options: MigrateOptions;
  ctx: PreflightContext;
  cleanup: CleanupManager;
  mapping: DbMapping;
  idx: number;
  stagedDirPath: string | null;
  crossVersionWarnings: string[];
}): Promise<ArchiveTransferResult> => {
  const { options, ctx, mapping, idx } = opts;
  const discovered =
    options.source.kind === 'uri'
      ? ctx.filteredSourceColls[mapping.fromDb]
      : undefined;
  const nsArgs = buildMongorestoreNsArgs({
    mapping,
    knownSrcDbs: ctx.knownSrcDbs,
    discoveredCollections: discovered,
    includePatterns: options.include ?? [],
    excludePatterns: options.exclude ?? [],
  });

  if (nsArgs.length === 0) {
    ctx.warnings.push(
      loc(
        options.locale,
        `映射 ${mapping.fromDb} -> ${mapping.toDb} 过滤后无待迁移集合 (0 个匹配), 已安全跳过导出与恢复`,
        `Mapping ${mapping.fromDb} -> ${mapping.toDb} has 0 matching collections after filters; skipped dump and restore safely`,
      ),
    );
    let skippedMode: 'staged' | 'stream' | 'offline-archive' = 'staged';
    if (options.source.kind === 'archive') skippedMode = 'offline-archive';
    else if (options.stream) skippedMode = 'stream';
    return {
      fromDb: mapping.fromDb,
      toDb: mapping.toDb,
      mode: skippedMode,
      sizeBytes: 0,
      gzipVerified: true,
      localSha256: '',
    };
  }

  const effectiveNoIndexRestore = Boolean(
    options.noIndexRestore || options.stripDeprecatedIndexOptions,
  );
  const core = await runCoreDumpAndRestore({
    ...opts,
    label: `${mapping.fromDb} -> ${mapping.toDb}`,
    fromDb: mapping.fromDb,
    archiveFileName: `mig-${idx}-${mapping.fromDb}.archive.gz`,
    nsArgs,
    oplog: false,
    effectiveNoIndexRestore,
  });
  await recreateIndexesIfRequested(options, ctx, [mapping]);
  return { fromDb: mapping.fromDb, toDb: mapping.toDb, ...core };
};

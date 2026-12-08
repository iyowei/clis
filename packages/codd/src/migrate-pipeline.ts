/**
 * `codd migrate` 5 阶段核心编排器:
 * 阶段 1 (Preflight) -> 阶段 2 (安全导出/完整性校验) -> 阶段 3 (命名空间映射恢复)
 * -> 阶段 4 (目标业务账号后置对账验真) -> 阶段 5 (清理 + 可选 `make backup`)。
 */
import { loc } from './locale.ts';
import { createCleanupManager } from './migrate-exec.ts';
import { createStagingTempDir } from './migrate-io.ts';
import {
  type MigratePipelineDeps,
  executePreflightStage,
} from './migrate-preflight.ts';
import { runReconcileStage } from './migrate-reconcile.ts';
import {
  executeMappingTransferAndRestore,
  executeOplogTransferAndRestore,
} from './migrate-transfer.ts';
import type { SshTunnelHandle } from './migrate-tunnel.ts';
import {
  type ArchiveTransferResult,
  MigrateError,
  type MigrateOptions,
  type MigrateResult,
  type PostBackupResult,
} from './migrate-types.ts';
import { redactMongoUris } from './migrate-uri.ts';
import { assertNotCancelled, validateCoreInputs } from './migrate-validate.ts';

export type { MigratePipelineDeps };

const emitProgress = (
  opts: MigrateOptions,
  stage: 1 | 2 | 3 | 4 | 5,
  phase: 'preflight' | 'export' | 'restore' | 'reconcile' | 'cleanup',
  message: string,
): void => {
  opts.onProgress?.({ stage, phase, message });
};

const collectRedactionSecrets = (
  opts: MigrateOptions,
  validated: ReturnType<typeof validateCoreInputs>,
): string[] => {
  const secrets: string[] = [];
  if (opts.source.kind === 'uri' && opts.source.password) {
    secrets.push(opts.source.password);
  }
  if (opts.target.kind === 'uri' && opts.target.password) {
    secrets.push(opts.target.password);
  }
  if (validated.coddTarget) {
    if (validated.coddTarget.rootPassword) {
      secrets.push(validated.coddTarget.rootPassword);
    }
    for (const app of Object.values(validated.coddTarget.apps)) {
      if (app.password) secrets.push(app.password);
    }
  }
  return secrets;
};

const wrapPipelineError = (
  err: unknown,
  secrets: readonly string[],
  keptDir: string | null,
  locale?: MigrateOptions['locale'],
): MigrateError => {
  const keptSuffix = keptDir
    ? loc(
        locale,
        `\n已按 --keep-archive 保留临时归档目录以便排障: ${keptDir} (0600 凭据文件已销毁)`,
        `\nPreserved temporary archive directory per --keep-archive: ${keptDir} (0600 credential files removed)`,
      )
    : '';
  if (err instanceof MigrateError) {
    return new MigrateError(
      err.code,
      `${redactMongoUris(err.message, secrets)}${keptSuffix}`,
      {
        ...err.details,
        ...(keptDir ? { preservedArchiveDir: keptDir } : {}),
      },
    );
  }
  const rawMsg = err instanceof Error ? err.message : String(err);
  return new MigrateError(
    'MIGRATE_ERROR',
    `${redactMongoUris(rawMsg, secrets)}${keptSuffix}`,
  );
};

/** 执行完整 5 阶段安全数据库迁移 */
export const runMigratePipeline = async (
  opts: MigrateOptions,
  deps: MigratePipelineDeps = {},
): Promise<MigrateResult> => {
  const startedAt = Date.now();
  const locale = opts.locale;
  const crossVersionWarnings: string[] = [];
  const preservedArchives: string[] = [];

  const validated = validateCoreInputs(opts);
  const cleanup = createCleanupManager(opts.signal);
  const tunnels: SshTunnelHandle[] = [];
  const secrets = collectRedactionSecrets(opts, validated);

  let stagedDir: {
    dir: string;
    release: () => Promise<void>;
    detachFromCleanup: () => void;
  } | null = null;
  let keepStagedFiles = false;

  try {
    emitProgress(
      opts,
      1,
      'preflight',
      loc(
        locale,
        '阶段 1/5: 执行 Preflight 体检...',
        'Stage 1/5: Running Preflight checks...',
      ),
    );
    const ctx = await executePreflightStage({
      options: opts,
      validated,
      cleanup,
      tunnels,
      secrets,
      deps,
    });

    if (opts.dryRun) {
      return {
        ok: true,
        dryRun: true,
        preflight: ctx.preflight,
        transfers: [],
        crossVersionWarnings: [],
        reconciled: [],
        preservedArchives: [],
        warnings: ctx.warnings,
        durationMs: Date.now() - startedAt,
      };
    }

    if (ctx.nonEmptyTargets.length > 0 && opts.drop && opts.confirmDrop) {
      const ok = await opts.confirmDrop(
        ctx.preflight.targetExistingCollections,
      );
      if (!ok) {
        throw new MigrateError(
          'CANCELLED',
          loc(
            locale,
            '用户取消了 --drop 覆写操作',
            'User cancelled --drop overwrite',
          ),
        );
      }
    }

    const needsLocalStagedDir =
      !opts.stream &&
      opts.source.kind === 'uri' &&
      !ctx.backend.runMongodumpRemote;
    if (needsLocalStagedDir) {
      stagedDir = await createStagingTempDir(cleanup);
    }

    const transfers: ArchiveTransferResult[] = [];
    if (opts.oplog) {
      assertNotCancelled(cleanup, locale);
      transfers.push(
        ...(await executeOplogTransferAndRestore({
          options: opts,
          ctx,
          cleanup,
          mappings: validated.mappings,
          stagedDirPath: stagedDir?.dir ?? null,
          crossVersionWarnings,
        })),
      );
    } else {
      for (let idx = 0; idx < validated.mappings.length; idx += 1) {
        assertNotCancelled(cleanup, locale);
        transfers.push(
          await executeMappingTransferAndRestore({
            options: opts,
            ctx,
            cleanup,
            mapping: validated.mappings[idx]!,
            idx,
            stagedDirPath: stagedDir?.dir ?? null,
            crossVersionWarnings,
          }),
        );
      }
    }

    emitProgress(
      opts,
      4,
      'reconcile',
      loc(
        locale,
        '阶段 4/5: 使用目标业务账号逐集合对账与权限验真...',
        'Stage 4/5: Reconciling collections, doc counts & indexes with target app credentials...',
      ),
    );
    const reconciled = await runReconcileStage({
      options: opts,
      ctx,
      mappings: validated.mappings,
      cleanup,
    });

    emitProgress(
      opts,
      5,
      'cleanup',
      loc(
        locale,
        '阶段 5/5: 清理临时归档与 SSH 隧道...',
        'Stage 5/5: Cleaning temporary archives and closing SSH tunnels...',
      ),
    );
    let postBackup: PostBackupResult | undefined;
    if (opts.postBackup && ctx.coddTarget && ctx.backend.runPostBackup) {
      const output = await ctx.backend.runPostBackup(ctx.coddTarget);
      postBackup = {
        executed: true,
        stackDir: ctx.coddTarget.stackDir,
        output,
      };
    }

    if (opts.keepArchive && stagedDir !== null) {
      keepStagedFiles = true;
      for (const tr of transfers) {
        if (tr.localArchivePath) {
          tr.preservedArchivePath = tr.localArchivePath;
          preservedArchives.push(tr.localArchivePath);
        }
      }
    }

    return {
      ok: true,
      dryRun: false,
      preflight: ctx.preflight,
      transfers,
      crossVersionWarnings,
      reconciled,
      ...(postBackup ? { postBackup } : {}),
      preservedArchives,
      warnings: ctx.warnings,
      durationMs: Date.now() - startedAt,
    };
  } catch (err) {
    const isCancelled = err instanceof MigrateError && err.code === 'CANCELLED';
    if (opts.keepArchive && stagedDir !== null && !isCancelled) {
      keepStagedFiles = true;
    }
    throw wrapPipelineError(
      err,
      secrets,
      keepStagedFiles && stagedDir !== null ? stagedDir.dir : null,
      locale,
    );
  } finally {
    if (keepStagedFiles && stagedDir !== null) {
      stagedDir.detachFromCleanup();
    } else if (stagedDir !== null) {
      await stagedDir.release();
    }
    for (const tunnel of tunnels) {
      await tunnel.close().catch(() => undefined);
    }
    await cleanup.cleanupAll();
    cleanup.dispose();
  }
};

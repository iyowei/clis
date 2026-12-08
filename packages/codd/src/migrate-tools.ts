/**
 * MongoDB 工具链自动发现与后端路由 (`local-bin` / `local-container` / `remote-codd-container`)。
 */
import { chmod, writeFile } from 'node:fs/promises';

import { type CoddLocale, loc } from './locale.ts';
import {
  type DumpExecRequest,
  type MongoshExecRequest,
  type RestoreExecRequest,
  type StreamExecRequest,
  type ToolBackend,
  extractJsonMarkerOutput,
  parseToolVersionText,
  runPostBackupHelper,
} from './migrate-backend-types.ts';
import {
  type CleanupManager,
  resolveContainerBinary,
  resolveLocalMongoBinary,
  withTempSecretConfigFile,
  wrapRedactedError,
} from './migrate-exec.ts';
import { spawnChecked, spawnStreamingPipe } from './migrate-io.ts';
import {
  createLocalContainerBackend,
  probeContainerImageExists,
  probeContainerToolVersions,
} from './migrate-local-container.ts';
import { tryCreateRemoteCoddContainerBackend } from './migrate-remote-tools.ts';
import {
  MigrateError,
  type MigrateToolStrategy,
  type MigrateToolsInfo,
  type ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import { formatToolConfigYaml, redactMongoUris } from './migrate-uri.ts';

export type { ToolBackend };

const runLocalStreamDumpRestore = async (opts: {
  mongodump: string;
  mongorestore: string;
  req: StreamExecRequest;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
}): Promise<{
  bytesStreamed: number;
  sha256: string;
  restoreStderr: string;
}> => {
  const { mongodump, mongorestore, req, cleanup, locale } = opts;
  return await withTempSecretConfigFile(
    'codd-mig-sdump',
    formatToolConfigYaml(req.sourceUri),
    cleanup,
    async (_dDir, dumpConf) =>
      await withTempSecretConfigFile(
        'codd-mig-srestore',
        formatToolConfigYaml(req.targetUri),
        cleanup,
        async (_rDir, restoreConf) => {
          const dumpArgs = [`--config=${dumpConf}`, '--archive', '--gzip'];
          if (req.oplog) dumpArgs.push('--oplog');
          else if (req.fromDb) dumpArgs.push(`--db=${req.fromDb}`);

          const restoreArgs = [
            `--config=${restoreConf}`,
            '--archive',
            '--gzip',
            '--stopOnError',
            ...req.nsArgs,
          ];
          if (req.drop) restoreArgs.push('--drop');
          if (req.noIndexRestore) restoreArgs.push('--noIndexRestore');
          if (req.oplogReplay) restoreArgs.push('--oplogReplay');

          const piped = await spawnStreamingPipe({
            dumpBin: mongodump,
            dumpArgs,
            restoreBin: mongorestore,
            restoreArgs,
            cleanup,
          });
          if (piped.cancelled) {
            throw new MigrateError(
              'CANCELLED',
              loc(locale, '迁移已取消', 'Migration cancelled'),
            );
          }
          const restoreFailedFirst =
            piped.restoreCode !== 0 &&
            (piped.dumpCode === 0 || piped.firstFailedSide === 'restore');
          if (restoreFailedFirst) {
            throw wrapRedactedError(
              'RESTORE_FAILED',
              loc(
                locale,
                '流式 mongorestore 恢复失败',
                'Streaming mongorestore failed',
              ),
              piped.restoreStderr || piped.dumpStderr,
              req.secrets,
              locale,
            );
          }
          if (piped.dumpCode !== 0) {
            throw wrapRedactedError(
              'DUMP_FAILED',
              loc(
                locale,
                '流式 mongodump 导出失败',
                'Streaming mongodump failed',
              ),
              piped.dumpStderr || piped.restoreStderr,
              req.secrets,
              locale,
            );
          }
          return {
            bytesStreamed: piped.bytesStreamed,
            sha256: piped.sha256,
            restoreStderr: redactMongoUris(piped.restoreStderr, req.secrets),
          };
        },
      ),
  );
};

const createLocalBinBackend = (opts: {
  mongodump: string;
  mongorestore: string;
  mongosh: string;
  info: MigrateToolsInfo;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
}): ToolBackend => {
  const { mongodump, mongorestore, mongosh, info, cleanup, locale } = opts;

  return {
    info,
    requiresRemoteArchiveTransfer: false,
    async runMongoshJson<T>(req: MongoshExecRequest): Promise<T> {
      const res = await spawnChecked({
        bin: mongosh,
        args: ['--nodb', '--quiet', '--eval', req.script],
        env: { ...process.env, CODD_MONGO_URI: req.uri },
        timeoutMs: req.timeoutMs ?? 60_000,
        cleanup,
      });
      if (res.cancelled) {
        throw new MigrateError(
          'CANCELLED',
          loc(locale, '迁移已取消', 'Migration cancelled'),
        );
      }
      if (res.code !== 0) {
        throw wrapRedactedError(
          'MIGRATE_ERROR',
          loc(locale, 'mongosh 执行失败', 'mongosh execution failed'),
          res.stderr || res.stdout,
          req.secrets,
          locale,
        );
      }
      return extractJsonMarkerOutput<T>(
        res.stdout,
        res.stderr,
        req.secrets,
        locale,
      );
    },

    async runMongodump(req: DumpExecRequest): Promise<{ stderr: string }> {
      return await withTempSecretConfigFile(
        'codd-mig-dump',
        formatToolConfigYaml(req.uri),
        cleanup,
        async (_dir, confFile) => {
          const args = [
            `--config=${confFile}`,
            `--archive=${req.archivePath}`,
            '--gzip',
          ];
          if (req.oplog) args.push('--oplog');
          else if (req.fromDb) args.push(`--db=${req.fromDb}`);

          await writeFile(req.archivePath, '', { mode: 0o600 });
          await chmod(req.archivePath, 0o600).catch(() => undefined);
          const res = await spawnChecked({
            bin: mongodump,
            args,
            timeoutMs: req.timeoutMs ?? 30 * 60 * 1000,
            cleanup,
          });
          if (res.cancelled) {
            throw new MigrateError(
              'CANCELLED',
              loc(locale, '迁移已取消', 'Migration cancelled'),
            );
          }
          if (res.code !== 0) {
            throw wrapRedactedError(
              'DUMP_FAILED',
              loc(locale, 'mongodump 导出失败', 'mongodump failed'),
              res.stderr || res.stdout,
              req.secrets,
              locale,
            );
          }
          await chmod(req.archivePath, 0o600).catch(() => undefined);
          return { stderr: redactMongoUris(res.stderr, req.secrets) };
        },
      );
    },

    async runMongorestore(
      req: RestoreExecRequest,
    ): Promise<{ stderr: string }> {
      return await withTempSecretConfigFile(
        'codd-mig-restore',
        formatToolConfigYaml(req.uri),
        cleanup,
        async (_dir, confFile) => {
          const args = [
            `--config=${confFile}`,
            `--archive=${req.archivePath}`,
            '--stopOnError',
            ...req.nsArgs,
          ];
          if (req.gzipped) args.push('--gzip');
          if (req.drop) args.push('--drop');
          if (req.noIndexRestore) args.push('--noIndexRestore');
          if (req.oplogReplay) args.push('--oplogReplay');

          const res = await spawnChecked({
            bin: mongorestore,
            args,
            timeoutMs: req.timeoutMs ?? 30 * 60 * 1000,
            cleanup,
          });
          if (res.cancelled) {
            throw new MigrateError(
              'CANCELLED',
              loc(locale, '迁移已取消', 'Migration cancelled'),
            );
          }
          if (res.code !== 0) {
            throw wrapRedactedError(
              'RESTORE_FAILED',
              loc(locale, 'mongorestore 恢复失败', 'mongorestore failed'),
              res.stderr || res.stdout,
              req.secrets,
              locale,
            );
          }
          return { stderr: redactMongoUris(res.stderr, req.secrets) };
        },
      );
    },

    async runStreamDumpRestore(req: StreamExecRequest) {
      return await runLocalStreamDumpRestore({
        mongodump,
        mongorestore,
        req,
        cleanup,
        locale,
      });
    },

    async runPostBackup(coddTarget) {
      return await runPostBackupHelper(coddTarget, cleanup, locale);
    },
  };
};

/** 自动探测或按策略选择迁移工具链 (`local-bin` / `local-container` / `remote-codd-container`) */
export const resolveMigrateToolBackend = async (opts: {
  strategy: MigrateToolStrategy;
  toolsImage?: string;
  coddTarget?: ResolvedCoddMigrationTarget;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
}): Promise<ToolBackend> => {
  const { strategy, coddTarget, cleanup, locale } = opts;

  const tryLocal = async (): Promise<ToolBackend | null> => {
    const mongodump = resolveLocalMongoBinary('mongodump');
    const mongorestore = resolveLocalMongoBinary('mongorestore');
    const mongosh = resolveLocalMongoBinary('mongosh');
    if (!mongodump || !mongorestore || !mongosh) return null;

    const [dVer, rVer, sVer] = await Promise.all([
      spawnChecked({
        bin: mongodump,
        args: ['--version'],
        timeoutMs: 10_000,
        cleanup,
      }),
      spawnChecked({
        bin: mongorestore,
        args: ['--version'],
        timeoutMs: 10_000,
        cleanup,
      }),
      spawnChecked({
        bin: mongosh,
        args: ['--version'],
        timeoutMs: 10_000,
        cleanup,
      }),
    ]);
    return createLocalBinBackend({
      mongodump,
      mongorestore,
      mongosh,
      info: {
        backend: 'local-bin',
        mongodumpVersion: parseToolVersionText(dVer.stdout),
        mongorestoreVersion: parseToolVersionText(rVer.stdout),
        mongoshVersion: parseToolVersionText(sVer.stdout),
      },
      cleanup,
      locale,
    });
  };

  const tryLocalContainer = async (): Promise<ToolBackend | null> => {
    const container = resolveContainerBinary(coddTarget?.podmanBin);
    if (!container) return null;

    const candidates: string[] = opts.toolsImage
      ? [opts.toolsImage]
      : [
          ...(coddTarget?.toolsImage ? [coddTarget.toolsImage] : []),
          'mongo:9.0',
          'mongo:9.0.8',
          'mongo:8.0',
          'mongo:7.0',
        ];

    let pickedImage: string | null = null;
    for (const img of candidates) {
      if (await probeContainerImageExists(container.bin, img, cleanup)) {
        pickedImage = img;
        break;
      }
    }
    if (pickedImage === null) return null;

    const versions = await probeContainerToolVersions(
      container.bin,
      pickedImage,
      cleanup,
    );
    return createLocalContainerBackend({
      runtime: container.runtime,
      bin: container.bin,
      image: pickedImage,
      info: {
        backend: 'local-container',
        containerRuntime: container.runtime,
        toolsImage: pickedImage,
        ...versions,
      },
      cleanup,
      locale,
    });
  };

  if (strategy === 'local') {
    const local = await tryLocal();
    if (local !== null) return local;
    throw new MigrateError(
      'TOOLS_UNAVAILABLE',
      loc(
        locale,
        '本机缺少 mongodump / mongorestore / mongosh 工具 (已指定 --tools local)。请安装 MongoDB Database Tools 与 mongosh, 或改用 --tools auto / --tools container 复用容器工具镜像',
        'Local mongodump, mongorestore, or mongosh not found (--tools local). Install MongoDB Database Tools & mongosh, or use --tools auto / --tools container',
      ),
    );
  }

  if (strategy === 'container') {
    const container = await tryLocalContainer();
    if (container !== null) return container;
    if (coddTarget !== undefined) {
      const remote = await tryCreateRemoteCoddContainerBackend({
        coddTarget,
        toolsImageOverride: opts.toolsImage,
        cleanup,
        locale,
      });
      if (remote !== null) return remote;
    }
    throw new MigrateError(
      'TOOLS_UNAVAILABLE',
      loc(
        locale,
        '未找到可用的 Podman / Docker 运行时或目标栈 mongo-tools 镜像 (已指定 --tools container)。请确认容器运行时已启动且已构建目标栈工具镜像 (make tools), 或通过 --tools-image 指定镜像',
        'No usable Podman/Docker runtime or target mongo-tools image found (--tools container). Ensure the container runtime is running and build tools image (make tools) or pass --tools-image',
      ),
    );
  }

  const local = await tryLocal();
  if (local !== null) return local;

  const container = await tryLocalContainer();
  if (container !== null) return container;

  if (coddTarget !== undefined) {
    const remote = await tryCreateRemoteCoddContainerBackend({
      coddTarget,
      toolsImageOverride: opts.toolsImage,
      cleanup,
      locale,
    });
    if (remote !== null) return remote;
  }

  throw new MigrateError(
    'TOOLS_UNAVAILABLE',
    loc(
      locale,
      '未检测到可用的 MongoDB 工具链 (本机缺少 mongodump/mongorestore/mongosh, 且未发现可用的本地/远端 mongo-tools 容器)。请安装 MongoDB Database Tools 与 mongosh, 或在目标 codd 栈执行 make tools 后重试',
      'No usable MongoDB toolchain found (missing local mongodump/mongorestore/mongosh and no usable local/remote mongo-tools container). Install MongoDB Database Tools & mongosh, or run make tools on the target codd stack',
    ),
  );
};

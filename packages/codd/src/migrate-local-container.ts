/**
 * 本地容器 (`podman` / `docker`) 工具执行后端:
 * 通过只读挂载 `0700` 临时目录传 `--config=/codd-cfg/tool.yml` 与 `-e CODD_MONGO_URI` 环境变量继承,
 * 实现零凭据暴露于 `argv` / `ps aux`, 兼容 Linux (`--network=host`) 与 macOS/Windows (`host.containers.internal` / `host.docker.internal`)。
 */
import { realpathSync } from 'node:fs';
import { chmod, writeFile } from 'node:fs/promises';
import { basename, dirname } from 'node:path';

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
  withTempSecretConfigFile,
  wrapRedactedError,
} from './migrate-exec.ts';
import { spawnChecked, spawnStreamingPipe } from './migrate-io.ts';
import { MigrateError, type MigrateToolsInfo } from './migrate-types.ts';
import {
  formatToolConfigYaml,
  isLoopbackHost,
  redactMongoUris,
  rewriteMongoUriHosts,
} from './migrate-uri.ts';

interface ContainerEnvCtx {
  runtime: 'podman' | 'docker';
  bin: string;
  image: string;
  platform: NodeJS.Platform;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
}

export const rewriteLoopbackForContainer = (
  uri: string,
  runtime: 'podman' | 'docker',
  platform: NodeJS.Platform,
): string => {
  if (platform === 'linux') return uri;
  const hostAlias =
    runtime === 'podman' ? 'host.containers.internal' : 'host.docker.internal';
  return rewriteMongoUriHosts(uri, (entry) =>
    isLoopbackHost(entry.host) ? { ...entry, host: hostAlias } : entry,
  );
};

export const probeContainerImageExists = async (
  bin: string,
  image: string,
  cleanup?: CleanupManager,
): Promise<boolean> => {
  const res = await spawnChecked({
    bin,
    args: ['image', 'inspect', image],
    timeoutMs: 10_000,
    cleanup,
  });
  return res.code === 0;
};

export const probeContainerToolVersions = async (
  bin: string,
  image: string,
  cleanup?: CleanupManager,
): Promise<{
  mongodumpVersion?: string;
  mongorestoreVersion?: string;
  mongoshVersion?: string;
}> => {
  const runVer = async (tool: string): Promise<string | undefined> => {
    const res = await spawnChecked({
      bin,
      args: ['run', '--rm', '--entrypoint', '', image, tool, '--version'],
      timeoutMs: 20_000,
      cleanup,
    });
    return res.code === 0 ? parseToolVersionText(res.stdout) : undefined;
  };
  const [mongodumpVersion, mongorestoreVersion, mongoshVersion] =
    await Promise.all([
      runVer('mongodump'),
      runVer('mongorestore'),
      runVer('mongosh'),
    ]);
  return { mongodumpVersion, mongorestoreVersion, mongoshVersion };
};

const resolveRealDir = (p: string): string => {
  try {
    return realpathSync(p);
  } catch {
    return p;
  }
};

const buildBaseRunArgs = (
  ctx: ContainerEnvCtx,
  mounts: readonly string[],
  envNames: readonly string[],
  interactive = false,
): string[] => {
  const args = ['run', '--rm'];
  if (interactive) args.push('-i');
  if (ctx.platform === 'linux') {
    args.push('--network=host');
  } else if (ctx.runtime === 'docker') {
    args.push('--add-host=host.docker.internal:host-gateway');
  }
  for (const m of mounts) args.push('-v', m);
  for (const e of envNames) args.push('-e', e);
  args.push('--entrypoint', '');
  return args;
};

const runContainerMongosh = async <T>(
  ctx: ContainerEnvCtx,
  req: MongoshExecRequest,
): Promise<T> => {
  const containerUri = rewriteLoopbackForContainer(
    req.uri,
    ctx.runtime,
    ctx.platform,
  );
  const args = [
    ...buildBaseRunArgs(ctx, [], ['CODD_MONGO_URI']),
    ctx.image,
    'mongosh',
    '--nodb',
    '--quiet',
    '--eval',
    req.script,
  ];
  const res = await spawnChecked({
    bin: ctx.bin,
    args,
    env: { ...process.env, CODD_MONGO_URI: containerUri },
    timeoutMs: req.timeoutMs ?? 60_000,
    cleanup: ctx.cleanup,
  });
  if (res.cancelled) {
    throw new MigrateError(
      'CANCELLED',
      loc(ctx.locale, '迁移已取消', 'Migration cancelled'),
    );
  }
  if (res.code !== 0) {
    throw wrapRedactedError(
      'MIGRATE_ERROR',
      loc(ctx.locale, '容器内 mongosh 执行失败', 'Container mongosh failed'),
      res.stderr || res.stdout,
      req.secrets,
      ctx.locale,
    );
  }
  return extractJsonMarkerOutput<T>(
    res.stdout,
    res.stderr,
    req.secrets,
    ctx.locale,
  );
};

const runContainerDump = async (
  ctx: ContainerEnvCtx,
  req: DumpExecRequest,
): Promise<{ stderr: string }> => {
  const containerUri = rewriteLoopbackForContainer(
    req.uri,
    ctx.runtime,
    ctx.platform,
  );
  const archiveHostDir = resolveRealDir(dirname(req.archivePath));
  const archiveName = basename(req.archivePath);
  return await withTempSecretConfigFile(
    'codd-mig-cdump',
    formatToolConfigYaml(containerUri),
    ctx.cleanup,
    async (cfgDir) => {
      const args = [
        ...buildBaseRunArgs(
          ctx,
          [
            `${resolveRealDir(cfgDir)}:/codd-cfg:ro`,
            `${archiveHostDir}:/codd-work:rw`,
          ],
          [],
        ),
        ctx.image,
        'mongodump',
        '--config=/codd-cfg/tool.yml',
        `--archive=/codd-work/${archiveName}`,
        '--gzip',
      ];
      if (req.oplog) args.push('--oplog');
      else if (req.fromDb) args.push(`--db=${req.fromDb}`);

      await writeFile(req.archivePath, '', { mode: 0o600 });
      await chmod(req.archivePath, 0o600).catch(() => undefined);
      const res = await spawnChecked({
        bin: ctx.bin,
        args,
        timeoutMs: req.timeoutMs ?? 30 * 60 * 1000,
        cleanup: ctx.cleanup,
      });
      if (res.cancelled) {
        throw new MigrateError(
          'CANCELLED',
          loc(ctx.locale, '迁移已取消', 'Migration cancelled'),
        );
      }
      if (res.code !== 0) {
        throw wrapRedactedError(
          'DUMP_FAILED',
          loc(
            ctx.locale,
            '容器内 mongodump 导出失败',
            'Container mongodump failed',
          ),
          res.stderr || res.stdout,
          req.secrets,
          ctx.locale,
        );
      }
      await chmod(req.archivePath, 0o600).catch(() => undefined);
      return { stderr: redactMongoUris(res.stderr, req.secrets) };
    },
  );
};

const runContainerRestore = async (
  ctx: ContainerEnvCtx,
  req: RestoreExecRequest,
): Promise<{ stderr: string }> => {
  const containerUri = rewriteLoopbackForContainer(
    req.uri,
    ctx.runtime,
    ctx.platform,
  );
  const archiveHostDir = resolveRealDir(dirname(req.archivePath));
  const archiveName = basename(req.archivePath);
  return await withTempSecretConfigFile(
    'codd-mig-crestore',
    formatToolConfigYaml(containerUri),
    ctx.cleanup,
    async (cfgDir) => {
      const args = [
        ...buildBaseRunArgs(
          ctx,
          [
            `${resolveRealDir(cfgDir)}:/codd-cfg:ro`,
            `${archiveHostDir}:/codd-work:ro`,
          ],
          [],
        ),
        ctx.image,
        'mongorestore',
        '--config=/codd-cfg/tool.yml',
        `--archive=/codd-work/${archiveName}`,
        '--stopOnError',
        ...req.nsArgs,
      ];
      if (req.gzipped) args.push('--gzip');
      if (req.drop) args.push('--drop');
      if (req.noIndexRestore) args.push('--noIndexRestore');
      if (req.oplogReplay) args.push('--oplogReplay');

      const res = await spawnChecked({
        bin: ctx.bin,
        args,
        timeoutMs: req.timeoutMs ?? 30 * 60 * 1000,
        cleanup: ctx.cleanup,
      });
      if (res.cancelled) {
        throw new MigrateError(
          'CANCELLED',
          loc(ctx.locale, '迁移已取消', 'Migration cancelled'),
        );
      }
      if (res.code !== 0) {
        throw wrapRedactedError(
          'RESTORE_FAILED',
          loc(
            ctx.locale,
            '容器内 mongorestore 恢复失败',
            'Container mongorestore failed',
          ),
          res.stderr || res.stdout,
          req.secrets,
          ctx.locale,
        );
      }
      return { stderr: redactMongoUris(res.stderr, req.secrets) };
    },
  );
};

const runContainerStream = async (
  ctx: ContainerEnvCtx,
  req: StreamExecRequest,
): Promise<{
  bytesStreamed: number;
  sha256: string;
  restoreStderr: string;
}> => {
  const srcUri = rewriteLoopbackForContainer(
    req.sourceUri,
    ctx.runtime,
    ctx.platform,
  );
  const dstUri = rewriteLoopbackForContainer(
    req.targetUri,
    ctx.runtime,
    ctx.platform,
  );
  return await withTempSecretConfigFile(
    'codd-mig-csdump',
    formatToolConfigYaml(srcUri),
    ctx.cleanup,
    async (dDir) =>
      await withTempSecretConfigFile(
        'codd-mig-csrestore',
        formatToolConfigYaml(dstUri),
        ctx.cleanup,
        async (rDir) => {
          const dumpArgs = [
            ...buildBaseRunArgs(
              ctx,
              [`${resolveRealDir(dDir)}:/codd-cfg:ro`],
              [],
            ),
            ctx.image,
            'mongodump',
            '--config=/codd-cfg/tool.yml',
            '--archive',
            '--gzip',
          ];
          if (req.oplog) dumpArgs.push('--oplog');
          else if (req.fromDb) dumpArgs.push(`--db=${req.fromDb}`);

          const restoreArgs = [
            ...buildBaseRunArgs(
              ctx,
              [`${resolveRealDir(rDir)}:/codd-cfg:ro`],
              [],
              true,
            ),
            ctx.image,
            'mongorestore',
            '--config=/codd-cfg/tool.yml',
            '--archive',
            '--gzip',
            '--stopOnError',
            ...req.nsArgs,
          ];
          if (req.drop) restoreArgs.push('--drop');
          if (req.noIndexRestore) restoreArgs.push('--noIndexRestore');
          if (req.oplogReplay) restoreArgs.push('--oplogReplay');

          const piped = await spawnStreamingPipe({
            dumpBin: ctx.bin,
            dumpArgs,
            restoreBin: ctx.bin,
            restoreArgs,
            cleanup: ctx.cleanup,
          });
          if (piped.cancelled) {
            throw new MigrateError(
              'CANCELLED',
              loc(ctx.locale, '迁移已取消', 'Migration cancelled'),
            );
          }
          const restoreFailedFirst =
            piped.restoreCode !== 0 &&
            (piped.dumpCode === 0 || piped.firstFailedSide === 'restore');
          if (restoreFailedFirst) {
            throw wrapRedactedError(
              'RESTORE_FAILED',
              loc(
                ctx.locale,
                '容器流式 mongorestore 失败',
                'Container streaming mongorestore failed',
              ),
              piped.restoreStderr || piped.dumpStderr,
              req.secrets,
              ctx.locale,
            );
          }
          if (piped.dumpCode !== 0) {
            throw wrapRedactedError(
              'DUMP_FAILED',
              loc(
                ctx.locale,
                '容器流式 mongodump 失败',
                'Container streaming mongodump failed',
              ),
              piped.dumpStderr || piped.restoreStderr,
              req.secrets,
              ctx.locale,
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

export const createLocalContainerBackend = (opts: {
  runtime: 'podman' | 'docker';
  bin: string;
  image: string;
  info: MigrateToolsInfo;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
}): ToolBackend => {
  const ctx: ContainerEnvCtx = {
    runtime: opts.runtime,
    bin: opts.bin,
    image: opts.image,
    platform: process.platform,
    cleanup: opts.cleanup,
    locale: opts.locale,
  };
  return {
    info: opts.info,
    requiresRemoteArchiveTransfer: false,
    runMongoshJson: <T>(req: MongoshExecRequest) =>
      runContainerMongosh<T>(ctx, req),
    runMongodump: (req: DumpExecRequest) => runContainerDump(ctx, req),
    runMongorestore: (req: RestoreExecRequest) => runContainerRestore(ctx, req),
    runStreamDumpRestore: (req: StreamExecRequest) =>
      runContainerStream(ctx, req),
    runPostBackup: (coddTarget) =>
      runPostBackupHelper(coddTarget, opts.cleanup, opts.locale),
  };
};

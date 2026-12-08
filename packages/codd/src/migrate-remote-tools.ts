/**
 * 远端 `codd` 托管栈 `mongo-tools` 容器后端 (`remote-codd-container`):
 * - 支持离线归档 SHA-256 校验传输恢复, 以及从远端可直达的在线源库 (云/VPC/裸机, 非回环且无 `--from-ssh`) 直接在远端容器安全导出/验通/恢复;
 * - 正确支持 `multiNetAlias` 容器网络别名与 `host`/`bridge` 网络模式, 并自动探测工具版本与远端暂存盘可用空间。
 */
import { randomBytes } from 'node:crypto';

import { type CoddLocale, loc } from './locale.ts';
import {
  type DumpExecRequest,
  type MongoshExecRequest,
  type RemoteDumpResult,
  type RestoreExecRequest,
  SAFE_REMOTE_DIR_RE,
  type StreamExecRequest,
  type ToolBackend,
  buildSshBaseArgs,
  extractJsonMarkerOutput,
  parseToolVersionText,
  runPostBackupHelper,
} from './migrate-backend-types.ts';
import {
  type CleanupManager,
  resolveSshBinary,
  wrapRedactedError,
} from './migrate-exec.ts';
import { spawnChecked } from './migrate-io.ts';
import {
  assertSafeRemoteToken,
  buildRemotePodmanArgs,
  probeRemoteStagingDiskSpace,
  removeRemoteStageDir,
  transferArchiveViaSshWithSha256,
} from './migrate-remote-ssh.ts';
import {
  MigrateError,
  type ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import { redactMongoUris, rewriteMongoUriHosts } from './migrate-uri.ts';

export { buildRemotePodmanArgs, transferArchiveViaSshWithSha256 };

interface RemoteContainerCtx {
  sshBin: string;
  sshBase: string[];
  targetHost: string;
  podmanBin: string;
  image: string;
  networkMode: 'bridge' | 'host';
  networkName?: string;
  containerHost: string;
  containerPort: number;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
}

const rewriteTargetUriForRemoteContainer = (
  uri: string,
  ctx: RemoteContainerCtx,
): string => {
  if (ctx.networkMode === 'host') return uri;
  return rewriteMongoUriHosts(uri, () => ({
    host: ctx.containerHost,
    port: ctx.containerPort,
  }));
};

const probeRemoteContainerToolVersions = async (
  ctx: RemoteContainerCtx,
): Promise<{
  mongodumpVersion?: string;
  mongorestoreVersion?: string;
  mongoshVersion?: string;
}> => {
  const remoteArgs = buildRemotePodmanArgs({
    podmanBin: ctx.podmanBin,
    image: ctx.image,
    networkMode: ctx.networkMode,
    networkName: ctx.networkName,
  });
  const res = await spawnChecked({
    bin: ctx.sshBin,
    args: [...ctx.sshBase, '--', ctx.targetHost, ...remoteArgs],
    stdinData: JSON.stringify({ op: 'versions' }),
    timeoutMs: 25_000,
    cleanup: ctx.cleanup,
  }).catch(() => null);
  if (!res || res.code !== 0) return {};
  try {
    const raw = extractJsonMarkerOutput<{
      mongodump?: string;
      mongorestore?: string;
      mongosh?: string;
    }>(res.stdout, res.stderr, [], ctx.locale);
    return {
      mongodumpVersion: raw.mongodump
        ? parseToolVersionText(raw.mongodump)
        : undefined,
      mongorestoreVersion: raw.mongorestore
        ? parseToolVersionText(raw.mongorestore)
        : undefined,
      mongoshVersion: raw.mongosh
        ? parseToolVersionText(raw.mongosh)
        : undefined,
    };
  } catch {
    return {};
  }
};

const runRemoteDumpAndVerify = async (
  ctx: RemoteContainerCtx,
  req: Omit<DumpExecRequest, 'archivePath'>,
): Promise<RemoteDumpResult> => {
  const stageName = `codd-mig-${randomBytes(12).toString('hex')}`;
  let resolvedRemoteDir: string | undefined;
  let cleaned = false;

  const cleanupRemote = async (): Promise<void> => {
    if (cleaned) return;
    cleaned = true;
    await removeRemoteStageDir({
      sshBin: ctx.sshBin,
      sshBase: ctx.sshBase,
      targetHost: ctx.targetHost,
      stageName,
      resolvedRemoteDir,
    });
  };
  const removeHook = ctx.cleanup?.addHook(cleanupRemote);

  const mkRes = await spawnChecked({
    bin: ctx.sshBin,
    args: [
      ...ctx.sshBase,
      '--',
      ctx.targetHost,
      `umask 077 && d="\${TMPDIR:-/tmp}/${stageName}" && mkdir -m 700 "$d" && printf '%s\n' "$d"`,
    ],
    timeoutMs: 20_000,
    cleanup: ctx.cleanup,
  });
  if (mkRes.cancelled) {
    await cleanupRemote();
    removeHook?.();
    throw new MigrateError(
      'CANCELLED',
      loc(ctx.locale, '迁移已取消', 'Migration cancelled'),
    );
  }
  const remoteDir = mkRes.stdout.trim();
  if (mkRes.code !== 0 || !SAFE_REMOTE_DIR_RE.test(remoteDir)) {
    await cleanupRemote();
    removeHook?.();
    throw wrapRedactedError(
      'DUMP_FAILED',
      loc(
        ctx.locale,
        '创建远端临时导出目录失败',
        'Failed to create remote staging directory for dump',
      ),
      mkRes.stderr || mkRes.stdout,
      req.secrets,
      ctx.locale,
    );
  }
  resolvedRemoteDir = remoteDir;

  const dumpArgs = ['--archive=/codd-work/dump.archive.gz', '--gzip'];
  if (req.oplog) dumpArgs.push('--oplog');
  else if (req.fromDb) dumpArgs.push(`--db=${req.fromDb}`);

  const remoteArgs = buildRemotePodmanArgs({
    podmanBin: ctx.podmanBin,
    image: ctx.image,
    networkMode: ctx.networkMode,
    networkName: ctx.networkName,
    mountDir: assertSafeRemoteToken(remoteDir, 'remoteDumpDir', ctx.locale),
    mountMode: 'rw',
  });
  const res = await spawnChecked({
    bin: ctx.sshBin,
    args: [...ctx.sshBase, '--', ctx.targetHost, ...remoteArgs],
    stdinData: JSON.stringify({
      op: 'mongodump-verify',
      uri: req.uri,
      archiveFile: '/codd-work/dump.archive.gz',
      args: dumpArgs,
    }),
    timeoutMs: req.timeoutMs ?? 30 * 60 * 1000,
    cleanup: ctx.cleanup,
  });
  if (res.cancelled) {
    await cleanupRemote();
    removeHook?.();
    throw new MigrateError(
      'CANCELLED',
      loc(ctx.locale, '迁移已取消', 'Migration cancelled'),
    );
  }
  if (res.code !== 0) {
    await cleanupRemote();
    removeHook?.();
    throw wrapRedactedError(
      'DUMP_FAILED',
      loc(
        ctx.locale,
        '远端 mongo-tools 容器导出失败',
        'Remote mongo-tools mongodump failed',
      ),
      res.stderr || res.stdout,
      req.secrets,
      ctx.locale,
    );
  }
  const meta = extractJsonMarkerOutput<{ sizeBytes: number; sha256: string }>(
    res.stdout,
    res.stderr,
    req.secrets,
    ctx.locale,
  );
  return {
    remotePath: `${remoteDir}/dump.archive.gz`,
    sizeBytes: meta.sizeBytes,
    sha256: meta.sha256,
    stderr: redactMongoUris(res.stderr, req.secrets),
    cleanupRemote: async () => {
      removeHook?.();
      await cleanupRemote();
    },
  };
};

const runRemoteMongoshJson = async <T>(
  ctx: RemoteContainerCtx,
  req: MongoshExecRequest,
): Promise<T> => {
  const effectiveUri =
    req.side === 'target'
      ? rewriteTargetUriForRemoteContainer(req.uri, ctx)
      : req.uri;
  const remoteArgs = buildRemotePodmanArgs({
    podmanBin: ctx.podmanBin,
    image: ctx.image,
    networkMode: ctx.networkMode,
    networkName: ctx.networkName,
  });
  const res = await spawnChecked({
    bin: ctx.sshBin,
    args: [...ctx.sshBase, '--', ctx.targetHost, ...remoteArgs],
    stdinData: JSON.stringify({
      op: 'mongosh',
      uri: effectiveUri,
      script: req.script,
    }),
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
      loc(
        ctx.locale,
        '远端 mongo-tools 容器执行 mongosh 失败',
        'Remote mongo-tools mongosh failed',
      ),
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

const runRemoteMongorestore = async (
  ctx: RemoteContainerCtx,
  req: RestoreExecRequest,
): Promise<{ stderr: string }> => {
  const slashIdx = req.archivePath.lastIndexOf('/');
  const remoteDir = req.archivePath.slice(0, slashIdx);
  const remoteName = req.archivePath.slice(slashIdx + 1);
  const effectiveUri = rewriteTargetUriForRemoteContainer(req.uri, ctx);
  const restoreArgs = [
    `--archive=/codd-work/${remoteName}`,
    '--stopOnError',
    ...req.nsArgs,
  ];
  if (req.gzipped) restoreArgs.push('--gzip');
  if (req.drop) restoreArgs.push('--drop');
  if (req.noIndexRestore) restoreArgs.push('--noIndexRestore');
  if (req.oplogReplay) restoreArgs.push('--oplogReplay');

  const remoteArgs = buildRemotePodmanArgs({
    podmanBin: ctx.podmanBin,
    image: ctx.image,
    networkMode: ctx.networkMode,
    networkName: ctx.networkName,
    mountDir: assertSafeRemoteToken(remoteDir, 'remoteArchiveDir', ctx.locale),
    mountMode: 'ro',
  });
  const res = await spawnChecked({
    bin: ctx.sshBin,
    args: [...ctx.sshBase, '--', ctx.targetHost, ...remoteArgs],
    stdinData: JSON.stringify({
      op: 'mongorestore',
      uri: effectiveUri,
      args: restoreArgs,
    }),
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
        '远端 mongo-tools 容器恢复失败',
        'Remote mongo-tools mongorestore failed',
      ),
      res.stderr || res.stdout,
      req.secrets,
      ctx.locale,
    );
  }
  return { stderr: redactMongoUris(res.stderr, req.secrets) };
};

/** 探测并构造远端目标 `codd` 栈的 `mongo-tools` 容器执行后端 */
export const tryCreateRemoteCoddContainerBackend = async (opts: {
  coddTarget: ResolvedCoddMigrationTarget;
  toolsImageOverride?: string;
  cleanup?: CleanupManager;
  locale?: CoddLocale;
  sshBinOverride?: string;
}): Promise<ToolBackend | null> => {
  const { coddTarget, cleanup, locale } = opts;
  if (!coddTarget.sshTarget) return null;
  if (coddTarget.mode !== 'single' && coddTarget.mode !== 'replica-set') {
    return null;
  }
  const sshBin = opts.sshBinOverride ?? resolveSshBinary();
  if (sshBin === null) return null;

  const podmanBin = assertSafeRemoteToken(
    coddTarget.podmanBin ?? 'podman',
    'podmanBin',
    locale,
  );
  const image = assertSafeRemoteToken(
    opts.toolsImageOverride ?? coddTarget.toolsImage,
    'toolsImage',
    locale,
  );
  const networkMode = coddTarget.networkMode ?? 'bridge';
  const networkName =
    networkMode === 'bridge' && coddTarget.networkName
      ? assertSafeRemoteToken(coddTarget.networkName, 'networkName', locale)
      : undefined;

  const sshBase = buildSshBaseArgs(coddTarget.sshTarget);
  const targetHost = coddTarget.sshTarget.target;

  const probeImg = await spawnChecked({
    bin: sshBin,
    args: [...sshBase, '--', targetHost, podmanBin, 'image', 'exists', image],
    timeoutMs: 20_000,
    cleanup,
  });
  if (probeImg.code !== 0) return null;

  const ctx: RemoteContainerCtx = {
    sshBin,
    sshBase,
    targetHost,
    podmanBin,
    image,
    networkMode,
    networkName,
    containerHost: coddTarget.containerHost ?? 'mongo',
    containerPort: coddTarget.port,
    cleanup,
    locale,
  };
  const versions = await probeRemoteContainerToolVersions(ctx);

  return {
    info: {
      backend: 'remote-codd-container',
      containerRuntime: 'podman',
      toolsImage: image,
      ...versions,
    },
    requiresRemoteArchiveTransfer: true,
    runMongoshJson: <T>(req: MongoshExecRequest) =>
      runRemoteMongoshJson<T>(ctx, req),
    async runMongodump(_req: DumpExecRequest): Promise<{ stderr: string }> {
      throw new MigrateError(
        'TOOLS_UNAVAILABLE',
        loc(
          locale,
          '远端目标 mongo-tools 容器后端不支持导出到本地路径, 请走远端导出或 --from-archive',
          'Remote target mongo-tools backend cannot dump to a local path; use remote dump or --from-archive',
        ),
      );
    },
    runMongodumpRemote: (req) => runRemoteDumpAndVerify(ctx, req),
    runMongorestore: (req) => runRemoteMongorestore(ctx, req),
    async runStreamDumpRestore(_req: StreamExecRequest) {
      throw new MigrateError(
        'TOOLS_UNAVAILABLE',
        loc(
          locale,
          '远端目标 mongo-tools 容器模式不支持 --stream 直通, 请省略 --stream 走校验归档模式或在本机安装 MongoDB Tools',
          'Remote target mongo-tools backend does not support --stream; omit --stream for verified staged archive or install MongoDB Tools locally',
        ),
      );
    },
    checkRemoteStagingDiskSpace: ({ minFreeMb, estimatedBytes }) =>
      probeRemoteStagingDiskSpace({
        sshBin,
        sshBase,
        targetHost,
        minFreeMb,
        estimatedBytes,
        cleanup,
      }),
    async transferArchiveToRemote({ localPath, expectedSha256 }) {
      const transferred = await transferArchiveViaSshWithSha256({
        sshTarget: coddTarget.sshTarget!,
        localPath,
        expectedSha256,
        cleanup,
        locale,
        sshBinOverride: opts.sshBinOverride,
      });
      return {
        remotePath: transferred.remotePath,
        remoteSha256: transferred.remoteSha256,
        cleanupRemote: transferred.cleanupRemote,
      };
    },
    runPostBackup: (target) =>
      runPostBackupHelper(target, cleanup, locale, opts.sshBinOverride),
  };
};

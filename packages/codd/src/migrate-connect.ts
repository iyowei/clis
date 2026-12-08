/**
 * `codd migrate` 连接通道编排: 按需建立源/目标 SSH 隧道并组装脱敏安全的内部连接 URI。
 */
import { loc } from './locale.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import type { CleanupManager } from './migrate-exec.ts';
import { type SshTunnelHandle, openSshTunnel } from './migrate-tunnel.ts';
import {
  MigrateError,
  type MigrateOptions,
  type ParsedMongoUri,
} from './migrate-types.ts';
import {
  buildMongoConnectionUri,
  isLoopbackHost,
  parseMongoUri,
} from './migrate-uri.ts';
import type { ValidatedMigrateInputs } from './migrate-validate.ts';

export const openEndpointTunnels = async (opts: {
  options: MigrateOptions;
  validated: ValidatedMigrateInputs;
  backend: ToolBackend;
  cleanup: CleanupManager;
  tunnels: SshTunnelHandle[];
  openTunnel?: typeof openSshTunnel;
}): Promise<{
  sourceTunnel?: SshTunnelHandle;
  targetTunnel?: SshTunnelHandle;
}> => {
  const { options, validated, backend, cleanup, tunnels } = opts;
  const { srcParsed, dstParsed, coddTarget } = validated;
  const openTunnelFn = opts.openTunnel ?? openSshTunnel;
  let sourceTunnel: SshTunnelHandle | undefined;
  let targetTunnel: SshTunnelHandle | undefined;

  if (
    backend.info.backend === 'remote-codd-container' &&
    options.source.kind === 'uri' &&
    srcParsed
  ) {
    const needsLocalReach =
      Boolean(options.source.sshTarget) ||
      srcParsed.hosts.some((h) => isLoopbackHost(h.host));
    if (needsLocalReach) {
      throw new MigrateError(
        'TOOLS_UNAVAILABLE',
        loc(
          options.locale,
          '当前仅探测到远端目标栈 mongo-tools 容器, 无法直接连接本机回环或经本机 --from-ssh 隧道转发的源库。请在本机安装 mongodump/mongorestore/mongosh、启动本机 Podman/Docker, 或在源端导出归档后改用 --from-archive 离线迁移',
          'Only the remote target mongo-tools container was found, which cannot directly reach a local loopback or local --from-ssh tunneled source URI. Install MongoDB Tools locally, start local Podman/Docker, or export on source and pass --from-archive',
        ),
      );
    }
  }

  if (options.source.kind === 'uri' && options.source.sshTarget && srcParsed) {
    if (srcParsed.scheme === 'mongodb+srv') {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          options.locale,
          '--from-ssh 端口转发隧道不能与 mongodb+srv:// SRV 域名组合; 请改用具体节点地址 mongodb://<host>:<port>/<db>',
          '--from-ssh port-forwarding tunnel cannot be combined with mongodb+srv://; pass a concrete member URI mongodb://<host>:<port>/<db>',
        ),
      );
    }
    const host0 = srcParsed.hosts[0]!;
    sourceTunnel = await openTunnelFn({
      sshTarget: options.source.sshTarget,
      remoteHost: host0.host,
      remotePort: host0.port ?? 27017,
      cleanup,
      locale: options.locale,
    });
    tunnels.push(sourceTunnel);
  }

  const needTargetTunnel =
    !backend.requiresRemoteArchiveTransfer &&
    ((options.target.kind === 'uri' && Boolean(options.target.sshTarget)) ||
      (coddTarget !== undefined && Boolean(coddTarget.sshTarget)));

  if (!needTargetTunnel) return { sourceTunnel };

  if (options.target.kind === 'uri' && options.target.sshTarget && dstParsed) {
    if (dstParsed.scheme === 'mongodb+srv') {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          options.locale,
          '--to-ssh 端口转发隧道不能与 mongodb+srv:// SRV 域名组合; 请改用具体节点地址 mongodb://<host>:<port>/<db>',
          '--to-ssh port-forwarding tunnel cannot be combined with mongodb+srv://; pass a concrete member URI mongodb://<host>:<port>/<db>',
        ),
      );
    }
    const host0 = dstParsed.hosts[0]!;
    targetTunnel = await openTunnelFn({
      sshTarget: options.target.sshTarget,
      remoteHost: host0.host,
      remotePort: host0.port ?? 27017,
      cleanup,
      locale: options.locale,
    });
    tunnels.push(targetTunnel);
  } else if (coddTarget?.sshTarget) {
    targetTunnel = await openTunnelFn({
      sshTarget: coddTarget.sshTarget,
      remoteHost: coddTarget.connectHost,
      remotePort: coddTarget.hostPort,
      cleanup,
      locale: options.locale,
    });
    tunnels.push(targetTunnel);
  }
  return { sourceTunnel, targetTunnel };
};

export const buildPreflightUris = (opts: {
  options: MigrateOptions;
  validated: ValidatedMigrateInputs;
  backend?: Pick<ToolBackend, 'requiresRemoteArchiveTransfer'>;
  sourceTunnel?: SshTunnelHandle;
  targetTunnel?: SshTunnelHandle;
}): { sourceUri?: string; targetAdminUri: string } => {
  const { options, validated, backend, sourceTunnel, targetTunnel } = opts;
  const { srcParsed, dstParsed, coddTarget } = validated;

  const stripDbPath = Boolean(options.oplog);
  const sourceUri =
    options.source.kind === 'uri' && srcParsed
      ? buildMongoConnectionUri({
          parsed: srcParsed,
          username: options.source.username,
          password: options.source.password,
          authSource: options.source.authSource,
          authMechanism: options.source.authMechanism,
          ...(stripDbPath ? { database: '' } : {}),
          ...(sourceTunnel
            ? {
                overrideHostPort: {
                  host: sourceTunnel.localHost,
                  port: sourceTunnel.localPort,
                },
                forceDirectConnection: true,
              }
            : {}),
        })
      : undefined;

  const targetAdminParsed: ParsedMongoUri =
    options.target.kind === 'uri' && dstParsed
      ? dstParsed
      : parseMongoUri(
          `mongodb://${coddTarget!.connectHost}:${coddTarget!.hostPort}/?authSource=admin`,
          options.locale,
        );

  const targetAdminUri =
    options.target.kind === 'uri'
      ? buildMongoConnectionUri({
          parsed: targetAdminParsed,
          username: options.target.username,
          password: options.target.password,
          authSource: options.target.authSource,
          ...(stripDbPath ? { database: '' } : {}),
          ...(targetTunnel
            ? {
                overrideHostPort: {
                  host: targetTunnel.localHost,
                  port: targetTunnel.localPort,
                },
                forceDirectConnection: true,
              }
            : {}),
        })
      : buildMongoConnectionUri({
          parsed: targetAdminParsed,
          username: coddTarget!.rootUsername,
          password: coddTarget!.rootPassword,
          authSource: 'admin',
          database: '',
          ...(targetTunnel
            ? {
                overrideHostPort: {
                  host: targetTunnel.localHost,
                  port: targetTunnel.localPort,
                },
                forceDirectConnection: true,
              }
            : {
                forceDirectConnection:
                  Boolean(backend?.requiresRemoteArchiveTransfer) ||
                  coddTarget!.mode === 'single' ||
                  coddTarget!.mode === 'k8s-single' ||
                  Boolean(
                    options.target.kind === 'codd-manifest' &&
                    options.target.hostOverride,
                  ),
              }),
        });

  return { sourceUri, targetAdminUri };
};

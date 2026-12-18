/**
 * `redd top` 目标只读解析器:
 * 支持从 `redd` 清单 + 无敏伴生锁 (`<stem>.lock.json`) 解析 Podman SSH/本地节点目标,
 * 或从显式 `redis://` URI 解析直连 TCP 目标; 零明文密码跨网或落盘。
 */
import { resolve } from 'node:path';

import { dedupeStackNameSegment } from '@iyowei/db-state';

import { computeSizing } from './formulas.ts';
import { type ReddLocale, loc } from './locale.ts';
import {
  deriveRemoteHome,
  parseSshInput,
  resolveServerBackupDir,
  resolveServerStackDir,
} from './ssh.ts';
import {
  assertSafeStateFile,
  deriveCompanionLockPath,
  joinRawUncollapsed,
  readInstanceLock,
  readManifestFileText,
} from './state.ts';
import {
  type LoadRedisTopTargetOptions,
  RedisTopError,
  type RedisTopTarget,
} from './top-types.ts';
import type {
  DeployManifest,
  InstanceLock,
  NodeInput,
  PodmanTargetSummary,
} from './types.ts';
import { validateManifest } from './validate.ts';

const resolvePodmanNode = (
  manifest: DeployManifest,
  nodeName: string | undefined,
  locale?: ReddLocale,
): { node: NodeInput; resolvedName: string } => {
  const nodes = manifest.nodes ?? [];
  if (nodes.length === 0) {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `清单 (${manifest.mode}) 未声明 Podman nodes, 如为 Kubernetes 拓扑请先 port-forward 并通过 --uri 传入 redis:// 连接串`,
        `Manifest (${manifest.mode}) has no Podman nodes; for Kubernetes topologies, port-forward first and pass --uri redis://...`,
      ),
    );
  }
  if (!nodeName) {
    const first = nodes[0]!;
    return {
      node: first,
      resolvedName:
        first.name || (manifest.mode === 'single' ? 'main' : 'node1'),
    };
  }
  for (let idx = 0; idx < nodes.length; idx += 1) {
    const n = nodes[idx]!;
    const name =
      n.name || (manifest.mode === 'single' ? 'main' : `node${idx + 1}`);
    if (name === nodeName) return { node: n, resolvedName: name };
  }
  const available = nodes
    .map(
      (n, idx) =>
        n.name || (manifest.mode === 'single' ? 'main' : `node${idx + 1}`),
    )
    .join(', ');
  throw new RedisTopError(
    'TARGET_ERROR',
    loc(
      locale,
      `清单中找不到节点 '${nodeName}' (可选节点: ${available})`,
      `Node '${nodeName}' not found in manifest (available: ${available})`,
    ),
  );
};

const parseUriCredentialPart = (
  raw: string,
  part: 'username' | 'password',
  locale?: ReddLocale,
): string | undefined => {
  if (!raw) return undefined;
  try {
    return decodeURIComponent(raw);
  } catch {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `Redis URI 的 ${part} 包含非法百分号编码`,
        `Redis URI ${part} contains invalid percent-encoding`,
      ),
    );
  }
};

const loadFromUri = (rawUri: string, locale?: ReddLocale): RedisTopTarget => {
  let url: URL;
  try {
    url = new URL(rawUri);
  } catch {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        'Redis URI 格式非法, 应形如 redis://[user:pass@]host[:port]',
        'Invalid Redis URI; expected redis://[user:pass@]host[:port]',
      ),
    );
  }
  if (url.protocol !== 'redis:') {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `暂仅支持 redis:// 明文内网/隧道 URI (当前协议: ${url.protocol})`,
        `Only redis:// URIs are currently supported (got ${url.protocol})`,
      ),
    );
  }
  const host = url.hostname || '127.0.0.1';
  const port = url.port ? Number(url.port) : 6379;
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `Redis URI 端口非法: ${url.port}`,
        `Invalid Redis URI port: ${url.port}`,
      ),
    );
  }
  const username = parseUriCredentialPart(url.username, 'username', locale);
  const password = parseUriCredentialPart(url.password, 'password', locale);
  const displayHost = `${host}:${port}`;
  return {
    deployId: `uri-${displayHost}`,
    name: displayHost,
    mode: 'uri',
    hostLabel: displayHost,
    port,
    declaredApps: [],
    systemUsers: ['default', 'admin', 'probe', 'backup', 'repl', 'sentinel'],
    transport: {
      kind: 'tcp',
      host,
      port,
      ...(username ? { username } : {}),
      ...(password ? { password } : {}),
      displayHost,
    },
  };
};

const readLockStrict = (
  lockFile: string,
  manifestPath: string,
  locale?: ReddLocale,
): InstanceLock => {
  let lock: InstanceLock | null;
  try {
    lock = readInstanceLock(lockFile, locale);
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new RedisTopError('TARGET_ERROR', detail);
  }
  if (lock === null) {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `找不到清单对应的无敏伴生锁 ${lockFile}。请先运行 'redd ${manifestPath}' 生成部署包与伴生锁`,
        `Companion lock file not found: ${lockFile}. Run 'redd ${manifestPath}' first to generate the bundle and lock file`,
      ),
    );
  }
  return lock;
};

/** 只读加载 `redd top` 监控目标 (清单 + 伴生锁 或直连 URI) */
export const loadRedisTopTarget = (
  opts: LoadRedisTopTargetOptions,
): RedisTopTarget => {
  const { locale } = opts;
  if (opts.uri?.trim()) {
    return loadFromUri(opts.uri.trim(), locale);
  }
  if (!opts.manifestPath?.trim()) {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        '请提供 Redis 清单文件路径 (如 redd top redis-shared.json) 或通过 --uri 指定连接串',
        "Provide a Redis manifest path (e.g. 'redd top redis-shared.json') or pass --uri",
      ),
    );
  }

  const rawBase = opts.workDir ?? process.cwd();
  const rawManifestPath = joinRawUncollapsed(rawBase, opts.manifestPath);
  assertSafeStateFile(rawManifestPath, locale);
  const resolvedManifestPath = resolve(rawBase, opts.manifestPath);

  let manifest: DeployManifest;
  try {
    manifest = JSON.parse(
      readManifestFileText(resolvedManifestPath, locale),
    ) as DeployManifest;
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `读取清单失败 (${resolvedManifestPath}): ${detail}`,
        `Failed to load manifest (${resolvedManifestPath}): ${detail}`,
      ),
    );
  }
  validateManifest(manifest, locale);

  if (manifest.mode === 'k8s-single' || manifest.mode === 'k8s-sentinel') {
    throw new RedisTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `清单为 Kubernetes 拓扑 (${manifest.mode})。请先执行 kubectl port-forward 并通过 --uri redis://... 连接`,
        `Manifest uses Kubernetes topology (${manifest.mode}). Run 'kubectl port-forward' first and connect with --uri redis://...`,
      ),
    );
  }

  if (opts.lockFile) {
    assertSafeStateFile(joinRawUncollapsed(rawBase, opts.lockFile), locale);
  }
  const lockFile = opts.lockFile
    ? resolve(rawBase, opts.lockFile)
    : deriveCompanionLockPath(resolvedManifestPath);
  const lock = readLockStrict(lockFile, resolvedManifestPath, locale);

  const stackPrefix = manifest.stackPrefix ?? lock.stackPrefix ?? 'redis';
  const port = manifest.port ?? 6479;
  const hw = manifest.hardware ?? {
    cpuCores: 1,
    memoryGb: 2,
    diskGb: 20,
    workload: 'cache' as const,
  };
  const sizing = computeSizing(hw, {
    persistence: manifest.persistence ?? lock.persistence,
    maxmemoryPolicy: manifest.maxmemoryPolicy,
    locale,
  });

  const { node, resolvedName } = resolvePodmanNode(
    manifest,
    opts.nodeName,
    locale,
  );
  const podmanLock = lock.targets.find(
    (t): t is PodmanTargetSummary =>
      t.kind === 'podman' && t.nodeName === resolvedName,
  );
  const nodeSuffix = manifest.mode === 'sentinel' ? resolvedName : undefined;
  const baseSeg = dedupeStackNameSegment(stackPrefix, manifest.name);
  const dirName =
    podmanLock?.bundleDirName ??
    (manifest.mode === 'single'
      ? `${baseSeg}-${lock.fingerprint}`
      : `${baseSeg}-${lock.fingerprint}-${resolvedName}`);
  const backupDir =
    podmanLock?.backupDir ??
    resolveServerBackupDir(
      node.backupDir,
      stackPrefix,
      manifest.name,
      lock.fingerprint,
      nodeSuffix,
    );
  const remoteHome = deriveRemoteHome(backupDir, node.os) ?? '~';
  const stackDir =
    podmanLock?.stackDir ??
    (node.stackDir
      ? resolveServerStackDir(
          node.stackDir,
          remoteHome,
          dirName,
          stackPrefix,
          manifest.name,
          lock.fingerprint,
        )
      : `${remoteHome}/srv/stacks/${dirName}`);

  const containerName = `${stackPrefix}-${lock.fingerprint}-redis`;
  const podmanBin =
    node.podmanBin ??
    (node.os === 'macos' ? '/opt/homebrew/bin/podman' : 'podman');
  const adminUsername = manifest.auth?.adminUsername ?? lock.adminUsername;
  const rawSsh = opts.sshTargetOverride ?? node.sshTarget;
  const sshTarget = rawSsh
    ? parseSshInput(rawSsh, 'sshTarget', locale)
    : undefined;

  return {
    deployId: `${manifest.mode}-${manifest.name}`,
    name: manifest.name,
    mode: manifest.mode,
    fingerprint: lock.fingerprint,
    persistence: manifest.persistence ?? lock.persistence,
    hostLabel: sshTarget
      ? `${sshTarget.target}:${port}`
      : `${node.host ?? node.bindIp ?? '127.0.0.1'}:${port}`,
    port,
    declaredApps: manifest.apps.map((a) => ({
      name: a.name,
      user: a.user,
      ...(a.keyPrefix ? { keyPrefix: a.keyPrefix } : {}),
      ...(a.readOnly ? { readOnly: a.readOnly } : {}),
    })),
    systemUsers: [
      'default',
      lock.adminUsername,
      lock.probeUsername,
      lock.backupUsername,
      lock.replUsername,
      lock.sentinelUsername,
    ],
    sizing: {
      maxmemoryMb: sizing.maxmemoryMb,
      maxclients: sizing.maxclients,
    },
    transport: sshTarget
      ? {
          kind: 'podman-ssh',
          sshTarget,
          stackDir,
          containerName,
          podmanBin,
          port,
          adminUsername,
        }
      : {
          kind: 'podman-local',
          stackDir,
          containerName,
          podmanBin,
          port,
          adminUsername,
        },
  };
};

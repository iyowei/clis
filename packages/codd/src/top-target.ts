/**
 * `codd top` 目标只读解析器:
 * 支持从 `codd` 清单 + 无敏伴生锁 (`<stem>.lock.json`) 解析 Podman SSH/本地节点目标,
 * 或从显式 MongoDB URI 解析直连目标; 严禁将任何密码读取到本机内存或落盘。
 */
import { resolve } from 'node:path';

import { dedupeStackNameSegment } from '@iyowei/db-state';

import { computeAppPoolBudget, computeSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { parseMongoUri } from './migrate-uri.ts';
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
  type LoadMongoTopTargetOptions,
  MongoTopError,
  type MongoTopTarget,
} from './top-types.ts';
import type {
  DeployManifest,
  InstanceLock,
  NodeInput,
  PodmanTargetSummary,
} from './types.ts';
import { validateManifest } from './validate.ts';

const parseMemoryLimitMb = (raw: string): number => {
  const m = /^(\d+(?:\.\d+)?)\s*([gm])b?$/i.exec(raw.trim());
  if (!m) return 0;
  const val = Number(m[1]);
  const unit = m[2]!.toLowerCase();
  return unit === 'g' ? Math.round(val * 1024) : Math.round(val);
};

const resolvePodmanNode = (
  manifest: DeployManifest,
  nodeName: string | undefined,
  locale?: CoddLocale,
): { node: NodeInput; resolvedName: string } => {
  const nodes = manifest.nodes ?? [];
  if (nodes.length === 0) {
    throw new MongoTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `清单 (${manifest.mode}) 未声明 Podman nodes, 如为 Kubernetes 拓扑请先 port-forward 并通过 --uri 传入连接串`,
        `Manifest (${manifest.mode}) has no Podman nodes; for Kubernetes topologies, port-forward first and pass --uri`,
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
  throw new MongoTopError(
    'TARGET_ERROR',
    loc(
      locale,
      `清单中找不到节点 '${nodeName}' (可选节点: ${available})`,
      `Node '${nodeName}' not found in manifest (available: ${available})`,
    ),
  );
};

const loadFromUri = (uri: string, locale?: CoddLocale): MongoTopTarget => {
  const parsed = parseMongoUri(uri, locale);
  const firstHost = parsed.hosts[0];
  const port = firstHost?.port ?? 27017;
  const displayHost = firstHost
    ? `${firstHost.host}:${port}`
    : parsed.hosts.map((h) => h.host).join(',');
  return {
    deployId: `uri-${displayHost}`,
    name: displayHost,
    mode: 'uri',
    hostLabel: displayHost,
    port,
    declaredApps: [],
    transport: {
      kind: 'uri',
      uri,
      displayHost,
    },
  };
};

const readLockStrict = (
  lockFile: string,
  manifestPath: string,
  locale?: CoddLocale,
): InstanceLock => {
  let lock: InstanceLock | null;
  try {
    lock = readInstanceLock(lockFile, locale);
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new MongoTopError('TARGET_ERROR', detail);
  }
  if (lock === null) {
    throw new MongoTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `找不到清单对应的无敏伴生锁 ${lockFile}。请先运行 'codd ${manifestPath}' 生成部署包与伴生锁`,
        `Companion lock file not found: ${lockFile}. Run 'codd ${manifestPath}' first to generate the bundle and lock file`,
      ),
    );
  }
  return lock;
};

/** 只读加载 `codd top` 监控目标 (清单 + 伴生锁 或直连 URI) */
export const loadMongoTopTarget = (
  opts: LoadMongoTopTargetOptions,
): MongoTopTarget => {
  const { locale } = opts;
  if (opts.uri?.trim()) {
    return loadFromUri(opts.uri.trim(), locale);
  }
  if (!opts.manifestPath?.trim()) {
    throw new MongoTopError(
      'TARGET_ERROR',
      loc(
        locale,
        '请提供 MongoDB 清单文件路径 (如 codd top mongodb-shared.json) 或通过 --uri 指定连接串',
        "Provide a MongoDB manifest path (e.g. 'codd top mongodb-shared.json') or pass --uri",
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
    throw new MongoTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `读取清单失败 (${resolvedManifestPath}): ${detail}`,
        `Failed to load manifest (${resolvedManifestPath}): ${detail}`,
      ),
    );
  }
  validateManifest(manifest, locale);

  if (manifest.mode === 'k8s-single' || manifest.mode === 'k8s-rs') {
    throw new MongoTopError(
      'TARGET_ERROR',
      loc(
        locale,
        `清单为 Kubernetes 拓扑 (${manifest.mode})。请先执行 kubectl port-forward 并通过 --uri mongodb://... 连接`,
        `Manifest uses Kubernetes topology (${manifest.mode}). Run 'kubectl port-forward' first and connect with --uri mongodb://...`,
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

  const stackPrefix = manifest.stackPrefix ?? lock.stackPrefix ?? 'mongo';
  const port = manifest.port ?? 27117;
  const hw = manifest.hardware ?? {
    cpuCores: 2,
    memoryGb: 2,
    diskGb: 32,
    workload: 'balanced' as const,
  };
  const sizing = computeSizing(hw, locale);
  const appPoolBudget = computeAppPoolBudget(
    sizing.maxIncomingConnections,
    manifest.apps.length,
    locale,
  );
  const { node, resolvedName } = resolvePodmanNode(
    manifest,
    opts.nodeName,
    locale,
  );
  const podmanLock = lock.targets.find(
    (t): t is PodmanTargetSummary =>
      t.kind === 'podman' && t.nodeName === resolvedName,
  );
  const nodeSuffix = manifest.mode === 'replica-set' ? resolvedName : undefined;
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

  const containerName = `${stackPrefix}-${lock.fingerprint}`;
  const podmanBin =
    node.podmanBin ??
    (node.os === 'macos' ? '/opt/homebrew/bin/podman' : 'podman');
  const rootUsername = manifest.auth?.rootUsername ?? lock.rootUsername;
  const rawSsh = opts.sshTargetOverride ?? node.sshTarget;
  const sshTarget = rawSsh
    ? parseSshInput(rawSsh, 'sshTarget', locale)
    : undefined;

  return {
    deployId: `${manifest.mode}-${manifest.name}`,
    name: manifest.name,
    mode: manifest.mode,
    fingerprint: lock.fingerprint,
    hostLabel: sshTarget
      ? `${sshTarget.target}:${port}`
      : `${node.host ?? node.bindIp ?? '127.0.0.1'}:${port}`,
    port,
    declaredApps: manifest.apps.map((a) => ({ db: a.db, user: a.user })),
    sizing: {
      maxIncomingConnections: sizing.maxIncomingConnections,
      wtCacheGb: sizing.wtCacheGb,
      memoryLimitMb: parseMemoryLimitMb(sizing.memoryLimitPodman),
    },
    appPoolBudget,
    transport: sshTarget
      ? {
          kind: 'podman-ssh',
          sshTarget,
          stackDir,
          containerName,
          podmanBin,
          port,
          rootUsername,
        }
      : {
          kind: 'podman-local',
          stackDir,
          containerName,
          podmanBin,
          port,
          rootUsername,
        },
  };
};

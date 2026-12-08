/**
 * Podman 节点拓扑与目录预解析 (供 `emit-podman.ts` 与 `state-commit.ts` / `generate.ts` 共用)。
 */
import { posix, win32 } from 'node:path';

import { dedupeStackNameSegment } from '@iyowei/db-state';

import type { ResolvedPodmanNode } from './emit-podman-config.ts';
import {
  deriveRemoteHome,
  resolveServerBackupDir,
  resolveServerStackDir,
} from './ssh.ts';
import type {
  DeployManifest,
  InstanceLock,
  NetworkMode,
  PodmanTargetSummary,
} from './types.ts';

const sameDirBase = (prevPath: string, nextPath: string): boolean => {
  const isWin =
    /^[A-Za-z]:[\\/]/.test(prevPath) || /^[A-Za-z]:[\\/]/.test(nextPath);
  if (isWin) {
    return (
      prevPath.toLowerCase() === nextPath.toLowerCase() ||
      win32.dirname(prevPath).toLowerCase() ===
        win32.dirname(nextPath).toLowerCase()
    );
  }
  return (
    prevPath === nextPath || posix.dirname(prevPath) === posix.dirname(nextPath)
  );
};

/** 预先解析节点目录与目标摘要 (供 `dryRun` 冲突检测与正式写出共用单一事实来源) */
export const resolvePodmanNodesAndTargets = (opts: {
  manifest: DeployManifest;
  fingerprint: string;
  prevLock: InstanceLock | null;
  newFingerprint: boolean;
}): {
  resolvedNodes: ResolvedPodmanNode[];
  targets: PodmanTargetSummary[];
  backupDirs: string[];
} => {
  const { manifest, fingerprint, prevLock, newFingerprint } = opts;
  const stackPrefix = manifest.stackPrefix ?? 'redis';
  const port = manifest.port ?? 6479;
  const hostPort = manifest.hostPort ?? port;
  const sentinelPort = manifest.sentinelPort ?? 26479;
  const isSentinel = manifest.mode === 'sentinel';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';
  const baseSeg = dedupeStackNameSegment(stackPrefix, manifest.name);

  const prevPodmanTargets =
    prevLock !== null && !newFingerprint
      ? prevLock.targets.filter(
          (t): t is PodmanTargetSummary => t.kind === 'podman',
        )
      : [];

  const nodes = manifest.nodes!;
  const resolvedNodes: ResolvedPodmanNode[] = [];
  const targets: PodmanTargetSummary[] = [];
  const backupDirs: string[] = [];

  for (let idx = 0; idx < nodes.length; idx += 1) {
    const n = nodes[idx]!;
    const nodeName =
      n.name || (manifest.mode === 'single' ? 'main' : `node${idx + 1}`);
    const nodeSuffix = isSentinel ? nodeName : undefined;
    const prevTarget =
      prevPodmanTargets.length === nodes.length
        ? prevPodmanTargets[idx]
        : undefined;

    const bundleDirName =
      prevTarget?.bundleDirName ??
      (manifest.mode === 'single'
        ? `${baseSeg}-${fingerprint}`
        : `${baseSeg}-${fingerprint}-${nodeName}`);

    const computedBackupDir = resolveServerBackupDir(
      n.backupDir,
      stackPrefix,
      manifest.name,
      fingerprint,
      nodeSuffix,
    );
    const isolatedBackupDir =
      prevTarget?.backupDir !== undefined &&
      sameDirBase(prevTarget.backupDir, computedBackupDir)
        ? prevTarget.backupDir
        : computedBackupDir;

    let remoteStackDir: string;
    if (n.stackDir) {
      const homeBase =
        n.os === 'windows'
          ? (deriveRemoteHome(isolatedBackupDir, 'windows') ?? 'C:\\Users\\dev')
          : (deriveRemoteHome(isolatedBackupDir, n.os) ?? '~');
      const computedStackDir = resolveServerStackDir(
        n.stackDir,
        homeBase,
        bundleDirName,
        stackPrefix,
        manifest.name,
        fingerprint,
      );
      remoteStackDir =
        prevTarget?.stackDir !== undefined &&
        sameDirBase(prevTarget.stackDir, computedStackDir)
          ? prevTarget.stackDir
          : computedStackDir;
    } else if (prevTarget?.stackDir) {
      remoteStackDir = prevTarget.stackDir;
    } else if (n.os === 'windows') {
      const derivedWinHome =
        deriveRemoteHome(isolatedBackupDir, 'windows') ?? 'C:\\Users\\dev';
      remoteStackDir = resolveServerStackDir(
        undefined,
        derivedWinHome,
        bundleDirName,
        stackPrefix,
        manifest.name,
        fingerprint,
      );
    } else {
      remoteStackDir = `~/srv/stacks/${bundleDirName}`;
    }

    const bindIp = n.bindIp ?? '127.0.0.1';
    const host = n.host || (manifest.mode === 'single' ? '127.0.0.1' : bindIp);

    resolvedNodes.push({
      ...n,
      nodeName,
      host,
      bindIp,
      isolatedBackupDir,
      bundleDirName,
      remoteStackDir,
    });
    backupDirs.push(isolatedBackupDir);
    targets.push({
      kind: 'podman',
      nodeName,
      os: n.os,
      ...(n.sshTarget ? { sshTarget: n.sshTarget } : {}),
      host,
      bindIp,
      networkMode,
      port,
      hostPort,
      ...(isSentinel ? { sentinelPort } : {}),
      bundleDirName,
      stackDir: remoteStackDir,
      backupDir: isolatedBackupDir,
    });
  }

  return { resolvedNodes, targets, backupDirs };
};

/**
 * Podman 节点拓扑与目录预解析 (供 `emit-podman.ts` 与 `generate.ts` 共用)。
 */
import { posix } from 'node:path';

import { dedupeStackNameSegment } from '@iyowei/db-state';

import type { ResolvedPodmanNode } from './emit-podman-helpers.ts';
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
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const port = manifest.port ?? 27117;
  const hostPort = manifest.hostPort ?? port;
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
    const nodeSuffix = manifest.mode === 'replica-set' ? nodeName : undefined;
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
    const sameBackupParent =
      prevTarget?.backupDir !== undefined &&
      (prevTarget.backupDir === computedBackupDir ||
        posix.dirname(prevTarget.backupDir) ===
          posix.dirname(computedBackupDir));
    const isolatedBackupDir = sameBackupParent
      ? prevTarget!.backupDir
      : computedBackupDir;

    let remoteStackDir: string;
    if (n.stackDir) {
      const computedStackDir = resolveServerStackDir(
        n.stackDir,
        deriveRemoteHome(isolatedBackupDir, n.os) ?? '~',
        bundleDirName,
        stackPrefix,
        manifest.name,
        fingerprint,
      );
      const sameStackParent =
        prevTarget?.stackDir !== undefined &&
        (prevTarget.stackDir === computedStackDir ||
          posix.dirname(prevTarget.stackDir) ===
            posix.dirname(computedStackDir));
      remoteStackDir = sameStackParent
        ? prevTarget!.stackDir
        : computedStackDir;
    } else {
      remoteStackDir = prevTarget?.stackDir ?? `~/srv/stacks/${bundleDirName}`;
    }

    const host =
      n.host || (manifest.mode === 'single' ? '127.0.0.1' : nodeName);
    const bindIp = n.bindIp ?? '127.0.0.1';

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
      bundleDirName,
      stackDir: remoteStackDir,
      backupDir: isolatedBackupDir,
    });
  }

  return { resolvedNodes, targets, backupDirs };
};

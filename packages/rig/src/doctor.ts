/**
 * `rig doctor` 环境与目标仓库体检诊断。
 */
import { resolve } from 'node:path';

import { loadRigConfig } from './config.ts';
import { discoverRepoArtifacts } from './detect-stacks.ts';
import { resolveExecutableOnPath, toPosixRelPath } from './fs-scan.ts';
import type { RigDeps, RigDoctorReport, RigLocale } from './types.ts';

export function diagnoseRig(
  options: {
    readonly targetDir?: string;
    readonly configPath?: string;
    readonly locale?: RigLocale;
    readonly deps?: RigDeps;
  } = {},
): RigDoctorReport {
  const dir = resolve(options.targetDir ?? process.cwd());
  const resolveBin = options.deps?.resolveBin ?? resolveExecutableOnPath;
  const isBun = typeof (globalThis as { Bun?: unknown }).Bun !== 'undefined';
  const runtimeVersion = isBun
    ? ((globalThis as { Bun?: { version?: string } }).Bun?.version ??
      process.versions.node)
    : process.versions.node;

  let configPath: string | null = null;
  let configCompose: readonly string[] | undefined;
  let configContainerfile: string | undefined;
  try {
    const loaded = loadRigConfig(dir, options.configPath, options.locale);
    configPath = loaded.configPath;
    configContainerfile = loaded.config.containerfile;
    if (typeof loaded.config.compose === 'string') {
      configCompose = [loaded.config.compose];
    } else if (Array.isArray(loaded.config.compose)) {
      configCompose = loaded.config.compose;
    }
  } catch {
    // doctor 遇到配置错误时不崩溃，仅留空
  }

  const artifacts = discoverRepoArtifacts(dir, {
    containerfile: configContainerfile,
    composePaths: configCompose,
  });

  return {
    schemaVersion: 1,
    tool: 'rig',
    runtime: {
      name: isBun ? 'bun' : 'node',
      version: runtimeVersion,
      platform: `${process.platform}/${process.arch}`,
    },
    engines: {
      podman: resolveBin('podman'),
      docker: resolveBin('docker'),
    },
    optionalTools: {
      hadolint: resolveBin('hadolint'),
      trivy: resolveBin('trivy'),
    },
    target: {
      dir,
      configPath,
      detectedStacks: artifacts.detectedStacks,
      containerfile:
        artifacts.containerfilePath !== null
          ? toPosixRelPath(dir, artifacts.containerfilePath)
          : null,
      composeFiles: artifacts.composeFiles.map((f) =>
        f.startsWith(dir) ? toPosixRelPath(dir, f) : f,
      ),
    },
  };
}

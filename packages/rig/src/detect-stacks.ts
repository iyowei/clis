/**
 * 目标仓库自动画像：探测技术栈指纹、Containerfile/Dockerfile、忽略文件与 compose 编排文件。
 */
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { safeReadText } from './fs-scan.ts';
import type { RigStackId } from './types.ts';

const CONTAINERFILE_CANDIDATES = [
  'Containerfile',
  'Dockerfile',
  'containerfile',
  'dockerfile',
] as const;

const IGNORE_FILE_CANDIDATES = ['.containerignore', '.dockerignore'] as const;

const COMPOSE_CANDIDATES = [
  'compose.yaml',
  'compose.yml',
  'docker-compose.yaml',
  'docker-compose.yml',
  'podman-compose.yaml',
  'podman-compose.yml',
] as const;

export interface RepoArtifacts {
  readonly detectedStacks: readonly RigStackId[];
  readonly containerfilePath: string | null;
  readonly ignoreFilePath: string | null;
  readonly composeFiles: readonly string[];
}

export function detectStacks(targetDir: string): RigStackId[] {
  const stacks: RigStackId[] = [];
  const hasBunLock =
    existsSync(join(targetDir, 'bun.lock')) ||
    existsSync(join(targetDir, 'bun.lockb')) ||
    existsSync(join(targetDir, 'bunfig.toml'));
  const pkgText = safeReadText(join(targetDir, 'package.json'));
  const hasPackageJson = pkgText !== null;

  if (hasBunLock) {
    stacks.push('bun-ts');
  }
  if (hasPackageJson) {
    let mentionsBun = false;
    try {
      const pkg = JSON.parse(pkgText) as {
        packageManager?: unknown;
        engines?: { bun?: unknown };
      };
      mentionsBun =
        (typeof pkg.packageManager === 'string' &&
          pkg.packageManager.startsWith('bun@')) ||
        pkg.engines?.bun !== undefined;
    } catch {
      // ignore malformed package.json
    }
    if (mentionsBun && !stacks.includes('bun-ts')) {
      stacks.push('bun-ts');
    }
    stacks.push('node-ts');
  }
  if (existsSync(join(targetDir, 'go.mod'))) {
    stacks.push('go');
  }
  if (existsSync(join(targetDir, 'Cargo.toml'))) {
    stacks.push('rust');
  }
  if (
    existsSync(join(targetDir, 'pyproject.toml')) ||
    existsSync(join(targetDir, 'requirements.txt')) ||
    existsSync(join(targetDir, 'Pipfile'))
  ) {
    stacks.push('python');
  }
  return stacks;
}

export function discoverRepoArtifacts(
  targetDir: string,
  options: {
    readonly containerfile?: string;
    readonly composePaths?: readonly string[];
    readonly explicitStacks?: readonly RigStackId[];
  } = {},
): RepoArtifacts {
  const detectedStacks =
    options.explicitStacks !== undefined && options.explicitStacks.length > 0
      ? [...options.explicitStacks]
      : detectStacks(targetDir);

  let containerfilePath: string | null = null;
  if (options.containerfile) {
    const abs = resolve(targetDir, options.containerfile);
    containerfilePath = existsSync(abs) ? abs : null;
  } else {
    for (const candidate of CONTAINERFILE_CANDIDATES) {
      const abs = join(targetDir, candidate);
      if (existsSync(abs)) {
        containerfilePath = abs;
        break;
      }
    }
  }

  let ignoreFilePath: string | null = null;
  for (const candidate of IGNORE_FILE_CANDIDATES) {
    const abs = join(targetDir, candidate);
    if (existsSync(abs)) {
      ignoreFilePath = abs;
      break;
    }
  }

  const composeSet = new Set<string>();
  if (options.composePaths && options.composePaths.length > 0) {
    for (const p of options.composePaths) {
      const abs = resolve(targetDir, p);
      if (existsSync(abs)) composeSet.add(abs);
    }
  } else {
    for (const candidate of COMPOSE_CANDIDATES) {
      const abs = join(targetDir, candidate);
      if (existsSync(abs)) composeSet.add(abs);
    }
  }

  return {
    detectedStacks,
    containerfilePath,
    ignoreFilePath,
    composeFiles: [...composeSet],
  };
}

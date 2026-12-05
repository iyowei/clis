/**
 * 本地源码软链态 (`source` origin 且存在外部软链) 探测与自动包管理器选型。
 */
import { posix, win32 } from 'node:path';

import {
  type GlobalRootMap,
  type PackageManager,
  detectInstallOriginFromPath,
  isWithinDir,
  joinForPath,
  normalizeSlashes,
} from './detect.ts';
import {
  type SpawnLike,
  defaultIsExecutable,
  isLocalNodeModulesBinDir,
  isYarnBerryVersion,
  parseAbsolutePathDirs,
  resolveExecutableInPath,
} from './exec-core.ts';
import { probeYarnVersion } from './probe.ts';
import {
  type SourceDevLink,
  type SourceLinkOps,
  readEnv,
  resolveEnvHomeDir,
  resolveLinkTarget,
  resolvePmGlobalBinDirs,
} from './source-link-ops.ts';

export type {
  RemovedDevLink,
  SourceDevLink,
  SourceLinkDeps,
  SourceLinkOps,
} from './source-link-ops.ts';
export {
  cleanupPostInstallDevLinks,
  createSourceLinkOps,
  partitionSourceDevLinks,
  resolveEnvHomeDir,
  resolvePmGlobalBinDirs,
  rollbackRemovedDevLinks,
  unlinkSourceDevLinks,
} from './source-link-ops.ts';

const DEFAULT_SOURCE_PM_ORDER: readonly PackageManager[] = [
  'bun',
  'pnpm',
  'npm',
  'yarn',
  'volta',
];
const WIN32_LINK_SUFFIXES = [
  '',
  '.exe',
  '.com',
  '.cmd',
  '.bat',
  '.ps1',
] as const;

function inferPmForLinkPath(
  linkPath: string,
  intermediateTarget: string | null,
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
  homeDir: string,
  globalRoots?: GlobalRootMap,
): PackageManager | undefined {
  const candidates =
    intermediateTarget !== null && intermediateTarget !== linkPath
      ? [linkPath, intermediateTarget]
      : [linkPath];
  for (const candidate of candidates) {
    const detected = detectInstallOriginFromPath({
      packageRoot: candidate,
      rawPaths: [candidate],
      env,
      pathExists: () => false,
      globalRoots,
    });
    if (detected.kind === 'global') return detected.pm;
  }
  for (const pm of DEFAULT_SOURCE_PM_ORDER) {
    for (const binDir of resolvePmGlobalBinDirs(pm, platform, env, homeDir)) {
      if (isWithinDir(linkPath, binDir)) return pm;
    }
  }
  return undefined;
}

function extractNodeModulesPackageDir(
  absTarget: string,
  packageName: string,
): string | null {
  const folded = normalizeSlashes(absTarget);
  const marker = `/node_modules/${packageName}`;
  const idx = folded.toLowerCase().lastIndexOf(marker.toLowerCase());
  if (idx < 0) return null;
  const end = idx + marker.length;
  const nextChar = folded.charAt(end);
  if (nextChar !== '' && nextChar !== '/') return null;
  return absTarget.slice(0, end);
}

function collectStandardGlobalPackageDirs(
  packageName: string,
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
  homeDir: string,
  globalRoots?: GlobalRootMap,
): string[] {
  const out: string[] = [];
  const bunGlobal = readEnv(env, platform, 'BUN_INSTALL_GLOBAL_DIR');
  if (bunGlobal !== '')
    out.push(joinForPath(bunGlobal, 'node_modules', packageName));
  const bunInstall = readEnv(env, platform, 'BUN_INSTALL');
  if (bunInstall !== '') {
    out.push(
      joinForPath(bunInstall, 'install', 'global', 'node_modules', packageName),
    );
  }
  if (homeDir !== '') {
    out.push(
      joinForPath(
        homeDir,
        '.bun',
        'install',
        'global',
        'node_modules',
        packageName,
      ),
    );
  }
  const npmPrefix = readEnv(
    env,
    platform,
    'NPM_CONFIG_PREFIX',
    'npm_config_prefix',
  );
  if (npmPrefix !== '') {
    out.push(
      platform === 'win32'
        ? joinForPath(npmPrefix, 'node_modules', packageName)
        : joinForPath(npmPrefix, 'lib', 'node_modules', packageName),
    );
  }
  const pnpmHome = readEnv(env, platform, 'PNPM_HOME');
  if (pnpmHome !== '') {
    out.push(joinForPath(pnpmHome, 'global', '5', 'node_modules', packageName));
  }
  if (homeDir !== '') {
    if (platform === 'darwin') {
      out.push(
        joinForPath(
          homeDir,
          'Library',
          'pnpm',
          'global',
          '5',
          'node_modules',
          packageName,
        ),
      );
    } else if (platform !== 'win32') {
      out.push(
        joinForPath(
          homeDir,
          '.local',
          'share',
          'pnpm',
          'global',
          '5',
          'node_modules',
          packageName,
        ),
      );
    }
  }
  if (platform === 'win32') {
    const appData = readEnv(env, platform, 'APPDATA', 'AppData');
    if (appData !== '')
      out.push(joinForPath(appData, 'npm', 'node_modules', packageName));
    const localApp = readEnv(env, platform, 'LOCALAPPDATA', 'LocalAppData');
    if (localApp !== '') {
      out.push(
        joinForPath(
          localApp,
          'pnpm',
          'global',
          '5',
          'node_modules',
          packageName,
        ),
      );
    }
  } else {
    out.push(posix.join('/opt/homebrew/lib/node_modules', packageName));
    out.push(posix.join('/usr/local/lib/node_modules', packageName));
  }
  if (globalRoots !== undefined) {
    for (const root of Object.values(globalRoots)) {
      if (typeof root !== 'string' || root === '') continue;
      out.push(
        root.replaceAll('\\', '/').toLowerCase().endsWith('/node_modules')
          ? joinForPath(root, packageName)
          : joinForPath(root, 'node_modules', packageName),
      );
    }
  }
  return out;
}

/** 探测从源码包根之外指向当前源码工作树的开发态软链 (PATH bin / argv / bun|npm|pnpm link) */
export function findSourceDevSymlinks(input: {
  binName: string;
  meta: { name: string; rawPackageRoot: string; packageRoot: string };
  argvEntry?: string;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  homeDir?: string;
  globalRoots?: GlobalRootMap;
  ops: SourceLinkOps;
}): SourceDevLink[] {
  const { binName, meta, platform, env, globalRoots, ops } = input;
  const pathImpl = platform === 'win32' ? win32 : posix;
  const home = resolveEnvHomeDir(env, platform, input.homeDir);
  const resolvedRoot = ops.realpath(meta.packageRoot);
  const found: SourceDevLink[] = [];
  const seen = new Set<string>();

  const insideRepo = (p: string): boolean =>
    isWithinDir(p, resolvedRoot) || isWithinDir(p, meta.packageRoot);

  const inspectCandidate = (
    candidate: string,
    kind: 'bin' | 'package-dir',
  ): SourceDevLink | null => {
    if (candidate.trim() === '') return null;
    const parentReal = ops.realpath(pathImpl.dirname(candidate));
    const canonical = pathImpl.join(parentReal, pathImpl.basename(candidate));
    const folded = normalizeSlashes(canonical).replace(/\/+$/, '');
    const key = platform === 'win32' ? folded.toLowerCase() : folded;
    if (seen.has(key)) return null;
    // 硬边界: 同时校验字面路径与父目录 realpath, 绝不误删 /tmp 等目录软链映射入源码仓内部的文件
    if (
      insideRepo(candidate) ||
      insideRepo(parentReal) ||
      insideRepo(canonical)
    ) {
      return null;
    }
    if (!ops.isSymlink(candidate)) return null;
    const targetReal = ops.realpath(candidate);
    if (!insideRepo(targetReal)) return null;

    const intermediate = ops.realpath(
      ops.readlink(candidate) !== null
        ? resolveLinkTarget(candidate, ops.readlink(candidate)!, platform)
        : candidate,
    );
    const inferredPm = inferPmForLinkPath(
      candidate,
      intermediate,
      platform,
      env,
      home,
      globalRoots,
    );
    if (kind === 'package-dir' && inferredPm === undefined) return null;

    seen.add(key);
    const entry: SourceDevLink =
      inferredPm !== undefined
        ? { path: candidate, kind, inferredPm }
        : { path: candidate, kind };
    found.push(entry);

    if (kind === 'bin') {
      const rawTgt = ops.readlink(candidate);
      const firstHop =
        rawTgt !== null ? resolveLinkTarget(candidate, rawTgt, platform) : null;
      const linkedPkgDir =
        firstHop !== null
          ? extractNodeModulesPackageDir(firstHop, meta.name)
          : null;
      if (linkedPkgDir !== null) inspectCandidate(linkedPkgDir, 'package-dir');
    }
    return entry;
  };

  inspectCandidate(meta.rawPackageRoot, 'package-dir');
  for (const dir of parseAbsolutePathDirs(env, platform)) {
    if (isLocalNodeModulesBinDir(dir)) continue;
    if (platform === 'win32') {
      for (const suffix of WIN32_LINK_SUFFIXES) {
        inspectCandidate(win32.join(dir, `${binName}${suffix}`), 'bin');
      }
    } else {
      inspectCandidate(posix.join(dir, binName), 'bin');
    }
  }
  if (
    typeof input.argvEntry === 'string' &&
    input.argvEntry !== '' &&
    !isLocalNodeModulesBinDir(pathImpl.dirname(input.argvEntry))
  ) {
    inspectCandidate(input.argvEntry, 'bin');
  }
  for (const stdDir of collectStandardGlobalPackageDirs(
    meta.name,
    platform,
    env,
    home,
    globalRoots,
  )) {
    inspectCandidate(stdDir, 'package-dir');
  }
  return found;
}

/** 全局态运行时的只读健康扫描: 探测 PATH 中是否还挂着指向本地源码树的遗留软链 */
export function findShadowSourceLinksInPath(input: {
  binName: string;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  ops: SourceLinkOps;
  pathExists: (path: string) => boolean;
}): string[] {
  const { binName, platform, env, ops, pathExists } = input;
  const pathImpl = platform === 'win32' ? win32 : posix;
  const hits: string[] = [];
  for (const dir of parseAbsolutePathDirs(env, platform)) {
    if (isLocalNodeModulesBinDir(dir)) continue;
    const names =
      platform === 'win32'
        ? WIN32_LINK_SUFFIXES.map((s) => `${binName}${s}`)
        : [binName];
    for (const name of names) {
      const cand = pathImpl.join(dir, name);
      if (!ops.isSymlink(cand)) continue;
      const targetReal = ops.realpath(cand);
      const pkgRoot = pathImpl.dirname(pathImpl.dirname(targetReal));
      if (
        !targetReal.replaceAll('\\', '/').includes('/node_modules/') &&
        pathExists(joinForPath(pkgRoot, 'src', 'cli.ts'))
      ) {
        hits.push(cand);
      }
    }
  }
  return hits;
}

/** 自动清理全局态 PATH 中遗留的本地源码软链 (二次校验确为指向含 src/cli.ts 源码仓的软链, 绝不误删真实安装) */
export function cleanupShadowSourceLinksInPath(input: {
  shadowLinks: readonly string[];
  platform: NodeJS.Platform;
  ops: SourceLinkOps;
  pathExists: (path: string) => boolean;
}): { unlinked: string[]; failed: Array<{ path: string; reason: string }> } {
  const { shadowLinks, platform, ops, pathExists } = input;
  const pathImpl = platform === 'win32' ? win32 : posix;
  const unlinked: string[] = [];
  const failed: Array<{ path: string; reason: string }> = [];
  for (const cand of shadowLinks) {
    if (!ops.isSymlink(cand)) continue;
    const targetReal = ops.realpath(cand);
    const pkgRoot = pathImpl.dirname(pathImpl.dirname(targetReal));
    if (
      targetReal.replaceAll('\\', '/').includes('/node_modules/') ||
      !pathExists(joinForPath(pkgRoot, 'src', 'cli.ts'))
    ) {
      continue;
    }
    try {
      ops.unlink(cand);
      unlinked.push(cand);
    } catch (error) {
      failed.push({
        path: cand,
        reason: error instanceof Error ? error.message : String(error),
      });
    }
  }
  return { unlinked, failed };
}

function isPmAvailableForGlobalInstall(
  pm: PackageManager,
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
  deps?: {
    isFile?: (path: string) => boolean;
    probeYarn?: () => string | null;
    spawnFn?: SpawnLike;
  },
): boolean {
  const isFile = deps?.isFile ?? defaultIsExecutable;
  if (resolveExecutableInPath(pm, platform, env, isFile) === null) return false;
  if (pm === 'yarn') {
    const yarnVer =
      deps?.probeYarn !== undefined
        ? deps.probeYarn()
        : probeYarnVersion(platform, env, deps?.spawnFn, isFile);
    // Yarn v2+ (Berry) 或探测失败/阻塞的 Corepack shim 一律不自动选用
    if (yarnVer === null || isYarnBerryVersion(yarnVer)) return false;
  }
  return true;
}

/** 为源码软链态自动挑选全局安装器: 优先沿用链接 PM, 其次优先选全局 bin 目录已在 PATH 的可用安装器 */
export function resolveDefaultPmForSource(input: {
  devLinks: readonly SourceDevLink[];
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  homeDir?: string;
  isFile?: (path: string) => boolean;
  probeYarn?: () => string | null;
  spawnFn?: SpawnLike;
}): PackageManager | undefined {
  const { devLinks, platform, env } = input;
  const home = resolveEnvHomeDir(env, platform, input.homeDir);
  const pathDirs = parseAbsolutePathDirs(env, platform);
  const binInPath = (pm: PackageManager): boolean =>
    resolvePmGlobalBinDirs(pm, platform, env, home).some((b) =>
      pathDirs.some((d) => isWithinDir(d, b) && isWithinDir(b, d)),
    );

  const preferred: PackageManager[] = [];
  for (const link of devLinks) {
    if (link.kind === 'package-dir' && link.inferredPm !== undefined) {
      if (!preferred.includes(link.inferredPm)) preferred.push(link.inferredPm);
    }
  }
  for (const link of devLinks) {
    if (link.kind === 'bin' && link.inferredPm !== undefined) {
      if (!preferred.includes(link.inferredPm)) preferred.push(link.inferredPm);
    }
  }
  for (const pm of DEFAULT_SOURCE_PM_ORDER) {
    if (binInPath(pm) && !preferred.includes(pm)) preferred.push(pm);
  }
  for (const pm of DEFAULT_SOURCE_PM_ORDER) {
    if (!preferred.includes(pm)) preferred.push(pm);
  }
  for (const pm of preferred) {
    if (isPmAvailableForGlobalInstall(pm, platform, env, input)) return pm;
  }
  return undefined;
}

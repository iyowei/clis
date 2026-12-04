/**
 * `runSelfUpdate` 流程辅助函数: 来源文案、跨 PM 阴影警示、动态实查复核与升级后轻复核 (中英双语)。
 */
import { existsSync, readFileSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import { type Locale, t } from '@iyowei/cli-i18n';

import {
  type EphemeralRunner,
  type GlobalRootMap,
  type InstallOrigin,
  LIB_NODE_MODULES_HEURISTIC_REASON,
  type PackageManager,
  type ProjectPackageManager,
  detectInstallOriginFromPath,
  isWithinDir,
  joinForPath,
  safeRealpath,
} from './detect.ts';
import {
  defaultIsFile,
  isLocalNodeModulesBinDir,
  parseAbsolutePathDirs,
} from './exec-core.ts';
import { type SpawnLike, probeGlobalRoots } from './executor.ts';
import { compareSemver } from './semver.ts';
import { type UpdateUi, createUpdateUi, sanitizeText } from './ui.ts';

export interface PackageMetaRef {
  name: string;
  version: string;
  isPrivate?: boolean;
  rawPackageRoot: string;
  packageRoot: string;
}

export interface UpdateIORef {
  out: (line: string) => void;
  err: (line: string) => void;
}

export interface OriginResolveDeps {
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  homeDir?: string;
  argvEntry?: string;
  pathExists?: (path: string) => boolean;
  isFile?: (path: string) => boolean;
  readText?: (path: string) => string | null;
  realpath?: (path: string) => string;
  probeRoots?: () => GlobalRootMap;
  spawnFn?: SpawnLike;
}

export interface PostUpgradeCheckInput {
  binName: string;
  meta: PackageMetaRef;
  origin: InstallOrigin;
  targetPm: PackageManager;
  targetSpec: string;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  readText?: (path: string) => string | null;
  pathExists?: (path: string) => boolean;
  isFile?: (path: string) => boolean;
  realpath?: (path: string) => string;
  devLinksRemoved?: boolean;
  postUnlinkedPaths?: readonly string[];
  io: UpdateIORef;
  ui?: UpdateUi;
  locale?: Locale;
}

export function sanitize(raw: string): string {
  return sanitizeText(raw);
}

export function formatVersionLabel(spec: string): string {
  return /^\d/.test(spec) ? `v${spec}` : spec;
}

function defaultReadText(path: string): string | null {
  try {
    return readFileSync(path, 'utf8');
  } catch {
    return null;
  }
}

export function ephemeralHintCommand(
  runner: EphemeralRunner,
  packageName: string,
): string {
  switch (runner) {
    case 'bunx':
      return `bunx ${packageName}@latest`;
    case 'npx':
      return `npx ${packageName}@latest`;
    case 'pnpm-dlx':
      return `pnpm dlx ${packageName}@latest`;
    case 'yarn-dlx':
      return `yarn dlx ${packageName}@latest`;
    case 'deno':
      return `deno run -A npm:${packageName}@latest`;
  }
}

export function localProjectHintCommand(
  pm: ProjectPackageManager,
  packageName: string,
): string {
  switch (pm) {
    case 'bun':
      return `bun add -D ${packageName}@latest`;
    case 'pnpm':
      return `pnpm add -D ${packageName}@latest`;
    case 'yarn':
      return `yarn add -D ${packageName}@latest`;
    case 'npm':
      return `npm install -D ${packageName}@latest`;
  }
}

const ORIGIN_REASON_EN: Readonly<Record<string, string>> = {
  '命中 Volta 全局工具安装目录': 'Volta global directory',
  '命中 Bun 全局安装目录 (~/.bun)': 'Bun global directory (~/.bun)',
  '命中 pnpm 全局安装目录': 'pnpm global directory',
  '命中 Yarn 全局安装目录': 'Yarn global directory',
  '命中 npm 全局安装目录': 'npm global directory',
  '命中标准 <prefix>/lib/node_modules 全局目录':
    'standard <prefix>/lib/node_modules',
  '位于环境变量 VOLTA_HOME 目录内': 'VOLTA_HOME directory',
  '位于环境变量 BUN_INSTALL 目录内': 'BUN_INSTALL directory',
  '位于环境变量 BUN_INSTALL_GLOBAL_DIR 目录内':
    'BUN_INSTALL_GLOBAL_DIR directory',
  '位于环境变量 PNPM_HOME 目录内': 'PNPM_HOME directory',
  '位于环境变量 NPM_CONFIG_PREFIX 目录内': 'NPM_CONFIG_PREFIX directory',
  '位于 npx 临时缓存目录 (_npx)': 'npx cache (_npx)',
  '位于 bunx 临时执行目录': 'bunx cache',
  '位于 pnpm dlx 临时缓存目录': 'pnpm dlx cache',
  '位于 yarn dlx 临时执行目录': 'yarn dlx cache',
  '位于 Deno npm 缓存目录 (/deno/npm/)': 'Deno npm cache (/deno/npm/)',
  '命中 Homebrew Cellar 安装目录': 'Homebrew Cellar directory',
  '包根目录位于本地源码工作树 (存在 src/cli.ts)':
    'package root is inside a local source tree (src/cli.ts found)',
  未匹配已知全局包管理器路径或本地源码工作树:
    'did not match any known global package manager or local source tree',
};

export function translateOriginReason(reason: string): string {
  const mapped = ORIGIN_REASON_EN[reason];
  if (mapped !== undefined) return mapped;
  const probed = /^匹配\s+(\S+)\s+实查全局目录\s+\((.+)\)$/.exec(reason);
  if (probed !== null) return `probed ${probed[1]} global root (${probed[2]})`;
  const localPkg = /^位于项目本地 node_modules \((.+)\)$/.exec(reason);
  if (localPkg !== null)
    return `inside local project node_modules (${localPkg[1]})`;
  return reason;
}

/** 构造人读的安装来源描述 */
export function describeOrigin(
  origin: InstallOrigin,
  locale: Locale = 'zh',
  isSourceSymlink = false,
): string {
  if (locale === 'en') {
    switch (origin.kind) {
      case 'global':
        return `${origin.pm} global install (${translateOriginReason(origin.reason)})`;
      case 'standalone':
        return `standalone script install (${origin.packageRoot})`;
      case 'homebrew':
        return `Homebrew (${origin.formulaRef})`;
      case 'ephemeral':
        return `${origin.runner} temporary run (${translateOriginReason(origin.reason)})`;
      case 'source':
        return isSourceSymlink
          ? `local source symlink (${origin.packageRoot})`
          : `local source checkout (${origin.packageRoot})`;
      case 'local-project':
        return `local project dependency (${origin.projectDir})`;
      case 'unknown':
        return `unrecognized location (${origin.packageRoot})`;
    }
  }
  switch (origin.kind) {
    case 'global':
      return `${origin.pm} 全局安装 (${origin.reason})`;
    case 'standalone':
      return `独立脚本安装 (${origin.packageRoot})`;
    case 'homebrew':
      return `Homebrew 安装 (${origin.formulaRef})`;
    case 'ephemeral':
      return `${origin.runner} 临时运行 (${origin.reason})`;
    case 'source':
      return isSourceSymlink
        ? `本地源码软链态 (${origin.packageRoot})`
        : `本地源码开发态 (${origin.packageRoot})`;
    case 'local-project':
      return `项目本地依赖 (${origin.projectDir})`;
    case 'unknown':
      return `未知安装位置 (${origin.packageRoot})`;
  }
}

/** 当 --pm 跨安装器覆盖当前运行来源时, 输出醒目的双副本 PATH 阴影警示 */
export function warnCrossPmOverride(
  origin: InstallOrigin,
  targetPm: PackageManager,
  io: UpdateIORef,
  ui: UpdateUi = createUpdateUi({ stdout: false, stderr: false }),
  locale: Locale = 'zh',
): void {
  if (origin.kind === 'global' && origin.pm !== targetPm) {
    io.out(
      ui.warn(
        t(
          locale,
          `注意: 当前命令实际由 ${origin.pm} 全局安装, 改用 ${targetPm} 安装会在磁盘产生双份副本, PATH 靠前的旧副本可能遮蔽新版本!`,
          `Note: Currently installed globally via ${origin.pm}; installing via ${targetPm} creates a second copy that may be shadowed in PATH.`,
        ),
      ),
    );
    return;
  }
  if (origin.kind === 'standalone') {
    io.out(
      ui.warn(
        t(
          locale,
          `注意: 当前运行在独立脚本安装目录 (${sanitize(origin.packageRoot)}), 通过 ${targetPm} 全局安装会产生独立全局副本, 请核对 PATH 优先级避免版本阴影!`,
          `Note: Currently installed via standalone script (${sanitize(origin.packageRoot)}); installing globally via ${targetPm} creates a separate global copy.`,
        ),
      ),
    );
    return;
  }
  if (origin.kind === 'homebrew') {
    io.out(
      ui.warn(
        t(
          locale,
          `注意: 当前命令实际由 Homebrew 安装 (${sanitize(origin.formulaRef)}), 改用 ${targetPm} 全局安装会产生双份副本, PATH 靠前的副本可能遮蔽新版本!`,
          `Note: Currently installed via Homebrew (${sanitize(origin.formulaRef)}); installing globally via ${targetPm} creates a second copy that may be shadowed in PATH.`,
        ),
      ),
    );
    return;
  }
  if (origin.kind === 'source') {
    io.out(
      ui.warn(
        t(
          locale,
          `注意: 当前运行在本地源码工作树 (${sanitize(origin.packageRoot)}), 通过 ${targetPm} 全局安装会另装一份全局副本, 请注意与本地源码运行方式区分避免版本阴影!`,
          `Note: Running from local source (${sanitize(origin.packageRoot)}); installing globally via ${targetPm} creates a separate global copy.`,
        ),
      ),
    );
    return;
  }
  if (origin.kind === 'local-project') {
    io.out(
      ui.warn(
        t(
          locale,
          `注意: 当前运行在项目本地依赖 (${sanitize(origin.projectDir)}), 通过 ${targetPm} 全局安装不会更新项目本地依赖, 且可能被本地副本遮蔽!`,
          `Note: Running from local project dependency (${sanitize(origin.projectDir)}); a global install via ${targetPm} will not update the project dependency.`,
        ),
      ),
    );
  }
}

export function resolveOrigin(
  meta: PackageMetaRef,
  deps: OriginResolveDeps,
): InstallOrigin {
  const env = deps.env ?? process.env;
  const pathExists = deps.pathExists ?? existsSync;
  const platform = deps.platform ?? process.platform;
  const rawPaths: string[] = [meta.rawPackageRoot];
  const entryArg = deps.argvEntry ?? process.argv[1];
  if (typeof entryArg === 'string' && entryArg !== '') {
    rawPaths.push(entryArg);
  }

  const firstPass = detectInstallOriginFromPath({
    packageRoot: meta.packageRoot,
    rawPaths,
    env,
    pathExists,
    readText: deps.readText,
    realpath: deps.realpath,
  });

  const needsDynamicProbe =
    firstPass.kind === 'unknown' ||
    firstPass.kind === 'local-project' ||
    (firstPass.kind === 'global' &&
      firstPass.reason === LIB_NODE_MODULES_HEURISTIC_REASON);

  if (!needsDynamicProbe) return firstPass;

  if (
    meta.packageRoot
      .replaceAll('\\', '/')
      .toLowerCase()
      .includes('/node_modules/')
  ) {
    const globalRoots =
      deps.probeRoots !== undefined
        ? deps.probeRoots()
        : probeGlobalRoots(platform, env, deps.spawnFn, {
            homeDir: deps.homeDir,
            readText: deps.readText,
            pathExists,
            isFile: deps.isFile,
          });
    if (Object.keys(globalRoots).length > 0) {
      return detectInstallOriginFromPath({
        packageRoot: meta.packageRoot,
        rawPaths,
        env,
        pathExists,
        globalRoots,
      });
    }
  }
  return firstPass;
}

function resolveExecutableSkippingLocalBin(
  binName: string,
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
  isFile: (path: string) => boolean,
): { path: string } | null {
  const dirs = parseAbsolutePathDirs(env, platform);
  const pathImpl = platform === 'win32' ? win32 : posix;
  const exts = platform === 'win32' ? ['.exe', '.com', '.cmd', '.bat'] : [''];
  for (const dir of dirs) {
    if (isLocalNodeModulesBinDir(dir)) continue;
    for (const ext of exts) {
      const candidate = pathImpl.join(dir, `${binName}${ext}`);
      if (isFile(candidate)) return { path: candidate };
    }
  }
  return null;
}

export function verifyPostUpgrade(input: PostUpgradeCheckInput): void {
  const locale = input.locale ?? 'zh';
  const ui =
    input.ui ?? createUpdateUi({ stdout: false, stderr: false }, locale);
  const readText = input.readText ?? defaultReadText;
  const realpathFn = input.realpath ?? safeRealpath;
  let unchangedAtOldRoot = false;

  // 仅全球包安装来源 (origin.kind === 'global') 期望对比原安装目录 package.json 版本变化;
  // 源码/临时执行/项目依赖均不改写原位置版本
  if (input.devLinksRemoved !== true && input.origin.kind === 'global') {
    const pkgText = readText(
      joinForPath(input.meta.packageRoot, 'package.json'),
    );
    if (pkgText !== null) {
      try {
        const parsed = JSON.parse(pkgText) as { version?: unknown };
        const afterVersion =
          typeof parsed.version === 'string' ? parsed.version : undefined;
        const expectedHigher =
          input.targetSpec !== 'latest' &&
          compareSemver(input.meta.version, input.targetSpec) === -1;
        if (
          expectedHigher &&
          afterVersion !== undefined &&
          afterVersion === input.meta.version
        ) {
          unchangedAtOldRoot = true;
          input.io.out(
            ui.warn(
              t(
                locale,
                `提示: 原安装目录 (${sanitize(input.meta.packageRoot)}) 的版本仍为 ${formatVersionLabel(sanitize(afterVersion))}, 新版本可能安装到了其他位置, 请运行 ${sanitize(input.binName)} --version 核查。`,
                `Note: Version in ${sanitize(input.meta.packageRoot)} is still ${formatVersionLabel(sanitize(afterVersion))}; verify active binary with '${sanitize(input.binName)} --version'.`,
              ),
            ),
          );
        }
      } catch {
        // package.json 不可解析时不干扰成功结果
      }
    }
  }

  const normalizeKey = (p: string): string => {
    const clean = p.replaceAll('\\', '/');
    return input.platform === 'win32' ? clean.toLowerCase() : clean;
  };
  const postUnlinked = input.postUnlinkedPaths ?? [];
  const postUnlinkedSet =
    postUnlinked.length > 0 ? new Set(postUnlinked.map(normalizeKey)) : null;
  const baseIsFile = input.isFile ?? defaultIsFile;
  const effectiveIsFile =
    postUnlinkedSet !== null
      ? (p: string): boolean =>
          !postUnlinkedSet.has(normalizeKey(p)) && baseIsFile(p)
      : baseIsFile;

  const resolvedBin = resolveExecutableSkippingLocalBin(
    input.binName,
    input.platform,
    input.env,
    effectiveIsFile,
  );
  if (resolvedBin === null) {
    if (input.devLinksRemoved === true) {
      input.io.out(
        ui.warn(
          t(
            locale,
            `提示: 源码软链已卸载, 但当前 PATH 中未找到 ${sanitize(input.binName)}, 请确认 ${input.targetPm} 全局 bin 目录已加入 PATH。`,
            `Note: Source symlink(s) unlinked, but '${sanitize(input.binName)}' was not found in PATH; ensure ${input.targetPm}'s global bin directory is in PATH.`,
          ),
        ),
      );
    }
    return;
  }

  const resolvedReal = realpathFn(resolvedBin.path);
  const binOrigin = detectInstallOriginFromPath({
    packageRoot: resolvedReal,
    rawPaths: [resolvedBin.path],
    env: input.env,
    pathExists: input.pathExists ?? existsSync,
  });
  const isSamePmInPlace =
    input.origin.kind === 'global' && input.origin.pm === input.targetPm;
  const pointsToOldRoot = isWithinDir(resolvedReal, input.meta.packageRoot);
  // 同包管理器原地升级 (如 bun -> bun) 会直接覆写原目录, resolvedReal 落在原目录内且版本已推进属正常终态;
  // 仅跨源/跨包管理器切换或原目录版本未变化时, 指向旧根才构成 PATH 遮蔽
  const pointsToStaleOldRoot =
    pointsToOldRoot && (!isSamePmInPlace || unchangedAtOldRoot);
  const mismatchPm =
    binOrigin.kind === 'global' && binOrigin.pm !== input.targetPm;
  const shadowedBySourceOrStandalone =
    binOrigin.kind === 'source' ||
    binOrigin.kind === 'standalone' ||
    binOrigin.kind === 'homebrew';

  if (
    pointsToStaleOldRoot ||
    mismatchPm ||
    shadowedBySourceOrStandalone ||
    (!isSamePmInPlace && unchangedAtOldRoot)
  ) {
    input.io.out(
      ui.warn(
        t(
          locale,
          `提示: 当前 PATH 中的 ${sanitize(input.binName)} 仍指向旧路径 (${sanitize(resolvedBin.path)}), 可能遮蔽 ${input.targetPm} 新安装的版本, 请检查 PATH 优先级。`,
          `Note: '${sanitize(input.binName)}' in PATH still resolves to ${sanitize(resolvedBin.path)}, which may shadow the ${input.targetPm} install.`,
        ),
      ),
    );
    return;
  }

  if (postUnlinked.length > 0 && input.platform !== 'win32') {
    input.io.out(
      ui.hint(
        t(
          locale,
          '若当前终端仍缓存旧路径, 请执行 hash -r (bash/zsh) 或 rehash (zsh) 刷新命令缓存。',
          "If your shell still caches the old path, run 'hash -r' or 'rehash'.",
        ),
      ),
    );
  }
}

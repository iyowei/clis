/**
 * 跨安装来源卸载计划构造 (纯函数 / 仅只读探针):
 * 支持 Homebrew (`brew uninstall`)、五大全局包管理器 (`bun`/`npm`/`pnpm`/`yarn`/`volta`)、
 * 一键独立脚本 (删除入口、应用目录及末项时回收私有 runtime) 以及 XDG 配置目录定位与 PATH 残影复查。
 */
import { posix, win32 } from 'node:path';

import { type Locale, resolveLangConfigPath, t } from '@iyowei/cli-i18n';

import {
  type HomebrewOrigin,
  type PackageManager,
  type StandaloneOrigin,
  isWithinDir,
  joinForPath,
} from './detect.ts';
import {
  defaultIsExecutable,
  isLocalNodeModulesBinDir,
  isYarnBerryVersion,
  parseAbsolutePathDirs,
  resolveExecutableInPath,
  resolvePmInvocation,
} from './exec-core.ts';
import { type CommandSpec, type UpgradePlanOutcome } from './executor.ts';
import { isSafeHomebrewPrefix } from './homebrew-origin.ts';
import { isValidPackageName } from './semver.ts';
import {
  assertPathsNoSymlinkAncestors,
  isAbsoluteAnyFlavor,
  isRealPathHomeOrDirectChild,
  isReservedSystemParentDir,
  isWinStylePath,
  normalizeCanonicalPath,
  normalizeComparablePath,
} from './standalone-safety.ts';
import {
  hasRemainingAppsInDir,
  resolveUninstallHomeGuard,
} from './uninstall-home-guard.ts';
import type {
  SelfUninstallRunOptions,
  UninstallHookPlanItem,
} from './uninstall.ts';

const SAFE_FORMULA_REF_RE =
  /^(?:[a-z0-9][a-z0-9._-]{0,63}\/[a-z0-9][a-z0-9._-]{0,63}\/)?[a-z0-9][a-z0-9@._+-]{0,127}$/i;

/** 计算工具的标准 XDG / Windows 配置目录 (`~/.config/<tool>` 或 `%APPDATA%\<tool>`) */
export function resolveToolConfigDir(options: {
  toolName: string;
  platform?: NodeJS.Platform;
  homeDir?: string;
  env?: NodeJS.ProcessEnv;
}): string {
  const platform = options.platform ?? process.platform;
  const langPath = resolveLangConfigPath({
    toolName: options.toolName,
    platform,
    homedir: options.homeDir,
    env: options.env,
  });
  if (langPath === '') return '';
  return platform === 'win32'
    ? win32.dirname(langPath)
    : posix.dirname(langPath);
}

/** 校验待删除目录是否安全 (严禁相对路径、控制符、首尾空白、多斜杠、设备前缀、UNC、根目录、系统保留父目录或任意用户家目录本体/直属子项) */
export function isSafeRemovableConfigDir(
  configDir: string,
  toolName: string,
  homeDir?: string,
): boolean {
  if (/[\0\r\n]/.test(configDir)) return false;
  const trimmed = configDir.trim();
  if (trimmed === '' || configDir !== trimmed) return false;
  if (!isAbsoluteAnyFlavor(trimmed)) return false;
  const norm = normalizeCanonicalPath(trimmed);
  if (norm === '' || norm === '/' || /^[A-Za-z]:$/i.test(norm)) return false;
  const lowerNorm = norm.toLowerCase();
  if (
    /^\/(?:users|home)\/[^/]+$/.test(lowerNorm) ||
    /^[a-z]:\/users\/[^/]+$/.test(lowerNorm)
  ) {
    return false;
  }
  const slash = norm.lastIndexOf('/');
  const parentDir = slash <= 0 ? '/' : norm.slice(0, slash);
  const lowerParent = parentDir.toLowerCase();
  if (homeDir !== undefined && homeDir.trim() !== '') {
    const normHome = normalizeCanonicalPath(homeDir.trim()).toLowerCase();
    if (
      lowerNorm === normHome ||
      lowerParent === normHome ||
      normHome.startsWith(`${lowerNorm}/`)
    ) {
      return false;
    }
  }
  if (isReservedSystemParentDir(parentDir)) return false;
  const base = slash >= 0 ? norm.slice(slash + 1) : '';
  const expected = toolName.trim();
  return isWinStylePath(trimmed)
    ? base.toLowerCase() === expected.toLowerCase()
    : base === expected;
}

/** 预览阶段解析并校验工具配置目录是否存在且通过全部卸载安全护栏 */
export function resolveToolConfigPreview(options: {
  toolName: string;
  homeDir?: string;
  env: Record<string, string | undefined>;
  platform: NodeJS.Platform;
  pathExists: (path: string) => boolean;
  isSymlink?: (path: string) => boolean;
}): { configDir: string; configExists: boolean } {
  const configDir = resolveToolConfigDir(options);
  if (configDir === '') return { configDir, configExists: false };
  const homeGuard = resolveUninstallHomeGuard({
    homeDir: options.homeDir,
    env: options.env,
    platform: options.platform,
  });
  if (homeGuard.invalidExplicitHome) return { configDir, configExists: false };
  let symlinkSafe = true;
  try {
    assertPathsNoSymlinkAncestors(
      [configDir],
      options.isSymlink,
      options.platform,
    );
  } catch {
    symlinkSafe = false;
  }
  const homeSafe =
    isSafeRemovableConfigDir(configDir, options.toolName) &&
    homeGuard.homeDirs.every(
      (h) =>
        isSafeRemovableConfigDir(configDir, options.toolName, h) &&
        !isRealPathHomeOrDirectChild(configDir, h, options.platform),
    );
  const configExists = symlinkSafe && homeSafe && options.pathExists(configDir);
  return { configDir, configExists };
}

/** 构造面向人类展示与复制的全局包管理器卸载命令 */
export function formatPmUninstallCommand(
  pm: PackageManager,
  packageName: string,
): string {
  switch (pm) {
    case 'bun':
      return `bun remove -g ${packageName}`;
    case 'npm':
      return `npm uninstall -g ${packageName}`;
    case 'pnpm':
      return `pnpm remove -g ${packageName}`;
    case 'yarn':
      return `yarn global remove ${packageName}`;
    case 'volta':
      return `volta uninstall ${packageName}`;
  }
}

function buildPmUninstallArgs(
  pm: PackageManager,
  packageName: string,
): string[] {
  switch (pm) {
    case 'bun':
      return ['remove', '-g', packageName];
    case 'npm':
      return ['uninstall', '-g', packageName];
    case 'pnpm':
      return ['remove', '-g', packageName];
    case 'yarn':
      return ['global', 'remove', packageName];
    case 'volta':
      return ['uninstall', packageName];
  }
}

/** 构造五大全局包管理器卸载计划 (零 shell 拼接, 含 Yarn Berry 拦截与强输入校验) */
export function buildPmUninstallPlan(input: {
  pm: PackageManager;
  packageName: string;
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  isFile?: (path: string) => boolean;
  yarnVersion?: string | null;
  locale?: Locale;
}): UpgradePlanOutcome {
  const locale = input.locale ?? 'zh';
  if (!isValidPackageName(input.packageName)) {
    return {
      ok: false,
      reason: t(
        locale,
        `非法包名: ${input.packageName}`,
        `Invalid package name: ${input.packageName}`,
      ),
    };
  }
  const platform = input.platform ?? process.platform;
  const env = input.env ?? process.env;
  const isFile = input.isFile ?? defaultIsExecutable;
  const displayCommand = formatPmUninstallCommand(input.pm, input.packageName);

  if (input.pm === 'yarn' && isYarnBerryVersion(input.yarnVersion ?? null)) {
    return {
      ok: false,
      reason: t(
        locale,
        `当前环境的 Yarn (${input.yarnVersion?.trim()}) 为 v2+ (Berry), 官方已移除 yarn global remove 命令, 请改用 --pm bun / --pm npm / --pm pnpm`,
        `Yarn (${input.yarnVersion?.trim()}) is v2+ (Berry), which removed 'yarn global remove'; rerun with --pm bun, --pm npm, or --pm pnpm`,
      ),
    };
  }

  const pmArgs = buildPmUninstallArgs(input.pm, input.packageName);
  const invocation = resolvePmInvocation(
    input.pm,
    pmArgs,
    platform,
    env,
    isFile,
  );
  if (invocation === null) {
    return {
      ok: false,
      reason: t(
        locale,
        `当前 PATH 中未找到 ${input.pm} 可执行文件, 无法自动执行卸载`,
        `${input.pm} executable was not found in PATH`,
      ),
      fallbackCommand: displayCommand,
    };
  }

  const plan: CommandSpec = {
    command: invocation.command,
    args: invocation.args,
    displayCommand,
    ...(invocation.windowsVerbatimArguments === true
      ? { windowsVerbatimArguments: true }
      : {}),
  };
  return { ok: true, plan };
}

/** 构造 Homebrew 卸载计划 (`brew uninstall <formulaRef>`, 优先 `<prefix>/bin/brew`) */
export function buildHomebrewUninstallPlan(input: {
  origin: HomebrewOrigin;
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  isFile?: (path: string) => boolean;
  locale?: Locale;
}): UpgradePlanOutcome {
  const locale = input.locale ?? 'zh';
  const { formulaRef, prefix } = input.origin;
  if (
    formulaRef === '' ||
    formulaRef.includes('..') ||
    !SAFE_FORMULA_REF_RE.test(formulaRef)
  ) {
    return {
      ok: false,
      reason: t(
        locale,
        `非法 Homebrew Formula 名称: ${formulaRef}`,
        `Invalid Homebrew formula reference: ${formulaRef}`,
      ),
    };
  }

  const platform = input.platform ?? process.platform;
  const env = input.env ?? process.env;
  const isFile = input.isFile ?? defaultIsExecutable;
  const displayCommand = `brew uninstall ${formulaRef}`;

  const prefixBrew = isSafeHomebrewPrefix(prefix)
    ? joinForPath(prefix, 'bin', 'brew')
    : '';
  let brewCommand: string | null =
    prefixBrew !== '' && isFile(prefixBrew) ? prefixBrew : null;
  if (brewCommand === null) {
    const found = resolveExecutableInPath('brew', platform, env, isFile);
    brewCommand = found !== null ? found.path : null;
  }

  if (brewCommand === null) {
    return {
      ok: false,
      reason: t(
        locale,
        '当前环境未找到 brew 可执行文件, 无法自动执行 Homebrew 卸载',
        'brew executable was not found in PATH or Homebrew prefix',
      ),
      fallbackCommand: displayCommand,
    };
  }

  return {
    ok: true,
    plan: {
      command: brewCommand,
      args: ['uninstall', formulaRef],
      displayCommand,
    },
  };
}

/** 一键脚本安装的清理目标清单 */
export interface StandaloneCleanupTargets {
  binPath: string;
  binDir: string;
  appDir: string;
  appsDir: string;
  runtimeDir: string;
  dataDir: string;
  willRemoveRuntime: boolean;
  hasOtherApps: boolean;
}

function dirnameForPath(rawPath: string): string {
  const isWin =
    /^(?:[A-Za-z]:[/\\]|\\\\)/.test(rawPath) || rawPath.includes('\\');
  return isWin ? win32.dirname(rawPath) : posix.dirname(rawPath);
}

function basenameForPath(rawPath: string): string {
  const isWin =
    /^(?:[A-Za-z]:[/\\]|\\\\)/.test(rawPath) || rawPath.includes('\\');
  return isWin ? win32.basename(rawPath) : posix.basename(rawPath);
}

/** 计算一键独立脚本安装的待删文件/目录 (兼容新嵌套与旧平铺共存布局, 若已无其余同源工具则回收共享私有 runtime; 列举失败保守保留) */
export function computeStandaloneCleanupTargets(
  origin: StandaloneOrigin,
  listDir: (dir: string) => string[] | null,
  pathExists: (path: string) => boolean,
): StandaloneCleanupTargets {
  const isWin = isWinStylePath(origin.dataDir);
  const binDir = dirnameForPath(origin.binPath);
  const appsDir = dirnameForPath(origin.appDir);
  const rawSelf = basenameForPath(origin.appDir);
  const selfName = isWin ? rawSelf.toLowerCase() : rawSelf;
  const normApps = normalizeComparablePath(appsDir);
  const normData = normalizeComparablePath(origin.dataDir);
  let hasOtherApps = false;
  if (isWithinDir(appsDir, origin.dataDir)) {
    const entries = listDir(appsDir);
    if (entries === null) {
      // 列举失败时 fail-closed, 保守保留共享 runtime
      hasOtherApps = true;
    } else if (normApps === normData) {
      const ignored = new Set([selfName, 'runtime', 'bin', 'apps']);
      hasOtherApps = hasRemainingAppsInDir(entries, ignored, isWin);
      if (!hasOtherApps) {
        const hasAppsEntry = entries.some(
          (e) => (isWin ? e.toLowerCase() : e) === 'apps',
        );
        if (hasAppsEntry) {
          const nested = listDir(joinForPath(origin.dataDir, 'apps'));
          // 卸载旧平铺副本时, apps/ 内包括同名工具在内的任何存活安装均须保留共享 runtime
          hasOtherApps = hasRemainingAppsInDir(nested, new Set(), isWin);
        }
      }
    } else {
      hasOtherApps = hasRemainingAppsInDir(entries, new Set([selfName]), isWin);
      if (!hasOtherApps) {
        // 同步巡检 dataDir 根下是否存在并存的旧平铺布局工具 (含同名旧平铺副本, 兼容仅桩 appsDir 的单测)
        const rootEntries = listDir(origin.dataDir);
        const hasAppsDir =
          rootEntries !== null &&
          rootEntries.some((e) => (isWin ? e.toLowerCase() : e) === 'apps');
        const rootIgnored = hasAppsDir
          ? new Set(['apps', 'runtime', 'bin'])
          : new Set([selfName, 'apps', 'runtime', 'bin']);
        hasOtherApps = hasRemainingAppsInDir(rootEntries, rootIgnored, isWin);
      }
    }
  }
  const willRemoveRuntime =
    !hasOtherApps &&
    isWithinDir(origin.runtimeDir, origin.dataDir) &&
    normalizeComparablePath(origin.runtimeDir) !== normData &&
    pathExists(origin.runtimeDir);

  return {
    binPath: origin.binPath,
    binDir,
    appDir: origin.appDir,
    appsDir,
    runtimeDir: origin.runtimeDir,
    dataDir: origin.dataDir,
    willRemoveRuntime,
    hasOtherApps,
  };
}

/** 卸载后复查 PATH 中是否仍残留其他渠道安装的同名命令 (如同时装过 bun 与 Homebrew) */
export function findRemainingBinsInPath(input: {
  binName: string;
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  isFile?: (path: string) => boolean;
}): string[] {
  const platform = input.platform ?? process.platform;
  const env = input.env ?? process.env;
  const isFile = input.isFile ?? defaultIsExecutable;
  const dirs = parseAbsolutePathDirs(env, platform);
  const candidates =
    platform === 'win32'
      ? [
          `${input.binName}.cmd`,
          `${input.binName}.exe`,
          `${input.binName}.ps1`,
          input.binName,
        ]
      : [input.binName];
  const seen = new Set<string>();
  const found: string[] = [];

  for (const dir of dirs) {
    if (isLocalNodeModulesBinDir(dir)) continue;
    for (const name of candidates) {
      const full = joinForPath(dir, name);
      const key = platform === 'win32' ? full.toLowerCase() : full;
      if (seen.has(key)) continue;
      if (isFile(full)) {
        seen.add(key);
        found.push(full);
        break;
      }
    }
  }
  return found;
}

/** 安全执行卸载扩展钩子的 inspect / externalConfigNote, 异常时优雅降级防阻断卸载或污染 JSON */
export async function collectUninstallHookInfo(
  hooks: SelfUninstallRunOptions['hooks'],
  ctx: {
    keptFlags: readonly string[];
    keepConfig: boolean;
    configDir: string;
    locale: Locale;
  },
): Promise<{
  extraItems: UninstallHookPlanItem[];
  externalNote: string | null;
  warnings: string[];
}> {
  let extraItems: UninstallHookPlanItem[] = [];
  const warnings: string[] = [];
  if (hooks?.inspect !== undefined) {
    try {
      extraItems = await hooks.inspect({
        keptFlags: new Set(ctx.keptFlags),
        keepConfig: ctx.keepConfig,
        locale: ctx.locale,
      });
    } catch (error) {
      extraItems = [];
      const detail = error instanceof Error ? error.message : String(error);
      warnings.push(
        t(
          ctx.locale,
          `工具专属清理项探测失败 (${detail}), 继续卸载仍可能触发附加清理钩子`,
          `Failed to inspect tool-specific cleanup hooks (${detail}); continuing may still run cleanup hooks`,
        ),
      );
    }
  }
  let externalNote: string | null = null;
  try {
    externalNote =
      hooks?.externalConfigNote?.({
        configDir: ctx.configDir,
        locale: ctx.locale,
      }) ?? null;
  } catch {
    externalNote = null;
  }
  return { extraItems, externalNote, warnings };
}

/**
 * `runSelfUpdate` 上下文解析与 `--json` 结构化输出构建辅助 (使 `update.ts` 主体简洁受控)。
 */
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { type Locale, resolveCliLocale, t } from '@iyowei/cli-i18n';

import {
  type InstallOrigin,
  type PackageManager,
  safeRealpath,
} from './detect.ts';
import type { SpawnLike } from './executor.ts';
import type { FetchVersionResult } from './registry.ts';
import { isNewerVersion } from './semver.ts';
import {
  createSourceLinkOps,
  findShadowSourceLinksInPath,
  findSourceDevSymlinks,
  resolveDefaultPmForSource,
} from './source-cleanup.ts';
import { resolveOrigin } from './update-helpers.ts';

export interface PackageMetaShape {
  name: string;
  version: string;
  isPrivate: boolean;
  rawPackageRoot: string;
  packageRoot: string;
}

/** 从 CLI 入口模块 URL 向上定位包根目录并读取 package.json 元数据 */
export function readPackageMeta(
  entryMetaUrl: string,
  locale: Locale = 'zh',
): PackageMetaShape {
  const entryPath = fileURLToPath(entryMetaUrl);
  const rawPackageRoot = dirname(dirname(entryPath));
  const packageRoot = safeRealpath(rawPackageRoot);
  const pkgPath = join(packageRoot, 'package.json');
  const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
    name?: unknown;
    version?: unknown;
    private?: unknown;
  };
  if (typeof parsed.name !== 'string' || parsed.name === '') {
    throw new Error(
      t(
        locale,
        `无法从 ${pkgPath} 读取合法包名`,
        `Invalid package name in ${pkgPath}`,
      ),
    );
  }
  const version =
    typeof parsed.version === 'string' && parsed.version !== ''
      ? parsed.version
      : '0.0.0';
  return {
    name: parsed.name,
    version,
    isPrivate: parsed.private === true,
    rawPackageRoot,
    packageRoot,
  };
}

export function resolveUpdateLocale(
  options: {
    binName: string;
    toolName?: string;
    locale?: Locale;
    deps?: {
      platform?: NodeJS.Platform;
      homeDir?: string;
      env?: NodeJS.ProcessEnv;
    };
  },
  flag?: 'system' | 'en' | 'zh',
): Locale {
  if (flag === undefined && options.locale !== undefined) return options.locale;
  const deps = options.deps ?? {};
  return resolveCliLocale({
    toolName: options.toolName ?? options.binName,
    flag,
    platform: deps.platform,
    homedir: deps.homeDir,
    env: deps.env,
  }).locale;
}

export function loadPackageMetaOrThrow(
  options: { meta?: PackageMetaShape; entryMetaUrl?: string },
  locale: Locale,
): PackageMetaShape {
  if (options.meta !== undefined) return options.meta;
  if (options.entryMetaUrl !== undefined) {
    return readPackageMeta(options.entryMetaUrl, locale);
  }
  throw new Error(
    t(
      locale,
      '缺少 entryMetaUrl 或 meta, 无法定位当前包信息',
      'Missing entryMetaUrl or meta for package resolution',
    ),
  );
}

export interface TargetStateInput {
  meta: {
    name: string;
    version: string;
    isPrivate: boolean;
    rawPackageRoot: string;
    packageRoot: string;
  };
  binName: string;
  explicitPm: PackageManager | undefined;
  deps: {
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
    homeDir?: string;
    argvEntry?: string;
    pathExists?: (path: string) => boolean;
    isFile?: (path: string) => boolean;
    readText?: (path: string) => string | null;
    isSymlink?: (path: string) => boolean;
    readlink?: (path: string) => string | null;
    realpath?: (path: string) => string;
    unlink?: (path: string) => void;
    symlink?: (
      target: string,
      path: string,
      kind?: 'bin' | 'package-dir',
    ) => void;
    probeRoots?: () => ReturnType<
      typeof import('./executor.ts').probeGlobalRoots
    >;
    probeYarn?: () => string | null;
    spawnFn?: SpawnLike;
  };
}

export function resolveUpdateTargetState(input: TargetStateInput): {
  origin: InstallOrigin;
  devLinks: Array<{ path: string; kind: 'bin' | 'package-dir' }>;
  shadowLinks: string[];
  isSourceSymlink: boolean;
  globalPm: PackageManager | undefined;
  targetPm: PackageManager | undefined;
} {
  const { meta, binName, explicitPm, deps } = input;
  const origin = resolveOrigin(meta, deps);
  const platform = deps.platform ?? process.platform;
  const env = deps.env ?? process.env;
  const entryArg =
    deps.argvEntry ??
    (typeof env.CLIS_ENTRY_ARGV1 === 'string' && env.CLIS_ENTRY_ARGV1 !== ''
      ? env.CLIS_ENTRY_ARGV1
      : process.argv[1]);
  const linkOps = createSourceLinkOps(platform, deps);
  const globalRoots =
    deps.probeRoots !== undefined ? deps.probeRoots() : undefined;
  const devLinks =
    origin.kind === 'source'
      ? findSourceDevSymlinks({
          binName,
          meta,
          argvEntry: entryArg,
          platform,
          env,
          homeDir: deps.homeDir,
          globalRoots,
          ops: linkOps,
        })
      : [];
  const shadowLinks =
    origin.kind === 'global' || origin.kind === 'homebrew'
      ? findShadowSourceLinksInPath({
          binName,
          platform,
          env,
          ops: linkOps,
          pathExists: deps.pathExists ?? existsSync,
        })
      : [];
  const isSourceSymlink = origin.kind === 'source' && devLinks.length > 0;
  const globalPm: PackageManager | undefined =
    origin.kind === 'global' ? origin.pm : undefined;
  const detectedPm: PackageManager | undefined =
    globalPm ??
    (isSourceSymlink
      ? resolveDefaultPmForSource({
          devLinks,
          platform,
          env,
          homeDir: deps.homeDir,
          isFile: deps.isFile,
          probeYarn: deps.probeYarn,
          spawnFn: deps.spawnFn,
        })
      : undefined);
  return {
    origin,
    devLinks,
    shadowLinks,
    isSourceSymlink,
    globalPm,
    targetPm: explicitPm ?? detectedPm,
  };
}

export interface SelfUpdateJsonContext {
  checkOnly: boolean;
  packageName: string;
  currentVersion: string;
  origin: InstallOrigin;
  targetPm: PackageManager | undefined;
  isSourceSymlink: boolean;
  registry: string;
  latestRemote: FetchVersionResult | undefined;
  capturedOut: readonly string[];
  capturedErr: readonly string[];
}

export function formatSelfUpdateJsonResult(
  exitCode: number,
  ctx: SelfUpdateJsonContext,
): { channel: 'out' | 'err'; payload: string } {
  const latestVersion =
    ctx.latestRemote?.ok === true ? ctx.latestRemote.version : undefined;
  const updateAvailable =
    latestVersion !== undefined
      ? isNewerVersion(ctx.currentVersion, latestVersion)
      : undefined;
  const resolvedReg =
    ctx.latestRemote?.ok === true ? ctx.latestRemote.registry : ctx.registry;
  const messages = ctx.capturedOut.map((l) => l.trim()).filter((l) => l !== '');
  const errors = ctx.capturedErr.map((l) => l.trim()).filter((l) => l !== '');

  const homebrewMeta =
    ctx.origin.kind === 'homebrew'
      ? { homebrewFormula: ctx.origin.formulaRef }
      : {};

  if (exitCode !== 0) {
    return {
      channel: 'err',
      payload: JSON.stringify({
        ok: false,
        error: {
          code: 'UPDATE_FAILED',
          message: errors[0] ?? 'Self-update failed',
        },
        checkOnly: ctx.checkOnly,
        packageName: ctx.packageName,
        currentVersion: ctx.currentVersion,
        origin: ctx.origin.kind,
        ...homebrewMeta,
        packageManager: ctx.targetPm ?? null,
        registry: resolvedReg,
        messages,
        errors,
      }),
    };
  }

  return {
    channel: 'out',
    payload: JSON.stringify(
      {
        ok: true,
        checkOnly: ctx.checkOnly,
        packageName: ctx.packageName,
        currentVersion: ctx.currentVersion,
        ...(latestVersion !== undefined ? { latestVersion } : {}),
        ...(updateAvailable !== undefined ? { updateAvailable } : {}),
        origin: ctx.origin.kind,
        ...homebrewMeta,
        packageManager: ctx.targetPm ?? null,
        isSourceSymlink: ctx.isSourceSymlink,
        registry: resolvedReg,
        messages,
      },
      null,
      2,
    ),
  };
}

/**
 * `runSelfUpdate` 升级执行与远端结果分发流程 (中英双语)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

import { type UpdateOptions } from './args.ts';
import {
  type InstallOrigin,
  type PackageManager,
  isWithinDir,
} from './detect.ts';
import {
  type ExecuteUpgradeAsyncOptions,
  type ExecuteUpgradeResult,
  type SpawnAsyncLike,
  type UpgradePlanExecutor,
  executeUpgradePlanAsync,
} from './exec-async.ts';
import {
  type CommandSpec,
  type SpawnLike,
  buildUpgradePlan,
  probeYarnVersion,
} from './executor.ts';
import { type FetchLike } from './registry.ts';
import {
  type RemovedDevLink,
  type SourceDevLink,
  type SourceLinkOps,
  cleanupPostInstallDevLinks,
  createSourceLinkOps,
  partitionSourceDevLinks,
  resolveEnvHomeDir,
  resolvePmGlobalBinDirs,
  rollbackRemovedDevLinks,
  unlinkSourceDevLinks,
} from './source-cleanup.ts';
import { type UpdateSpinner } from './spinner.ts';
import {
  type ColorChannels,
  type UpdateUi,
  formatElapsedMs,
  paint,
} from './ui.ts';
import {
  type PackageMetaRef,
  type UpdateIORef,
  formatVersionLabel,
  sanitize,
  verifyPostUpgrade,
} from './update-helpers.ts';
import { emitUpgradeExecutionFailure } from './upgrade-errors.ts';

export interface UpgradeFlowDeps {
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  homeDir?: string;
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
  fetchFn?: FetchLike;
  probeYarn?: () => string | null;
  execPlan?: UpgradePlanExecutor;
  execPlanAsync?: (
    plan: CommandSpec,
    options?: ExecuteUpgradeAsyncOptions,
  ) => Promise<ExecuteUpgradeResult>;
  spawnFn?: SpawnLike;
  spawnAsync?: SpawnAsyncLike;
}

export interface PerformUpgradeContext {
  binName: string;
  meta: PackageMetaRef;
  origin: InstallOrigin;
  targetPm: PackageManager;
  targetSpec: string;
  devLinks?: readonly SourceDevLink[];
  opts: UpdateOptions;
  io: UpdateIORef;
  color: ColorChannels;
  ui: UpdateUi;
  spinner: UpdateSpinner;
  deps: UpgradeFlowDeps;
  locale: Locale;
}

function handlePostInstallSourceCleanup(input: {
  postInstall: readonly SourceDevLink[];
  preRemoved: readonly RemovedDevLink[];
  shouldUnlink: (path: string) => boolean;
  linkOps: SourceLinkOps;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): { postUnlinked: string[]; allCleaned: boolean } {
  const { postInstall, preRemoved, shouldUnlink, linkOps, io, ui, locale } =
    input;
  const postCleanup =
    postInstall.length > 0
      ? cleanupPostInstallDevLinks(postInstall, linkOps, shouldUnlink)
      : { unlinked: [], failed: [] };

  const unlinkedPaths = [
    ...preRemoved.map((r) => r.link.path),
    ...postCleanup.unlinked,
  ];
  if (unlinkedPaths.length > 0) {
    io.out(
      ui.success(
        t(
          locale,
          `已卸载源码软链 (${sanitize(unlinkedPaths.join(', '))})`,
          `Unlinked source symlink(s) (${sanitize(unlinkedPaths.join(', '))})`,
        ),
      ),
    );
  }
  for (const fail of postCleanup.failed) {
    io.err(
      ui.error(
        t(
          locale,
          `源码软链未能自动卸载 (${sanitize(fail.path)}: ${sanitize(fail.reason)}), 请手动移除以避免遮蔽全局版本`,
          `Could not remove source symlink (${sanitize(fail.path)}: ${sanitize(fail.reason)}); remove it manually to avoid shadowing`,
        ),
      ),
    );
  }
  return {
    postUnlinked: postCleanup.unlinked,
    allCleaned: postCleanup.failed.length === 0,
  };
}

function preparePreInstallDevLinks(input: {
  devLinks: readonly SourceDevLink[];
  targetPm: PackageManager;
  meta: PackageMetaRef;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  deps: UpgradeFlowDeps;
  linkOps: SourceLinkOps;
  stillPointsToRepo: (path: string) => boolean;
  displayCommand: string;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}):
  | { ok: true; preRemoved: RemovedDevLink[]; postInstall: SourceDevLink[] }
  | { ok: false } {
  const {
    devLinks,
    targetPm,
    platform,
    env,
    deps,
    linkOps,
    stillPointsToRepo,
    displayCommand,
    io,
    ui,
    locale,
  } = input;
  const homeDir = resolveEnvHomeDir(env, platform, deps.homeDir);
  const targetBinDirs = resolvePmGlobalBinDirs(
    targetPm,
    platform,
    env,
    homeDir,
  );
  const { preInstall, postInstall } = partitionSourceDevLinks(
    devLinks,
    targetBinDirs,
  );
  if (preInstall.length === 0) {
    return { ok: true, preRemoved: [], postInstall };
  }
  const unlinkedPre = unlinkSourceDevLinks(
    preInstall,
    linkOps,
    stillPointsToRepo,
  );
  if (!unlinkedPre.ok) {
    io.err(
      ui.error(
        t(
          locale,
          `卸载源码软链失败 (${sanitize(unlinkedPre.failedPath)}): ${sanitize(unlinkedPre.error.message)}`,
          `Failed to unlink source symlink (${sanitize(unlinkedPre.failedPath)}): ${sanitize(unlinkedPre.error.message)}`,
        ),
      ),
    );
    io.err(
      ui.errorHint(
        t(
          locale,
          `手动更新命令: ${displayCommand}`,
          `Run manually: ${displayCommand}`,
        ),
      ),
    );
    return { ok: false };
  }
  return { ok: true, preRemoved: unlinkedPre.removed, postInstall };
}

export async function performUpgrade(
  ctx: PerformUpgradeContext,
): Promise<number> {
  const {
    binName,
    meta,
    origin,
    targetPm,
    targetSpec,
    devLinks = [],
    opts,
    io,
    color,
    ui,
    spinner,
    deps,
    locale,
  } = ctx;
  const platform = deps.platform ?? process.platform;
  const env = deps.env ?? process.env;
  let yarnVersion: string | null = null;
  if (targetPm === 'yarn') {
    yarnVersion =
      deps.probeYarn !== undefined
        ? deps.probeYarn()
        : probeYarnVersion(platform, env, deps.spawnFn, deps.isFile);
  }

  const built = buildUpgradePlan({
    pm: targetPm,
    packageName: meta.name,
    targetSpec,
    explicitRegistry: opts.registry,
    platform,
    env,
    isFile: deps.isFile,
    yarnVersion,
    locale,
  });

  const manualHint = (cmd: string): string =>
    t(locale, `手动更新命令: ${cmd}`, `Run manually: ${cmd}`);

  if (!built.ok) {
    io.err(
      ui.error(
        t(
          locale,
          `无法自动更新: ${built.reason}`,
          `Cannot upgrade automatically: ${built.reason}`,
        ),
      ),
    );
    if (built.fallbackCommand !== undefined) {
      io.err(ui.errorHint(manualHint(built.fallbackCommand)));
    }
    return 1;
  }

  const linkOps = createSourceLinkOps(platform, deps);
  const resolvedPkgRoot = linkOps.realpath(meta.packageRoot);
  const stillPointsToRepo = (p: string): boolean => {
    const r = linkOps.realpath(p);
    return isWithinDir(r, resolvedPkgRoot) || isWithinDir(r, meta.packageRoot);
  };
  const pre = preparePreInstallDevLinks({
    devLinks,
    targetPm,
    meta,
    platform,
    env,
    deps,
    linkOps,
    stillPointsToRepo,
    displayCommand: built.plan.displayCommand,
    io,
    ui,
    locale,
  });
  if (!pre.ok) return 1;
  const { preRemoved, postInstall } = pre;

  const targetLabel = formatVersionLabel(sanitize(targetSpec));
  if (opts.verbose) {
    io.out(
      ui.kv(t(locale, '执行命令', 'Command'), built.plan.displayCommand, 'dim'),
    );
  } else {
    spinner.start(
      t(
        locale,
        `正在通过 ${targetPm} 升级至 ${targetLabel}`,
        `Upgrading to ${targetLabel} via ${targetPm}`,
      ),
    );
  }

  let result: ExecuteUpgradeResult;
  try {
    if (deps.execPlanAsync !== undefined) {
      result = await deps.execPlanAsync(built.plan, {
        env,
        verbose: opts.verbose,
        spawnAsync: deps.spawnAsync,
      });
    } else if (deps.execPlan !== undefined) {
      result = await deps.execPlan(built.plan, env, deps.spawnFn);
    } else {
      result = await executeUpgradePlanAsync(built.plan, {
        env,
        verbose: opts.verbose,
        spawnAsync: deps.spawnAsync,
      });
    }
  } catch (err) {
    result = {
      status: null,
      error: err instanceof Error ? err : new Error(String(err)),
    };
  } finally {
    spinner.stop();
  }

  if (
    result.error !== undefined ||
    (result.signal !== undefined && result.signal !== null) ||
    result.status !== 0
  ) {
    const rollbackFailures = rollbackRemovedDevLinks(preRemoved, linkOps);
    for (const rbFail of rollbackFailures) {
      io.err(
        ui.errorHint(
          t(
            locale,
            `警告: 预卸载的源码软链还原失败 (${sanitize(rbFail.path)}: ${sanitize(rbFail.reason)})`,
            `Warning: Failed to restore source symlink (${sanitize(rbFail.path)}: ${sanitize(rbFail.reason)})`,
          ),
        ),
      );
    }
    return emitUpgradeExecutionFailure({
      result,
      binName,
      targetPm,
      platform,
      displayCommand: built.plan.displayCommand,
      verbose: opts.verbose,
      io,
      ui,
      locale,
    });
  }

  const elapsed = formatElapsedMs(result.durationMs);
  const pkgLabel = paint(sanitize(meta.name), '1', color.stdout);
  const verLabel = paint(targetLabel, '1;36', color.stdout);
  io.out(
    ui.success(
      t(
        locale,
        `已通过 ${targetPm} 更新 ${pkgLabel} 至 ${verLabel}`,
        `Updated ${pkgLabel} to ${verLabel} via ${targetPm}`,
      ),
      elapsed !== '' ? `(${elapsed})` : undefined,
    ),
  );
  const cleanupOutcome =
    devLinks.length > 0
      ? handlePostInstallSourceCleanup({
          postInstall,
          preRemoved,
          shouldUnlink: stillPointsToRepo,
          linkOps,
          io,
          ui,
          locale,
        })
      : { postUnlinked: [], allCleaned: false };

  verifyPostUpgrade({
    binName,
    meta,
    origin,
    targetPm,
    targetSpec,
    platform,
    env,
    readText: deps.readText,
    pathExists: deps.pathExists,
    isFile: deps.isFile,
    realpath: linkOps.realpath,
    devLinksRemoved: devLinks.length > 0 && cleanupOutcome.allCleaned,
    postUnlinkedPaths: cleanupOutcome.postUnlinked,
    io,
    ui,
    locale,
  });
  return 0;
}

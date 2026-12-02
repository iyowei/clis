/**
 * `runSelfUpdate` 远端版本查询失败与版本比较分发逻辑 (中英双语)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

import { type UpdateOptions } from './args.ts';
import { type InstallOrigin, type PackageManager } from './detect.ts';
import { formatUpgradeDisplayCommand } from './executor.ts';
import {
  formatHomebrewUpgradeCommand,
  performHomebrewUpgrade,
} from './homebrew-flow.ts';
import { emitCheckUpgradeHint } from './non-global-flow.ts';
import { type FetchVersionResult } from './registry.ts';
import { compareSemver } from './semver.ts';
import { type SourceDevLink } from './source-cleanup.ts';
import { type UpdateSpinner } from './spinner.ts';
import { performStandaloneUpgrade } from './standalone-flow.ts';
import { type ColorChannels, type UpdateUi, paint } from './ui.ts';
import { type UpgradeFlowDeps, performUpgrade } from './update-flow.ts';
import {
  type PackageMetaRef,
  type UpdateIORef,
  formatVersionLabel,
  sanitize,
} from './update-helpers.ts';

export interface FetchFailureContext {
  binName: string;
  meta: PackageMetaRef;
  origin: InstallOrigin;
  targetPm: PackageManager | undefined;
  devLinks?: readonly SourceDevLink[];
  registry: string;
  remote: Extract<FetchVersionResult, { ok: false }>;
  opts: UpdateOptions;
  io: UpdateIORef;
  color: ColorChannels;
  ui: UpdateUi;
  spinner: UpdateSpinner;
  deps: UpgradeFlowDeps;
  locale: Locale;
}

async function tryForceOfflineUpgrade(
  ctx: FetchFailureContext,
): Promise<number | null> {
  const { meta, origin, targetPm, remote, opts, io, ui, locale } = ctx;
  if (!opts.force || opts.check || remote.code === 'not-found') return null;

  const warnFetch = (): void => {
    io.err(
      ui.error(
        t(
          locale,
          `警示: 远端版本查询失败 (${sanitize(remote.message)})`,
          `Warning: Version check failed (${sanitize(remote.message)})`,
        ),
      ),
    );
  };

  if (origin.kind === 'standalone' && opts.pm === undefined) {
    warnFetch();
    io.out(
      ui.body(
        t(
          locale,
          `强制重装模式 (--force): 跳过远端版本校验, 将直接从注册表安装 ${sanitize(meta.name)}@latest (独立脚本安装)`,
          `Force mode (--force): Skipping version check and installing ${sanitize(meta.name)}@latest (standalone)`,
        ),
      ),
    );
    return await performStandaloneUpgrade({
      ...ctx,
      origin,
      targetVersion: 'latest',
    });
  }

  if (origin.kind === 'homebrew' && opts.pm === undefined) {
    warnFetch();
    io.out(
      ui.body(
        t(
          locale,
          `强制重装模式 (--force): 跳过远端版本校验, 将直接通过 Homebrew 升级 ${sanitize(origin.formulaRef)}`,
          `Force mode (--force): Skipping version check and upgrading ${sanitize(origin.formulaRef)} via Homebrew`,
        ),
      ),
    );
    return await performHomebrewUpgrade({
      ...ctx,
      origin,
      targetVersion: 'latest',
      hasUpdate: true,
    });
  }

  if (targetPm !== undefined) {
    warnFetch();
    io.out(
      ui.body(
        t(
          locale,
          `强制重装模式 (--force): 跳过远端版本校验, 将直接通过 ${targetPm} 安装 ${sanitize(meta.name)}@latest`,
          `Force mode (--force): Skipping version check and installing ${sanitize(meta.name)}@latest via ${targetPm}`,
        ),
      ),
    );
    return await performUpgrade({ ...ctx, targetPm, targetSpec: 'latest' });
  }

  return null;
}

export async function handleFetchFailure(
  ctx: FetchFailureContext,
): Promise<number> {
  const offlineCode = await tryForceOfflineUpgrade(ctx);
  if (offlineCode !== null) return offlineCode;

  const { meta, origin, targetPm, registry, remote, opts, io, ui, locale } =
    ctx;

  if (remote.code === 'not-found') {
    const privSuffix = meta.isPrivate
      ? t(locale, ' (当前包标记为 private)', ' (package is marked private)')
      : '';
    io.err(
      ui.error(
        t(
          locale,
          `${sanitize(meta.name)} 尚未在 ${sanitize(registry)} 发布 (HTTP 404), 无法在线更新${privSuffix}`,
          `${sanitize(meta.name)} is not published on ${sanitize(registry)} (HTTP 404)${privSuffix}`,
        ),
      ),
    );
    io.err(
      ui.errorHint(
        t(
          locale,
          '若已发布到私有源, 请加 --registry <url> 后重试',
          'If published to a private registry, pass --registry <url>',
        ),
      ),
    );
    return 1;
  }

  io.err(
    ui.error(
      t(
        locale,
        `检查最新版本失败: ${sanitize(remote.message)}`,
        `Failed to check latest version: ${sanitize(remote.message)}`,
      ),
    ),
  );
  if (remote.code === 'auth') {
    io.err(
      ui.errorHint(
        t(
          locale,
          '请先完成源登录或在 ~/.npmrc / ~/.bunfig.toml 配置同源访问 token, 或加 --force 直接委托包管理器安装',
          'Sign in to your registry, configure a token in ~/.npmrc or ~/.bunfig.toml, or pass --force',
        ),
      ),
    );
  }

  let manualCmd: string | undefined;
  if (origin.kind === 'homebrew' && targetPm === undefined) {
    manualCmd = formatHomebrewUpgradeCommand(origin.formulaRef, false);
  } else if (targetPm !== undefined) {
    manualCmd = formatUpgradeDisplayCommand(
      targetPm,
      meta.name,
      'latest',
      opts.registry,
    );
  }
  if (manualCmd !== undefined) {
    io.err(
      ui.errorHint(
        t(
          locale,
          `可稍后重试或手动执行: ${manualCmd}`,
          `Retry later or run manually: ${manualCmd}`,
        ),
      ),
    );
  }
  return 1;
}

function handleVersionComparisonStop(input: {
  binName: string;
  metaVersion: string;
  remote: Extract<FetchVersionResult, { ok: true }>;
  cmp: -1 | 0 | 1 | null;
  force: boolean;
  isOriginTransition: boolean;
  io: UpdateIORef;
  color: ColorChannels;
  ui: UpdateUi;
  locale: Locale;
}): number | null {
  const {
    binName,
    metaVersion,
    remote,
    cmp,
    force,
    isOriginTransition,
    io,
    color,
    ui,
    locale,
  } = input;
  if (cmp === null && !force) {
    io.out(
      ui.body(
        t(
          locale,
          `版本比较: 当前版本 (${sanitize(metaVersion)}) 与远端版本 (${sanitize(remote.version)}, 源: ${sanitize(remote.registry)}) 无法按标准 SemVer 比较, 未自动覆盖。`,
          `Version check: Current (${sanitize(metaVersion)}) and remote (${sanitize(remote.version)}, ${sanitize(remote.registry)}) cannot be compared as standard SemVer; skipped.`,
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          `若确认需要安装远端版本, 请加 --force 重试 (例如: ${sanitize(binName)} update --force)`,
          `Pass --force to install anyway (e.g. ${sanitize(binName)} update --force)`,
        ),
      ),
    );
    return 0;
  }
  if (cmp === 1 && !force && isOriginTransition) {
    io.out(
      ui.body(
        t(
          locale,
          `本地版本 (${formatVersionLabel(sanitize(metaVersion))}) 高于远端已发布版本 (${formatVersionLabel(sanitize(remote.version))}, 源: ${sanitize(remote.registry)}), 已跳过降级切换。`,
          `Local version (${formatVersionLabel(sanitize(metaVersion))}) is ahead of published (${formatVersionLabel(sanitize(remote.version))}, ${sanitize(remote.registry)}); downgrade skipped.`,
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          `若确认降级切换至全局发布版, 请加 --force 重试 (例如: ${sanitize(binName)} update --force)`,
          `Pass --force to switch and downgrade anyway (e.g. ${sanitize(binName)} update --force)`,
        ),
      ),
    );
    return 0;
  }
  const hasUpdate = cmp === -1;
  const allowSameVersionTransition = cmp === 0 && isOriginTransition;
  if (!hasUpdate && !force && !allowSameVersionTransition) {
    io.out(
      ui.success(
        t(
          locale,
          `已是最新版本: ${paint(`v${sanitize(metaVersion)}`, '1', color.stdout)}`,
          `Already up to date: ${paint(`v${sanitize(metaVersion)}`, '1', color.stdout)}`,
        ),
        t(
          locale,
          `(远端最新 v${sanitize(remote.version)}, 源: ${sanitize(remote.registry)})`,
          `(latest v${sanitize(remote.version)} · ${sanitize(remote.registry)})`,
        ),
      ),
    );
    return 0;
  }
  return null;
}

export async function dispatchRemoteVersion(ctx: {
  binName: string;
  meta: PackageMetaRef;
  origin: InstallOrigin;
  targetPm: PackageManager | undefined;
  devLinks?: readonly SourceDevLink[];
  remote: Extract<FetchVersionResult, { ok: true }>;
  opts: UpdateOptions;
  io: UpdateIORef;
  color: ColorChannels;
  ui: UpdateUi;
  spinner: UpdateSpinner;
  deps: UpgradeFlowDeps;
  locale: Locale;
}): Promise<number> {
  const {
    binName,
    meta,
    origin,
    targetPm,
    devLinks,
    remote,
    opts,
    io,
    color,
    ui,
    spinner,
    deps,
    locale,
  } = ctx;
  const isSourceSymlink =
    origin.kind === 'source' && (devLinks?.length ?? 0) > 0;
  const isOriginTransition =
    isSourceSymlink ||
    (opts.pm !== undefined &&
      (origin.kind !== 'global' || origin.pm !== opts.pm));

  const cmp = compareSemver(meta.version, remote.version);
  const stopCode = handleVersionComparisonStop({
    binName,
    metaVersion: meta.version,
    remote,
    cmp,
    force: opts.force,
    isOriginTransition,
    io,
    color,
    ui,
    locale,
  });
  if (stopCode !== null) return stopCode;

  const hasUpdate = cmp === -1;
  const allowSameVersionTransition = cmp === 0 && isOriginTransition;

  if (hasUpdate) {
    io.out(ui.foundUpdate(meta.version, remote.version, remote.registry));
  } else if (allowSameVersionTransition) {
    const localLabel = paint(
      formatVersionLabel(sanitize(meta.version)),
      '1',
      color.stdout,
    );
    const remoteLabel = paint(
      formatVersionLabel(sanitize(remote.version)),
      '1;36',
      color.stdout,
    );
    io.out(
      ui.body(
        isSourceSymlink
          ? t(
              locale,
              `当前为源码软链态 (${localLabel}), 远端最新为 ${remoteLabel} ${paint(`(源: ${sanitize(remote.registry)})`, '2', color.stdout)}`,
              `Running from source symlink (${localLabel}); latest published is ${remoteLabel} ${paint(`(${sanitize(remote.registry)})`, '2', color.stdout)}`,
            )
          : t(
              locale,
              `跨安装器迁移: 将通过 ${targetPm} 安装 ${remoteLabel} ${paint(`(源: ${sanitize(remote.registry)})`, '2', color.stdout)}`,
              `Origin switch: Installing ${remoteLabel} via ${targetPm} ${paint(`(${sanitize(remote.registry)})`, '2', color.stdout)}`,
            ),
      ),
    );
  } else {
    io.out(
      ui.body(
        t(
          locale,
          `强制重装模式 (--force): 将重新安装 ${paint(formatVersionLabel(sanitize(remote.version)), '1;36', color.stdout)} ${paint(`(源: ${sanitize(remote.registry)})`, '2', color.stdout)}`,
          `Force mode (--force): Reinstalling ${paint(formatVersionLabel(sanitize(remote.version)), '1;36', color.stdout)} ${paint(`(${sanitize(remote.registry)})`, '2', color.stdout)}`,
        ),
      ),
    );
  }

  if (opts.check) {
    return emitCheckUpgradeHint({
      binName,
      metaName: meta.name,
      origin,
      targetPm,
      remoteVersion: remote.version,
      explicitRegistry: opts.registry,
      isSourceSymlink,
      isOriginTransition,
      needForce:
        (!hasUpdate && !allowSameVersionTransition && opts.force) ||
        (cmp === 1 && opts.force),
      io,
      ui,
      locale,
    });
  }

  if (origin.kind === 'standalone' && targetPm === undefined) {
    return await performStandaloneUpgrade({
      binName,
      meta,
      origin,
      targetVersion: remote.version,
      registry: remote.registry,
      opts,
      io,
      color,
      ui,
      spinner,
      deps,
      locale,
    });
  }

  if (origin.kind === 'homebrew' && targetPm === undefined) {
    return await performHomebrewUpgrade({
      binName,
      meta,
      origin,
      targetVersion: remote.version,
      hasUpdate,
      opts,
      io,
      color,
      ui,
      spinner,
      deps,
      locale,
    });
  }

  if (targetPm === undefined) {
    io.err(
      ui.error(
        isSourceSymlink
          ? t(
              locale,
              '未在 PATH 中检测到可用的全局包管理器 (bun / pnpm / npm / yarn v1 / volta), 已中止自动切换',
              'No supported global package manager found in PATH (bun / pnpm / npm / yarn v1 / volta)',
            )
          : t(
              locale,
              '未能自动确认安装本命令的包管理器, 为避免在 PATH 中装出重复版本已停止自动执行',
              'Could not auto-detect the package manager that installed this CLI; aborted to avoid duplicate copies in PATH',
            ),
      ),
    );
    io.err(
      ui.errorHint(
        t(
          locale,
          `请使用 --pm 显式指定你的包管理器后重试, 例如: ${sanitize(binName)} update --pm bun`,
          `Specify your package manager explicitly, e.g.: ${sanitize(binName)} update --pm bun`,
        ),
      ),
    );
    return 1;
  }

  return await performUpgrade({
    binName,
    meta,
    origin,
    targetPm,
    targetSpec: remote.version,
    devLinks,
    opts,
    io,
    color,
    ui,
    spinner,
    deps,
    locale,
  });
}

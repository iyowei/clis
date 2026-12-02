/**
 * 非全局受管安装来源 (`source` / `ephemeral` / `local-project`) 的安全指引分支 (中英双语)。
 */
import { existsSync } from 'node:fs';

import { type Locale, t } from '@iyowei/cli-i18n';

import { type InstallOrigin, type PackageManager } from './detect.ts';
import { formatUpgradeDisplayCommand } from './executor.ts';
import { formatHomebrewUpgradeCommand } from './homebrew-flow.ts';
import { type FetchVersionResult } from './registry.ts';
import { compareSemver } from './semver.ts';
import {
  type SourceLinkDeps,
  cleanupShadowSourceLinksInPath,
  createSourceLinkOps,
} from './source-cleanup.ts';
import { type UpdateSpinner } from './spinner.ts';
import { type UpdateUi, createUpdateUi, extractRegistryHost } from './ui.ts';
import {
  type PackageMetaRef,
  type UpdateIORef,
  describeOrigin,
  ephemeralHintCommand,
  localProjectHintCommand,
  sanitize,
  warnCrossPmOverride,
} from './update-helpers.ts';

export function emitUpdateOriginHeader(input: {
  meta: PackageMetaRef;
  origin: InstallOrigin;
  devLinks: ReadonlyArray<{ path: string }>;
  isSourceSymlink: boolean;
  isCheck?: boolean;
  globalPm: PackageManager | undefined;
  explicitPm: PackageManager | undefined;
  targetPm: PackageManager | undefined;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): void {
  const {
    meta,
    origin,
    devLinks,
    isSourceSymlink,
    isCheck = false,
    globalPm,
    explicitPm,
    targetPm,
    io,
    ui,
    locale,
  } = input;
  io.out(
    ui.kv(
      t(locale, '当前版本', 'Current'),
      `${meta.name}@${meta.version}`,
      'bold',
    ),
  );
  io.out(
    ui.kv(
      t(locale, '安装方式', 'Origin'),
      describeOrigin(origin, locale, isSourceSymlink),
    ),
  );
  if (isSourceSymlink) {
    io.out(
      ui.kv(
        t(locale, '源码软链', 'Source Links'),
        devLinks.map((l) => sanitize(l.path)).join(', '),
      ),
    );
  }
  if (explicitPm !== undefined && explicitPm !== globalPm) {
    io.out(
      ui.kv(
        t(locale, '目标安装器', 'Target PM'),
        t(
          locale,
          `${explicitPm} (经 --pm 手动指定)`,
          `${explicitPm} (via --pm)`,
        ),
        'cyan',
      ),
    );
    if (!isSourceSymlink) {
      warnCrossPmOverride(origin, explicitPm, io, ui, locale);
    }
  } else if (isSourceSymlink && targetPm !== undefined) {
    io.out(
      ui.kv(
        t(
          locale,
          isCheck ? '拟用安装器' : '目标安装器',
          isCheck ? 'Planned PM' : 'Target PM',
        ),
        t(
          locale,
          `${targetPm} (卸载源码软链后全局安装)`,
          `${targetPm} (unlink source link & install globally)`,
        ),
        'cyan',
      ),
    );
  }
}

export function emitCheckUpgradeHint(input: {
  binName: string;
  metaName: string;
  origin: InstallOrigin;
  targetPm: PackageManager | undefined;
  remoteVersion: string;
  explicitRegistry?: string;
  isSourceSymlink: boolean;
  isOriginTransition: boolean;
  needForce: boolean;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): number {
  const {
    binName,
    metaName,
    origin,
    targetPm,
    remoteVersion,
    explicitRegistry,
    isSourceSymlink,
    isOriginTransition,
    needForce,
    io,
    ui,
    locale,
  } = input;
  const forceSuffix = needForce ? ' --force' : '';
  if (origin.kind === 'standalone' && targetPm === undefined) {
    io.out(
      ui.hint(
        t(
          locale,
          `运行 ${sanitize(binName)} update${forceSuffix} 即可在线升级 (独立脚本安装)`,
          `Run '${sanitize(binName)} update${forceSuffix}' to upgrade (standalone install)`,
        ),
      ),
    );
    return 0;
  }
  if (origin.kind === 'homebrew' && targetPm === undefined) {
    const cmd = formatHomebrewUpgradeCommand(origin.formulaRef, needForce);
    io.out(
      ui.hint(
        t(
          locale,
          `运行 ${sanitize(binName)} update${forceSuffix} 即可${needForce ? '强制重装' : '升级'} (将执行: ${sanitize(cmd)})`,
          `Run '${sanitize(binName)} update${forceSuffix}' to ${needForce ? 'reinstall' : 'upgrade'} (${sanitize(cmd)})`,
        ),
      ),
    );
    return 0;
  }
  if (targetPm !== undefined) {
    const cmd = formatUpgradeDisplayCommand(
      targetPm,
      metaName,
      remoteVersion,
      explicitRegistry,
    );
    let hintMsg: string;
    if (isSourceSymlink) {
      hintMsg = t(
        locale,
        `运行 ${sanitize(binName)} update${forceSuffix} 将卸载源码软链并安装全局版 (${sanitize(cmd)})`,
        `Run '${sanitize(binName)} update${forceSuffix}' to unlink source symlink(s) and install globally (${sanitize(cmd)})`,
      );
    } else if (isOriginTransition) {
      hintMsg = t(
        locale,
        `运行命令即可安装全局版: ${sanitize(cmd)}`,
        `Run to install globally: ${sanitize(cmd)}`,
      );
    } else {
      hintMsg = t(
        locale,
        `运行 ${sanitize(binName)} update${forceSuffix} 即可${needForce ? '强制重装' : '升级'} (将执行: ${sanitize(cmd)})`,
        `Run '${sanitize(binName)} update${forceSuffix}' to ${needForce ? 'reinstall' : 'upgrade'} (${sanitize(cmd)})`,
      );
    }
    io.out(ui.hint(hintMsg));
    return 0;
  }
  io.out(
    ui.hint(
      t(
        locale,
        `未能自动识别安装器, 升级请运行: ${sanitize(binName)} update --pm <bun|npm|pnpm|yarn|volta>`,
        `Package manager could not be auto-detected; upgrade with: ${sanitize(binName)} update --pm <bun|npm|pnpm|yarn|volta>`,
      ),
    ),
  );
  return 0;
}

export async function handleNonGlobalOrigin(ctx: {
  meta: PackageMetaRef;
  origin: Extract<
    InstallOrigin,
    { kind: 'source' | 'ephemeral' | 'local-project' }
  >;
  hasExplicitRegistry: boolean;
  io: UpdateIORef;
  ui?: UpdateUi;
  spinner?: UpdateSpinner;
  fetchVersion: (registry: string) => Promise<FetchVersionResult>;
  registry: string;
  locale?: Locale;
}): Promise<number> {
  const locale = ctx.locale ?? 'zh';
  const { meta, origin, hasExplicitRegistry, io, fetchVersion, registry } = ctx;
  const ui = ctx.ui ?? createUpdateUi({ stdout: false, stderr: false }, locale);
  io.out(
    ui.kv(
      t(locale, '当前版本', 'Current'),
      `${meta.name}@${meta.version}`,
      'bold',
    ),
  );
  io.out(
    ui.kv(t(locale, '安装方式', 'Origin'), describeOrigin(origin, locale)),
  );

  if (meta.isPrivate !== true || hasExplicitRegistry) {
    ctx.spinner?.start(
      t(locale, '正在检查最新版本', 'Checking latest version'),
      extractRegistryHost(registry),
    );
    let remote: FetchVersionResult;
    try {
      remote = await fetchVersion(registry);
    } finally {
      ctx.spinner?.stop();
    }
    if (remote.ok) {
      const cmp = compareSemver(meta.version, remote.version);
      let status: string;
      if (cmp === -1) {
        status = t(
          locale,
          `发现新版本 ${remote.version} (源: ${remote.registry})`,
          `Update available: ${remote.version} (${remote.registry})`,
        );
      } else if (cmp === null) {
        status = t(
          locale,
          `远端版本为 ${remote.version} (无法按 SemVer 比较, 源: ${remote.registry})`,
          `Remote version ${remote.version} (non-standard SemVer, ${remote.registry})`,
        );
      } else {
        status = t(
          locale,
          `远端最新版为 ${remote.version} (源: ${remote.registry})`,
          `Latest is ${remote.version} (${remote.registry})`,
        );
      }
      io.out(
        ui.kv(
          t(locale, '版本检查', 'Latest'),
          status,
          cmp === -1 ? 'cyan' : 'plain',
        ),
      );
    } else if (remote.code !== 'not-found') {
      io.out(
        ui.kv(
          t(locale, '版本检查', 'Latest'),
          t(
            locale,
            `暂未获取远端版本 (${sanitize(remote.message)})`,
            `Could not check remote version (${sanitize(remote.message)})`,
          ),
          'dim',
        ),
      );
    }
  }

  const updateLabel = t(locale, '更新方式', 'How to Update');
  if (origin.kind === 'source') {
    io.out(
      ui.kv(
        updateLabel,
        t(
          locale,
          '当前运行在本地源码工作树, 不通过包管理器覆盖。',
          'Running from local source checkout; skipped global install.',
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          '请在仓库根目录运行: git pull && bun install && bun run build',
          'Update in repository root: git pull && bun install && bun run build',
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          '若要通过包管理器安装全局发布版, 可显式指定 --pm <bun|npm|pnpm|yarn|volta>',
          'To install a global published copy instead, pass --pm <bun|npm|pnpm|yarn|volta>',
        ),
      ),
    );
    return 0;
  }

  if (origin.kind === 'ephemeral') {
    io.out(
      ui.kv(
        updateLabel,
        t(
          locale,
          `当前经 ${origin.runner} 临时运行, 无需原地升级。`,
          `Executed temporarily via ${origin.runner}; no in-place upgrade needed.`,
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          `下次获取最新版请运行: ${sanitize(ephemeralHintCommand(origin.runner, meta.name))}`,
          `Run the latest release anytime with: ${sanitize(ephemeralHintCommand(origin.runner, meta.name))}`,
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          '若希望改为全局安装, 可运行带 --pm <bun|npm|pnpm|yarn|volta> 的 update 或直接全局安装',
          'To install globally, pass --pm <bun|npm|pnpm|yarn|volta>',
        ),
      ),
    );
    return 0;
  }

  io.out(
    ui.kv(
      updateLabel,
      t(
        locale,
        `当前作为项目本地依赖运行 (${sanitize(origin.projectDir)}), 为避免静默改写项目锁文件, 不自动覆盖。`,
        `Running as a project dependency (${sanitize(origin.projectDir)}); skipped to avoid mutating lockfiles.`,
      ),
    ),
  );
  io.out(
    ui.hint(
      t(
        locale,
        `请在项目目录执行: ${sanitize(localProjectHintCommand(origin.suggestedPm, meta.name))}`,
        `Upgrade inside the project directory: ${sanitize(localProjectHintCommand(origin.suggestedPm, meta.name))}`,
      ),
    ),
  );
  return 0;
}

/** 处理全局态 PATH 中的遗留源码软链: `--check` 只读提示, 真实升级自动清理 */
export function handleShadowSourceLinks(ctx: {
  binName: string;
  shadowLinks: readonly string[];
  checkOnly: boolean;
  deps: SourceLinkDeps & {
    platform?: NodeJS.Platform;
    pathExists?: (path: string) => boolean;
  };
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): void {
  const { binName, shadowLinks, checkOnly, deps, io, ui, locale } = ctx;
  if (shadowLinks.length === 0) return;
  if (checkOnly) {
    io.out(
      ui.warn(
        t(
          locale,
          `提示: PATH 中仍检测到源码软链 (${sanitize(shadowLinks.join(', '))}), 运行 ${sanitize(binName)} update 将自动清理。`,
          `Note: Source symlink(s) still present in PATH (${sanitize(shadowLinks.join(', '))}); run '${sanitize(binName)} update' to clean up automatically.`,
        ),
      ),
    );
    return;
  }
  const shadowPlatform = deps.platform ?? process.platform;
  const cleaned = cleanupShadowSourceLinksInPath({
    shadowLinks,
    platform: shadowPlatform,
    ops: createSourceLinkOps(shadowPlatform, deps),
    pathExists: deps.pathExists ?? existsSync,
  });
  if (cleaned.unlinked.length > 0) {
    io.out(
      ui.success(
        t(
          locale,
          `已自动清理遗留源码软链 (${sanitize(cleaned.unlinked.join(', '))})`,
          `Cleaned up leftover source symlink(s) (${sanitize(cleaned.unlinked.join(', '))})`,
        ),
      ),
    );
  }
  for (const fail of cleaned.failed) {
    io.out(
      ui.warn(
        t(
          locale,
          `提示: 遗留源码软链未能自动移除 (${sanitize(fail.path)}: ${sanitize(fail.reason)}), 请手动移除以避免路径干扰。`,
          `Note: Could not remove leftover source symlink (${sanitize(fail.path)}: ${sanitize(fail.reason)}); remove manually if needed.`,
        ),
      ),
    );
  }
}

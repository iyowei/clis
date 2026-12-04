/**
 * 自卸载计划装配、终端预览渲染与结构化序列化辅助 (供 `uninstall.ts` 编排层调用)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

import { type InstallOrigin, type PackageManager } from './detect.ts';
import { type CommandSpec } from './executor.ts';
import { BAR_BLOCK, type ColorChannels, type UpdateUi, paint } from './ui.ts';
import { type UninstallOptions } from './uninstall-args.ts';
import { type UninstallFsOps } from './uninstall-exec.ts';
import {
  type StandaloneCleanupTargets,
  buildHomebrewUninstallPlan,
  buildPmUninstallPlan,
  computeStandaloneCleanupTargets,
  formatPmUninstallCommand,
} from './uninstall-plan.ts';
import { sanitize, translateOriginReason } from './update-helpers.ts';
import type { PackageMeta, UpdateIO } from './update.ts';

export type PackageUninstallStep =
  | {
      kind: 'homebrew';
      label: 'Homebrew';
      formulaRef: string;
      plan: CommandSpec;
    }
  | {
      kind: 'global';
      label: PackageManager;
      pm: PackageManager;
      plan: CommandSpec;
    }
  | { kind: 'standalone'; label: string; targets: StandaloneCleanupTargets };

export interface UninstallPlanItemView {
  id: string;
  label: string;
  paths?: readonly string[];
  requiresElevation?: boolean;
}

export function renderUninstallHeader(
  binName: string,
  dryRun: boolean,
  color: ColorChannels,
  locale: Locale,
): string {
  const badge = `${BAR_BLOCK} ${sanitize(binName).toUpperCase()} `;
  const title = dryRun
    ? t(locale, '卸载 (预览)', 'Uninstall (Dry Run)')
    : t(locale, '卸载', 'Uninstall');
  return `${paint(badge, '1;7', color.stdout)}  ${paint(title, '1', color.stdout)}`;
}

export function describeUnsupportedOrigin(
  origin: InstallOrigin,
  meta: PackageMeta,
  devLinks: ReadonlyArray<{ path: string }>,
  locale: Locale,
): { code: string; message: string; hint?: string } {
  if (origin.kind === 'source') {
    const devHint =
      devLinks.length > 0
        ? t(
            locale,
            `检测到源码开发软链: ${devLinks.map((d) => sanitize(d.path)).join(', ')}; 如仅想解除链接请手动移除软链或运行 unlink`,
            `Detected source dev links: ${devLinks.map((d) => sanitize(d.path)).join(', ')}; remove them manually if you only want to unlink`,
          )
        : t(
            locale,
            '如需卸载其他已安装的全局副本, 请通过对应包管理器卸载或显式传入 --pm',
            'To remove another globally installed copy, use its package manager or pass --pm',
          );
    return {
      code: 'UNSUPPORTED_ORIGIN',
      message: t(
        locale,
        '当前正从源码仓库直接运行, 为防止误删代码仓, 拒绝执行自卸载',
        'Running directly from a source checkout; refusing to self-uninstall',
      ),
      hint: devHint,
    };
  }
  if (origin.kind === 'ephemeral') {
    return {
      code: 'UNSUPPORTED_ORIGIN',
      message: t(
        locale,
        `当前经临时执行器 (${origin.runner}) 运行, 本机未持久化安装, 无需卸载`,
        `Running via ephemeral runner (${origin.runner}); nothing is persistently installed`,
      ),
    };
  }
  if (origin.kind === 'local-project') {
    const cmd =
      origin.suggestedPm === 'npm'
        ? `npm uninstall ${meta.name}`
        : `${origin.suggestedPm} remove ${meta.name}`;
    return {
      code: 'UNSUPPORTED_ORIGIN',
      message: t(
        locale,
        `当前为项目本地依赖 (${sanitize(origin.projectDir)}), 不执行全局自卸载`,
        `Installed as a local project dependency (${sanitize(origin.projectDir)}); refusing global uninstall`,
      ),
      hint: t(
        locale,
        `请在项目目录执行: ${cmd}`,
        `Remove inside the project with: ${cmd}`,
      ),
    };
  }
  return {
    code: 'UNKNOWN_ORIGIN',
    message: t(
      locale,
      `无法自动识别 ${meta.name} 的安装方式 (${sanitize(origin.reason)})`,
      `Could not determine how ${meta.name} was installed (${sanitize(translateOriginReason(origin.reason))})`,
    ),
    hint: t(
      locale,
      `若为全局安装, 请显式传入 --pm <bun|npm|pnpm|yarn|volta> 或手动执行: ${formatPmUninstallCommand('bun', meta.name)}`,
      `Pass --pm <bun|npm|pnpm|yarn|volta> or remove manually, e.g. ${formatPmUninstallCommand('bun', meta.name)}`,
    ),
  };
}

export function buildPackageUninstallStep(ctx: {
  origin: InstallOrigin;
  meta: PackageMeta;
  explicitPm: PackageManager | undefined;
  fsOps: UninstallFsOps;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  isFile?: (path: string) => boolean;
  probeYarn?: () => string | null;
  locale: Locale;
}):
  | { ok: true; step: PackageUninstallStep }
  | { ok: false; code: string; message: string; hint?: string } {
  const {
    origin,
    meta,
    explicitPm,
    fsOps,
    platform,
    env,
    isFile,
    probeYarn,
    locale,
  } = ctx;

  const targetPm =
    explicitPm ?? (origin.kind === 'global' ? origin.pm : undefined);
  if (targetPm !== undefined) {
    const yarnVersion =
      targetPm === 'yarn' && probeYarn !== undefined ? probeYarn() : undefined;
    const outcome = buildPmUninstallPlan({
      pm: targetPm,
      packageName: meta.name,
      platform,
      env,
      isFile,
      yarnVersion,
      locale,
    });
    if (!outcome.ok) {
      return {
        ok: false,
        code: 'UNINSTALL_PLAN_FAILED',
        message: outcome.reason,
        hint: outcome.fallbackCommand,
      };
    }
    return {
      ok: true,
      step: {
        kind: 'global',
        label: targetPm,
        pm: targetPm,
        plan: outcome.plan,
      },
    };
  }

  if (origin.kind === 'homebrew') {
    const outcome = buildHomebrewUninstallPlan({
      origin,
      platform,
      env,
      isFile,
      locale,
    });
    if (!outcome.ok) {
      return {
        ok: false,
        code: 'UNINSTALL_PLAN_FAILED',
        message: outcome.reason,
        hint: outcome.fallbackCommand,
      };
    }
    return {
      ok: true,
      step: {
        kind: 'homebrew',
        label: 'Homebrew',
        formulaRef: origin.formulaRef,
        plan: outcome.plan,
      },
    };
  }

  if (origin.kind === 'standalone') {
    return {
      ok: true,
      step: {
        kind: 'standalone',
        label: t(locale, '一键脚本安装', 'One-click script install'),
        targets: computeStandaloneCleanupTargets(
          origin,
          fsOps.listDir,
          fsOps.pathExists,
        ),
      },
    };
  }

  return {
    ok: false,
    code: 'UNSUPPORTED_ORIGIN',
    message: t(locale, '不支持的安装来源', 'Unsupported installation origin'),
  };
}

function formatOriginLabel(step: PackageUninstallStep, locale: Locale): string {
  if (step.kind === 'homebrew') return `Homebrew (${step.formulaRef})`;
  if (step.kind === 'global') {
    return t(locale, `${step.pm} 全局安装`, `${step.pm} global install`);
  }
  return t(locale, '一键脚本安装', 'One-click script install');
}

export function emitUninstallPlanSummary(ctx: {
  binName: string;
  meta: PackageMeta;
  step: PackageUninstallStep;
  extraItems: readonly UninstallPlanItemView[];
  configDir: string;
  configExists: boolean;
  opts: UninstallOptions;
  externalNote: string | null;
  io: UpdateIO;
  ui: UpdateUi;
  color: ColorChannels;
  locale: Locale;
}): void {
  const {
    binName,
    meta,
    step,
    extraItems,
    configDir,
    configExists,
    opts,
    externalNote,
    io,
    ui,
    color,
    locale,
  } = ctx;
  io.out(renderUninstallHeader(binName, opts.dryRun, color, locale));
  io.out(
    ui.kv(
      t(locale, '当前版本', 'Version'),
      `${meta.name}@${meta.version}`,
      'bold',
    ),
  );
  io.out(
    ui.kv(t(locale, '安装方式', 'Origin'), formatOriginLabel(step, locale)),
  );
  io.out('');
  io.out(
    ui.body(
      paint(
        t(locale, '将清理以下内容:', 'Items to remove:'),
        '1',
        color.stdout,
      ),
    ),
  );

  for (const item of extraItems) {
    const sudoTag =
      item.requiresElevation === true
        ? paint(t(locale, ' (需 sudo)', ' (requires sudo)'), '33', color.stdout)
        : '';
    io.out(`  - ${sanitize(item.label)}${sudoTag}`);
    for (const p of item.paths ?? []) {
      io.out(ui.hint(`      ${sanitize(p)}`));
    }
  }

  if (step.kind === 'standalone') {
    io.out(
      `  - ${t(locale, 'CLI 本体与入口', 'CLI package & shim')}: ${sanitize(step.targets.binPath)}`,
    );
    io.out(ui.hint(`      ${sanitize(step.targets.appDir)}`));
    if (step.targets.willRemoveRuntime) {
      io.out(
        `  - ${t(locale, '闲置私有 Bun 运行时', 'Unused private Bun runtime')}: ${sanitize(step.targets.runtimeDir)}`,
      );
    }
  } else {
    io.out(
      `  - ${t(locale, 'CLI 本体', 'CLI package')}: ${paint(sanitize(step.plan.displayCommand), '36', color.stdout)}`,
    );
  }

  if (opts.keepConfig) {
    io.out(
      ui.hint(
        `  · ${t(locale, `保留配置目录 (--keep-config): ${sanitize(configDir)}`, `Keeping config dir (--keep-config): ${sanitize(configDir)}`)}`,
      ),
    );
  } else if (configExists) {
    io.out(
      `  - ${t(locale, '工具配置目录', 'Tool config directory')}: ${sanitize(configDir)}`,
    );
  } else {
    io.out(
      ui.hint(
        `  · ${t(locale, `配置目录不存在, 跳过: ${sanitize(configDir)}`, `Config directory absent, skipping: ${sanitize(configDir)}`)}`,
      ),
    );
  }

  if (externalNote !== null) {
    io.out(ui.warn(`  ! ${sanitize(externalNote)}`));
  }
}

export function serializePackageAction(
  step: PackageUninstallStep,
): Record<string, unknown> {
  if (step.kind === 'standalone') {
    return {
      kind: 'standalone',
      binPath: step.targets.binPath,
      appDir: step.targets.appDir,
      runtimeDir: step.targets.runtimeDir,
      willRemoveRuntime: step.targets.willRemoveRuntime,
    };
  }
  return {
    kind: step.kind,
    ...(step.kind === 'homebrew'
      ? { formulaRef: step.formulaRef }
      : { pm: step.pm }),
    command: step.plan.displayCommand,
  };
}

export function emitDryRunUninstallResult(ctx: {
  binName: string;
  meta: PackageMeta;
  originKind: string;
  step: PackageUninstallStep;
  extraItems: readonly UninstallPlanItemView[];
  configDir: string;
  configExists: boolean;
  keepConfig: boolean;
  keptFlags: readonly string[];
  hasDeclaredKeepFlags: boolean;
  externalNote: string | null;
  warnings?: readonly string[];
  jsonMode: boolean;
  rawIo: UpdateIO;
  ui: UpdateUi;
  color: ColorChannels;
  locale: Locale;
}): number {
  const {
    binName,
    meta,
    originKind,
    step,
    extraItems,
    configDir,
    configExists,
    keepConfig,
    keptFlags,
    hasDeclaredKeepFlags,
    externalNote,
    warnings,
    jsonMode,
    rawIo,
    ui,
    color,
    locale,
  } = ctx;
  if (jsonMode) {
    rawIo.out(
      JSON.stringify(
        {
          ok: true,
          dryRun: true,
          packageName: meta.name,
          version: meta.version,
          binName,
          origin: originKind,
          keepConfig,
          ...(hasDeclaredKeepFlags ? { keptFlags } : {}),
          packageAction: serializePackageAction(step),
          extraItems,
          configDir,
          willRemoveConfig: !keepConfig && configExists,
          ...(externalNote !== null
            ? { externalConfigNote: externalNote }
            : {}),
          ...(warnings !== undefined && warnings.length > 0
            ? { warnings }
            : {}),
        },
        null,
        2,
      ),
    );
    return 0;
  }
  emitUninstallPlanSummary({
    binName,
    meta,
    step,
    extraItems,
    configDir,
    configExists,
    opts: {
      yes: false,
      dryRun: true,
      keepConfig,
      keptFlags: [...keptFlags],
      verbose: false,
      json: false,
      help: false,
    },
    externalNote,
    io: rawIo,
    ui,
    color,
    locale,
  });
  for (const w of warnings ?? []) rawIo.out(ui.warn(w));
  rawIo.out('');
  rawIo.out(
    ui.hint(
      t(
        locale,
        '预览模式 (--dry-run): 未执行任何更改。确认无误后去掉 --dry-run 即可卸载。',
        'Dry run (--dry-run): no changes were made. Re-run without --dry-run to uninstall.',
      ),
    ),
  );
  return 0;
}

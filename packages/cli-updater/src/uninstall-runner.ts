/**
 * 自卸载实际执行阶段 (由 `uninstall.ts` 确认闸门放行后调用):
 * 依次执行工具专属钩子 (如卸载守护) → 卸除 CLI 本体 → 清理 XDG 配置目录 → 复查 PATH 残影。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

import { type InstallOrigin } from './detect.ts';
import { createUpdateSpinner } from './spinner.ts';
import {
  type ColorChannels,
  type UpdateUi,
  formatElapsedMs,
  stderrSupportsSpinner,
  stripAnsi,
} from './ui.ts';
import { type UninstallOptions } from './uninstall-args.ts';
import {
  type UninstallFsOps,
  executeStandaloneUninstall,
  executeUninstallCommand,
  removeToolConfigDir,
} from './uninstall-exec.ts';
import { findRemainingBinsInPath } from './uninstall-plan.ts';
import {
  type PackageUninstallStep,
  serializePackageAction,
} from './uninstall-view.ts';
import type { SelfUninstallRunOptions } from './uninstall.ts';
import { sanitize } from './update-helpers.ts';
import type { PackageMeta, UpdateIO } from './update.ts';

function formatErrJson(code: string, message: string): string {
  return JSON.stringify({
    ok: false,
    error: { code, message: stripAnsi(message).trim() },
  });
}

export async function executeUninstallSteps(ctx: {
  options: SelfUninstallRunOptions;
  opts: UninstallOptions;
  meta: PackageMeta;
  origin: InstallOrigin;
  step: PackageUninstallStep;
  toolName: string;
  configDir: string;
  hasDeclaredKeepFlags: boolean;
  jsonMode: boolean;
  locale: Locale;
  color: ColorChannels;
  ui: UpdateUi;
  rawIo: UpdateIO;
  fsOps: UninstallFsOps;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  deps: NonNullable<SelfUninstallRunOptions['deps']>;
}): Promise<number> {
  const {
    options,
    opts,
    meta,
    origin,
    step,
    toolName,
    configDir,
    hasDeclaredKeepFlags,
    jsonMode,
    locale,
    color,
    ui,
    rawIo,
    fsOps,
    platform,
    env,
    deps,
  } = ctx;
  const emitJsonErr = (code: string, message: string): number => {
    rawIo.err(formatErrJson(code, message));
    return 1;
  };
  const warnings: string[] = [];
  let removedExtra: string[] = [];

  if (options.hooks?.cleanup !== undefined) {
    try {
      const hookRes = await options.hooks.cleanup({
        keptFlags: new Set(opts.keptFlags),
        keepConfig: opts.keepConfig,
        json: jsonMode,
        locale,
      });
      removedExtra = hookRes.removed;
      if (hookRes.warnings !== undefined) warnings.push(...hookRes.warnings);
      if (!jsonMode) {
        for (const item of removedExtra) rawIo.out(ui.success(sanitize(item)));
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (jsonMode) return emitJsonErr('UNINSTALL_HOOK_FAILED', msg);
      rawIo.err(ui.error(msg));
      return 1;
    }
  }

  const ioForExec: UpdateIO = jsonMode
    ? { out: () => {}, err: () => {} }
    : rawIo;
  const spinner =
    deps.spinner ??
    createUpdateSpinner({
      enabled:
        !jsonMode &&
        !opts.verbose &&
        options.io === undefined &&
        stderrSupportsSpinner(env),
      color: color.stderr,
    });

  let removedPackagePaths: string[] = [];
  if (step.kind === 'standalone') {
    try {
      const res = executeStandaloneUninstall(
        origin as Extract<InstallOrigin, { kind: 'standalone' }>,
        fsOps,
        locale,
      );
      removedPackagePaths = res.removedPaths;
      warnings.push(...res.warnings);
      if (!jsonMode) {
        rawIo.out(
          ui.success(
            t(
              locale,
              `已清理一键脚本安装的 ${meta.name}`,
              `Removed standalone install of ${meta.name}`,
            ),
          ),
        );
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      if (jsonMode) return emitJsonErr('UNINSTALL_FAILED', msg);
      rawIo.err(ui.error(msg));
      return 1;
    }
  } else {
    const execRes = await executeUninstallCommand({
      label: step.label,
      plan: step.plan,
      verbose: opts.verbose && !jsonMode,
      io: ioForExec,
      color,
      ui,
      spinner,
      locale,
      deps,
    });
    if (!execRes.ok) {
      if (jsonMode) return emitJsonErr('UNINSTALL_FAILED', execRes.message);
      return 1;
    }
    if (!jsonMode) {
      rawIo.out(
        ui.success(
          t(
            locale,
            `已通过 ${step.label} 卸载 ${meta.name}`,
            `Uninstalled ${meta.name} via ${step.label}`,
          ),
          `(${formatElapsedMs(execRes.durationMs)})`,
        ),
      );
    }
  }

  let removedConfigDir: string | null = null;
  if (!opts.keepConfig) {
    const cfgRes = removeToolConfigDir({
      configDir,
      toolName,
      homeDir: deps.homeDir,
      fsOps,
    });
    if (cfgRes.removed) {
      removedConfigDir = configDir;
      if (!jsonMode) {
        rawIo.out(
          ui.success(
            t(
              locale,
              `已清理配置目录: ${sanitize(configDir)}`,
              `Removed config directory: ${sanitize(configDir)}`,
            ),
          ),
        );
      }
    }
  }

  const remainingBinsInPath = findRemainingBinsInPath({
    binName: options.binName,
    platform,
    env,
    isFile: deps.isFile,
  });
  if (remainingBinsInPath.length > 0) {
    warnings.push(
      t(
        locale,
        `检测到 PATH 中仍有其他渠道安装的 ${options.binName}: ${remainingBinsInPath.join(', ')}`,
        `Another ${options.binName} binary remains in PATH: ${remainingBinsInPath.join(', ')}`,
      ),
    );
  }

  if (jsonMode) {
    rawIo.out(
      JSON.stringify(
        {
          ok: true,
          uninstalled: true,
          packageName: meta.name,
          version: meta.version,
          binName: options.binName,
          origin: origin.kind,
          packageAction: serializePackageAction(step),
          removedPackagePaths,
          removedExtra,
          removedConfigDir,
          keptConfig: opts.keepConfig,
          ...(hasDeclaredKeepFlags ? { keptFlags: opts.keptFlags } : {}),
          remainingBinsInPath,
          warnings,
        },
        null,
        2,
      ),
    );
    return 0;
  }

  for (const w of warnings) rawIo.out(ui.warn(`! ${sanitize(w)}`));
  return 0;
}

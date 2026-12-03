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

function buildPartialCleanupNote(
  locale: Locale,
  removedExtra: readonly string[],
): string {
  if (removedExtra.length === 0) return '';
  return t(
    locale,
    ` (注意: 以下扩展项已先期清理: ${removedExtra.join(', ')})`,
    ` (Note: pre-cleanup already removed: ${removedExtra.join(', ')})`,
  );
}

function failUninstallAfterHooks(params: {
  message: string;
  removedExtra: readonly string[];
  locale: Locale;
  jsonMode: boolean;
  rawIo: UpdateIO;
  ui: UpdateUi;
  printError: boolean;
}): number {
  const { message, removedExtra, locale, jsonMode, rawIo, ui, printError } =
    params;
  const extraNote = buildPartialCleanupNote(locale, removedExtra);
  if (jsonMode) {
    rawIo.err(formatErrJson('UNINSTALL_FAILED', `${message}${extraNote}`));
    return 1;
  }
  if (printError) rawIo.err(ui.error(message));
  if (extraNote !== '') rawIo.err(ui.warn(sanitize(extraNote.trim())));
  return 1;
}

async function runCleanupHookPhase(params: {
  hooks: SelfUninstallRunOptions['hooks'];
  keptFlags: readonly string[];
  keepConfig: boolean;
  jsonMode: boolean;
  locale: Locale;
  rawIo: UpdateIO;
  ui: UpdateUi;
  warnings: string[];
}): Promise<{ ok: true; removedExtra: string[] } | { ok: false }> {
  const {
    hooks,
    keptFlags,
    keepConfig,
    jsonMode,
    locale,
    rawIo,
    ui,
    warnings,
  } = params;
  if (hooks?.cleanup === undefined) return { ok: true, removedExtra: [] };
  try {
    const hookRes = await hooks.cleanup({
      keptFlags: new Set(keptFlags),
      keepConfig,
      json: jsonMode,
      locale,
    });
    if (hookRes.warnings !== undefined) warnings.push(...hookRes.warnings);
    if (!jsonMode) {
      for (const item of hookRes.removed) rawIo.out(ui.success(sanitize(item)));
    }
    return { ok: true, removedExtra: hookRes.removed };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    if (jsonMode) rawIo.err(formatErrJson('UNINSTALL_HOOK_FAILED', msg));
    else rawIo.err(ui.error(msg));
    return { ok: false };
  }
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
  const warnings: string[] = [];
  const hookPhase = await runCleanupHookPhase({
    hooks: options.hooks,
    keptFlags: opts.keptFlags,
    keepConfig: opts.keepConfig,
    jsonMode,
    locale,
    rawIo,
    ui,
    warnings,
  });
  if (!hookPhase.ok) return 1;
  const { removedExtra } = hookPhase;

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
      return failUninstallAfterHooks({
        message: msg,
        removedExtra,
        locale,
        jsonMode,
        rawIo,
        ui,
        printError: true,
      });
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
      return failUninstallAfterHooks({
        message: execRes.message,
        removedExtra,
        locale,
        jsonMode,
        rawIo,
        ui,
        printError: false,
      });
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

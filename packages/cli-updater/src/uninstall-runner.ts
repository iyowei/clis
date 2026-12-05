/**
 * 自卸载实际执行阶段 (由 `uninstall.ts` 确认闸门放行后调用):
 * 依次执行工具专属钩子 (如卸载守护) → 卸除 CLI 本体 → 清理 XDG 配置目录 → 复查 PATH 残影。
 */
import { realpathSync } from 'node:fs';

import { type Locale, resolveSafeHomeDir, t } from '@iyowei/cli-i18n';

import { type InstallOrigin } from './detect.ts';
import { createUpdateSpinner } from './spinner.ts';
import { stripWinExtendedPrefix } from './standalone-safety.ts';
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
  if (params.hooks?.cleanup === undefined)
    return { ok: true, removedExtra: [] };
  try {
    const hookRes = await params.hooks.cleanup({
      keptFlags: new Set(params.keptFlags),
      keepConfig: params.keepConfig,
      json: params.jsonMode,
      locale: params.locale,
    });
    if (hookRes.warnings !== undefined) {
      params.warnings.push(...hookRes.warnings);
    }
    if (!params.jsonMode) {
      for (const item of hookRes.removed) {
        params.rawIo.out(params.ui.success(sanitize(item)));
      }
    }
    return { ok: true, removedExtra: hookRes.removed };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    if (params.jsonMode)
      params.rawIo.err(formatErrJson('UNINSTALL_HOOK_FAILED', msg));
    else params.rawIo.err(params.ui.error(msg));
    return { ok: false };
  }
}

function runStandaloneRemovalPhase(ctx: {
  origin: Extract<InstallOrigin, { kind: 'standalone' }>;
  meta: PackageMeta;
  fsOps: UninstallFsOps;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  homeDir?: string;
  scheduleDelayedCleanup?: NonNullable<
    SelfUninstallRunOptions['deps']
  >['scheduleDelayedCleanup'];
  jsonMode: boolean;
  locale: Locale;
  rawIo: UpdateIO;
  ui: UpdateUi;
  removedExtra: readonly string[];
  warnings: string[];
}):
  | { ok: true; removedPackagePaths: string[]; scheduledRemovalPaths: string[] }
  | { ok: false } {
  try {
    const res = executeStandaloneUninstall(ctx.origin, ctx.fsOps, ctx.locale, {
      platform: ctx.platform,
      env: ctx.env,
      homeDir: ctx.homeDir,
      scheduleDelayedCleanup: ctx.scheduleDelayedCleanup,
    });
    ctx.warnings.push(...res.warnings);
    if (res.coreFailed) {
      failUninstallAfterHooks({
        message:
          res.failureMessage ??
          t(
            ctx.locale,
            `未能完整清理一键脚本安装的 ${ctx.meta.name}`,
            `Failed to remove standalone install of ${ctx.meta.name}`,
          ),
        removedExtra: ctx.removedExtra,
        locale: ctx.locale,
        jsonMode: ctx.jsonMode,
        rawIo: ctx.rawIo,
        ui: ctx.ui,
        printError: true,
      });
      return { ok: false };
    }
    if (!ctx.jsonMode) {
      ctx.rawIo.out(
        ctx.ui.success(
          t(
            ctx.locale,
            `已清理一键脚本安装的 ${ctx.meta.name}`,
            `Removed standalone install of ${ctx.meta.name}`,
          ),
        ),
      );
      for (const deferred of res.scheduledPaths) {
        ctx.rawIo.out(
          ctx.ui.body(
            t(
              ctx.locale,
              `已安排退出后自动清理: ${sanitize(deferred)}`,
              `Scheduled automatic removal on exit: ${sanitize(deferred)}`,
            ),
          ),
        );
      }
    }
    return {
      ok: true,
      removedPackagePaths: res.removedPaths,
      scheduledRemovalPaths: res.scheduledPaths,
    };
  } catch (err) {
    failUninstallAfterHooks({
      message: err instanceof Error ? err.message : String(err),
      removedExtra: ctx.removedExtra,
      locale: ctx.locale,
      jsonMode: ctx.jsonMode,
      rawIo: ctx.rawIo,
      ui: ctx.ui,
      printError: true,
    });
    return { ok: false };
  }
}

function tryRemoveToolConfigDir(ctx: {
  configDir: string;
  toolName: string;
  homeDir?: string;
  platform: NodeJS.Platform;
  fsOps: UninstallFsOps;
  jsonMode: boolean;
  locale: Locale;
  rawIo: { out: (line: string) => void; err: (line: string) => void };
  ui: UpdateUi;
  warnings: string[];
}): string | null {
  try {
    const cfgRes = removeToolConfigDir({
      configDir: ctx.configDir,
      toolName: ctx.toolName,
      homeDir: ctx.homeDir,
      platform: ctx.platform,
      fsOps: ctx.fsOps,
    });
    if (!cfgRes.removed) return null;
    if (!ctx.jsonMode) {
      ctx.rawIo.out(
        ctx.ui.success(
          t(
            ctx.locale,
            `已清理配置目录: ${sanitize(ctx.configDir)}`,
            `Removed config directory: ${sanitize(ctx.configDir)}`,
          ),
        ),
      );
    }
    return ctx.configDir;
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    ctx.warnings.push(
      t(
        ctx.locale,
        `配置目录清理失败 (${sanitize(ctx.configDir)}): ${sanitize(detail)}, 请稍后手动删除`,
        `Failed to remove config directory (${sanitize(ctx.configDir)}): ${sanitize(detail)}; remove it manually`,
      ),
    );
    return null;
  }
}

function filterRemainingBins(
  bins: readonly string[],
  scheduledRemovalPaths: readonly string[],
  platform: NodeJS.Platform,
): string[] {
  const norm = (p: string): string => {
    const slashed = p.replaceAll('\\', '/').replace(/\/+$/, '');
    return platform === 'win32' ? slashed.toLowerCase() : slashed;
  };
  const canon = (p: string): string => {
    try {
      return norm(
        stripWinExtendedPrefix((realpathSync.native ?? realpathSync)(p)),
      );
    } catch {
      return norm(stripWinExtendedPrefix(p));
    }
  };
  const scheduledSet = new Set<string>();
  for (const p of scheduledRemovalPaths) {
    scheduledSet.add(norm(p));
    scheduledSet.add(canon(p));
  }
  return bins.filter(
    (found) =>
      !scheduledSet.has(norm(found)) && !scheduledSet.has(canon(found)),
  );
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
  initialWarnings?: readonly string[];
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
    initialWarnings,
  } = ctx;
  const warnings: string[] = [...(initialWarnings ?? [])];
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
  let scheduledRemovalPaths: string[] = [];
  if (step.kind === 'standalone') {
    const standaloneRes = runStandaloneRemovalPhase({
      origin: origin as Extract<InstallOrigin, { kind: 'standalone' }>,
      meta,
      fsOps,
      platform,
      env,
      homeDir: deps.homeDir,
      scheduleDelayedCleanup: deps.scheduleDelayedCleanup,
      jsonMode,
      locale,
      rawIo,
      ui,
      removedExtra,
      warnings,
    });
    if (!standaloneRes.ok) return 1;
    removedPackagePaths = standaloneRes.removedPackagePaths;
    scheduledRemovalPaths = standaloneRes.scheduledRemovalPaths;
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

  const resolvedHomeDir =
    resolveSafeHomeDir({ homedir: deps.homeDir, env, platform }) || undefined;
  const removedConfigDir = opts.keepConfig
    ? null
    : tryRemoveToolConfigDir({
        configDir,
        toolName,
        homeDir: resolvedHomeDir,
        platform,
        fsOps,
        jsonMode,
        locale,
        rawIo,
        ui,
        warnings,
      });

  const remainingBinsInPath = filterRemainingBins(
    findRemainingBinsInPath({
      binName: options.binName,
      platform,
      env,
      isFile: deps.isFile,
    }),
    scheduledRemovalPaths,
    platform,
  );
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
          ...(scheduledRemovalPaths.length > 0
            ? { scheduledRemovalPaths }
            : {}),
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

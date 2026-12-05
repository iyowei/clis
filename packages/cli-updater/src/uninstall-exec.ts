/**
 * 自卸载副作用执行原语: 交互确认、包管理器 / Homebrew 隔离命令执行、
 * 一键脚本目录与私有 runtime 回收、XDG 配置目录安全清理。
 */
import { existsSync, lstatSync, readdirSync, rmSync, rmdirSync } from 'node:fs';

import { type Locale, t } from '@iyowei/cli-i18n';
import { promptConfirmOnce } from '@iyowei/cli-tty';

import { type StandaloneOrigin, isWithinDir } from './detect.ts';
import {
  type ExecuteUpgradeAsyncOptions,
  type ExecuteUpgradeResult,
  type SpawnAsyncLike,
  type UpgradePlanExecutor,
  executeUpgradePlanAsync,
} from './exec-async.ts';
import { type CommandSpec, type SpawnLike } from './executor.ts';
import { type UpdateSpinner } from './spinner.ts';
import { assertSafeStandaloneCleanupOrigin } from './standalone-marker.ts';
import {
  assertPathsNoSymlinkAncestors,
  isRealPathHomeOrDirectChild,
  normalizeComparablePath,
} from './standalone-safety.ts';
import {
  type ColorChannels,
  type UpdateUi,
  formatElapsedMs,
  paint,
  sanitizeMultilineTail,
} from './ui.ts';
import { resolveUninstallHomeGuard } from './uninstall-home-guard.ts';
import {
  computeStandaloneCleanupTargets,
  isSafeRemovableConfigDir,
} from './uninstall-plan.ts';
import {
  type DelayedRuntimeCleanupScheduler,
  isRunningWindowsBatchShim,
  isSafeScheduledRuntimeDir,
  scheduleWindowsDelayedRuntimeCleanup,
} from './uninstall-win32-cleanup.ts';
import { type UpdateIORef, sanitize } from './update-helpers.ts';

export { isSafeScheduledRuntimeDir };

/** 交互确认返回值 */
export type ConfirmResult = 'yes' | 'no' | 'cancelled';

/** 卸载文件系统操作接口 (可注入以支持零副作用单测) */
export interface UninstallFsOps {
  pathExists: (path: string) => boolean;
  listDir: (dir: string) => string[] | null;
  rmFile: (path: string) => void;
  rmDirRecursive: (path: string) => void;
  rmEmptyDir: (path: string) => void;
  isSymlink?: (path: string) => boolean;
}

export function createDefaultUninstallFsOps(overrides?: {
  pathExists?: (path: string) => boolean;
  listDir?: (dir: string) => string[] | null;
  rmFile?: (path: string) => void;
  rmDirRecursive?: (path: string) => void;
  rmEmptyDir?: (path: string) => void;
  isSymlink?: (path: string) => boolean;
}): UninstallFsOps {
  return {
    pathExists: overrides?.pathExists ?? existsSync,
    isSymlink:
      overrides?.isSymlink ??
      ((path) => {
        try {
          return lstatSync(path).isSymbolicLink();
        } catch (err) {
          const code = (err as NodeJS.ErrnoException).code;
          if (code === 'ENOENT' || code === 'ENOTDIR') return false;
          throw err;
        }
      }),
    listDir:
      overrides?.listDir ??
      ((dir) => {
        try {
          return readdirSync(dir);
        } catch {
          return null;
        }
      }),
    rmFile:
      overrides?.rmFile ??
      ((path) => {
        rmSync(path, { force: true });
      }),
    rmDirRecursive:
      overrides?.rmDirRecursive ??
      ((path) => {
        rmSync(path, { recursive: true, force: true });
      }),
    rmEmptyDir:
      overrides?.rmEmptyDir ??
      ((path) => {
        try {
          rmdirSync(path);
        } catch {
          // 目录非空或无权限时静默跳过
        }
      }),
  };
}

/** 终端交互确认 (`[y/N]`, 默认拒绝; Ctrl+C 或 EOF 平滑返回 cancelled) */
export function defaultPromptUninstallConfirm(
  question: string,
): Promise<ConfirmResult> {
  return promptConfirmOnce(question);
}

const RETRYABLE_FS_CODES = new Set(['EBUSY', 'EPERM', 'EACCES', 'ENOTEMPTY']);

function extractErrnoCode(err: unknown): string {
  return typeof err === 'object' && err !== null && 'code' in err
    ? String((err as { code?: unknown }).code)
    : '';
}

/** 执行一键独立脚本安装的清理 (删除命令入口、应用目录, 末项时安全回收私有 runtime) */
export function executeStandaloneUninstall(
  origin: StandaloneOrigin,
  fsOps: UninstallFsOps,
  locale: Locale,
  runtimeCtx?: {
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
    homeDir?: string;
    pid?: number;
    scheduleDelayedCleanup?: DelayedRuntimeCleanupScheduler;
  },
): {
  removedPaths: string[];
  scheduledPaths: string[];
  warnings: string[];
  coreFailed: boolean;
  failureMessage?: string;
} {
  const hostPlatform = runtimeCtx?.platform ?? process.platform;
  const hostEnv = runtimeCtx?.env ?? process.env;
  const homeGuard = resolveUninstallHomeGuard({
    homeDir: runtimeCtx?.homeDir,
    env: hostEnv,
    platform: hostPlatform,
  });
  assertSafeStandaloneCleanupOrigin(
    origin,
    fsOps.isSymlink,
    hostPlatform,
    homeGuard,
  );
  const targets = computeStandaloneCleanupTargets(
    origin,
    fsOps.listDir,
    fsOps.pathExists,
  );
  const removedPaths: string[] = [];
  const scheduledPaths: string[] = [];
  const warnings: string[] = [];
  const coreFailures: string[] = [];
  let appDirFailed = false;
  let binPathFailed = false;
  const deferBinPath =
    hostPlatform === 'win32' &&
    fsOps.pathExists(targets.binPath) &&
    isRunningWindowsBatchShim(targets.binPath, hostEnv);

  // 先删 appDir 再删 binPath: 若 appDir 删除失败, 保留命令入口便于用户重试, 绝不删 runtimeDir 或拉起后台删 .cmd
  if (
    isWithinDir(targets.appDir, targets.dataDir) &&
    normalizeComparablePath(targets.appDir) !==
      normalizeComparablePath(targets.dataDir) &&
    fsOps.pathExists(targets.appDir)
  ) {
    try {
      fsOps.rmDirRecursive(targets.appDir);
      removedPaths.push(targets.appDir);
    } catch (err) {
      const code = extractErrnoCode(err);
      if (RETRYABLE_FS_CODES.has(code)) {
        appDirFailed = true;
        coreFailures.push(
          t(
            locale,
            `应用目录正被其他进程占用或无权删除 (${code}): ${targets.appDir}`,
            `App directory could not be removed (${code}): ${targets.appDir}`,
          ),
        );
      } else {
        throw err;
      }
    }
  }

  if (!appDirFailed && !deferBinPath && fsOps.pathExists(targets.binPath)) {
    try {
      fsOps.rmFile(targets.binPath);
      removedPaths.push(targets.binPath);
      if (
        isWithinDir(targets.binDir, targets.dataDir) &&
        normalizeComparablePath(targets.binDir) !==
          normalizeComparablePath(targets.dataDir)
      ) {
        fsOps.rmEmptyDir(targets.binDir);
      }
    } catch (err) {
      const code = extractErrnoCode(err);
      if (RETRYABLE_FS_CODES.has(code)) {
        binPathFailed = true;
        coreFailures.push(
          t(
            locale,
            `命令入口正被其他进程占用或无权删除 (${code}): ${targets.binPath}`,
            `Command shim could not be removed (${code}): ${targets.binPath}`,
          ),
        );
      } else {
        throw err;
      }
    }
  }

  const coreOk = !appDirFailed && !binPathFailed;
  let deferRuntimeDir = false;
  if (coreOk && !targets.hasOtherApps) {
    fsOps.rmEmptyDir(targets.appsDir);
  }
  if (coreOk && targets.willRemoveRuntime) {
    try {
      fsOps.rmDirRecursive(targets.runtimeDir);
      removedPaths.push(targets.runtimeDir);
      if (!deferBinPath) fsOps.rmEmptyDir(targets.dataDir);
    } catch {
      if (hostPlatform === 'win32') {
        deferRuntimeDir = true;
      } else {
        warnings.push(
          t(
            locale,
            `私有运行时正被当前进程占用, 退出后可手动删除: ${targets.runtimeDir}`,
            `Private runtime is busy during self-exit; remove manually if desired: ${targets.runtimeDir}`,
          ),
        );
      }
    }
  } else if (coreOk && !targets.hasOtherApps && !deferBinPath) {
    fsOps.rmEmptyDir(targets.dataDir);
  }

  if (coreOk && (deferBinPath || deferRuntimeDir)) {
    const useDefaultScheduler =
      runtimeCtx?.scheduleDelayedCleanup === undefined;
    const runtimeAllowed =
      deferRuntimeDir &&
      (!useDefaultScheduler ||
        isSafeScheduledRuntimeDir(targets.runtimeDir, targets.dataDir));
    const scheduler =
      runtimeCtx?.scheduleDelayedCleanup ??
      scheduleWindowsDelayedRuntimeCleanup;
    const scheduled =
      deferBinPath || runtimeAllowed
        ? scheduler({
            ...(deferBinPath
              ? { binPath: targets.binPath, binDir: targets.binDir }
              : {}),
            ...(runtimeAllowed ? { runtimeDir: targets.runtimeDir } : {}),
            dataDir: targets.dataDir,
            pid: runtimeCtx?.pid ?? process.pid,
            env: hostEnv,
            pathExists: fsOps.pathExists,
          })
        : false;
    if (scheduled) {
      if (deferBinPath) scheduledPaths.push(targets.binPath);
      if (runtimeAllowed) scheduledPaths.push(targets.runtimeDir);
    } else {
      if (deferBinPath) {
        try {
          fsOps.rmFile(targets.binPath);
          removedPaths.push(targets.binPath);
        } catch {
          warnings.push(
            t(
              locale,
              `命令入口正被当前终端占用, 退出后可手动删除: ${targets.binPath}`,
              `Command shim is busy during self-exit; remove manually if desired: ${targets.binPath}`,
            ),
          );
        }
      }
    }
    if (deferRuntimeDir && (!scheduled || !runtimeAllowed)) {
      warnings.push(
        t(
          locale,
          `私有运行时正被当前进程占用, 退出后可手动删除: ${targets.runtimeDir}`,
          `Private runtime is busy during self-exit; remove manually if desired: ${targets.runtimeDir}`,
        ),
      );
    }
  }

  return {
    removedPaths,
    scheduledPaths,
    warnings,
    coreFailed: coreFailures.length > 0,
    ...(coreFailures.length > 0
      ? { failureMessage: coreFailures.join('; ') }
      : {}),
  };
}

/** 安全删除工具标准配置目录 (拒绝根目录、空路径、家目录本体、非法 HOME/USERPROFILE 及 macOS `/tmp`↔`/private/tmp` 等同 inode 别名) */
export function removeToolConfigDir(input: {
  configDir: string;
  toolName: string;
  homeDir?: string;
  env?: Record<string, string | undefined>;
  platform?: NodeJS.Platform;
  fsOps: UninstallFsOps;
}): { removed: boolean } {
  const hostPlatform = input.platform ?? process.platform;
  const homeGuard = resolveUninstallHomeGuard({
    homeDir: input.homeDir,
    env: input.env,
    platform: hostPlatform,
  });
  if (homeGuard.invalidExplicitHome) return { removed: false };
  if (!isSafeRemovableConfigDir(input.configDir, input.toolName)) {
    return { removed: false };
  }
  for (const h of homeGuard.homeDirs) {
    if (!isSafeRemovableConfigDir(input.configDir, input.toolName, h)) {
      return { removed: false };
    }
  }
  if (!input.fsOps.pathExists(input.configDir)) return { removed: false };
  assertPathsNoSymlinkAncestors(
    [input.configDir],
    input.fsOps.isSymlink,
    hostPlatform,
  );
  for (const h of homeGuard.homeDirs) {
    if (isRealPathHomeOrDirectChild(input.configDir, h, hostPlatform)) {
      return { removed: false };
    }
  }
  input.fsOps.rmDirRecursive(input.configDir);
  return { removed: true };
}

/** 隔离执行包管理器 / Homebrew 卸载命令 (复用 cli-updater 异步捕获与 TTY Spinner) */
export async function executeUninstallCommand(ctx: {
  label: string;
  plan: CommandSpec;
  verbose: boolean;
  io: UpdateIORef;
  color: ColorChannels;
  ui: UpdateUi;
  spinner: UpdateSpinner;
  locale: Locale;
  deps: {
    env?: NodeJS.ProcessEnv;
    execPlan?: UpgradePlanExecutor;
    execPlanAsync?: (
      plan: CommandSpec,
      options?: ExecuteUpgradeAsyncOptions,
    ) => Promise<ExecuteUpgradeResult>;
    spawnFn?: SpawnLike;
    spawnAsync?: SpawnAsyncLike;
  };
}): Promise<{ ok: true; durationMs: number } | { ok: false; message: string }> {
  const { label, plan, verbose, io, color, ui, spinner, locale, deps } = ctx;
  const startedAt = Date.now();
  let result: ExecuteUpgradeResult;

  const asyncRunner = deps.execPlanAsync ?? executeUpgradePlanAsync;
  try {
    if (deps.execPlan !== undefined) {
      const syncRes = await deps.execPlan(plan);
      result = {
        status: syncRes.status,
        signal: syncRes.signal,
        error: syncRes.error,
        capturedOutput: syncRes.capturedOutput ?? '',
        truncated: syncRes.truncated ?? false,
        durationMs: syncRes.durationMs ?? Math.max(0, Date.now() - startedAt),
      };
    } else if (verbose) {
      io.out(
        ui.body(
          t(
            locale,
            `正在执行: ${paint(sanitize(plan.displayCommand), '36', color.stdout)}`,
            `Running: ${paint(sanitize(plan.displayCommand), '36', color.stdout)}`,
          ),
        ),
      );
      result = await asyncRunner(plan, {
        env: deps.env,
        verbose: true,
        spawnAsync: deps.spawnAsync,
      });
    } else {
      spinner.start(
        t(locale, `正在通过 ${label} 卸载`, `Uninstalling via ${label}`),
      );
      result = await asyncRunner(plan, {
        env: deps.env,
        spawnAsync: deps.spawnAsync,
      });
    }
  } catch (err) {
    const error = err instanceof Error ? err : new Error(String(err));
    result = { status: null, error };
  } finally {
    spinner.stop();
  }

  const elapsedMs = result.durationMs ?? Math.max(0, Date.now() - startedAt);
  if (
    result.error === undefined &&
    result.signal == null &&
    result.status === 0
  ) {
    return { ok: true, durationMs: elapsedMs };
  }

  let reason: string;
  if (result.error !== undefined) {
    reason = sanitize(result.error.message);
  } else if (result.signal != null) {
    reason = t(
      locale,
      `卸载进程被信号中止 (${result.signal})`,
      `Uninstall terminated by signal (${result.signal})`,
    );
  } else {
    reason = t(
      locale,
      `${label} 卸载失败 (退出码 ${result.status ?? 'unknown'}, 用时 ${formatElapsedMs(elapsedMs)})`,
      `${label} uninstall failed (exit code ${result.status ?? 'unknown'}, elapsed ${formatElapsedMs(elapsedMs)})`,
    );
  }

  io.err(ui.error(reason));
  const captured = result.capturedOutput ?? '';
  if (captured.trim() !== '') {
    const tail = sanitizeMultilineTail(captured);
    if (tail.lines.length > 0) {
      io.err(ui.errorHint(t(locale, '最近输出摘要:', 'Recent output tail:')));
      for (const line of tail.lines) {
        io.err(ui.errorLogLine(line));
      }
    }
  }
  io.err(
    ui.errorHint(
      t(
        locale,
        `可手动执行: ${sanitize(plan.displayCommand)}`,
        `Try manually: ${sanitize(plan.displayCommand)}`,
      ),
    ),
  );
  return { ok: false, message: reason };
}

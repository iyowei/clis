/**
 * Homebrew 安装 (`homebrew` origin) 自更新执行流程 (中英双语):
 * 优先解析 `<prefix>/bin/brew` (回退 PATH 中的 `brew`) → 隔离空目录执行
 * `brew upgrade <formulaRef>` (或强制重装 `brew reinstall <formulaRef>`) →
 * 读 `<prefix>/opt/<formula>/libexec/package.json` 校验版本是否实际推进 (识别 Tap 未同步 / HOMEBREW_NO_AUTO_UPDATE)。
 */
import { readFileSync } from 'node:fs';

import { type Locale, t } from '@iyowei/cli-i18n';

import { type UpdateOptions } from './args.ts';
import {
  type HomebrewOrigin,
  isWithinDir,
  joinForPath,
  safeRealpath,
} from './detect.ts';
import {
  type ExecuteUpgradeResult,
  executeUpgradePlanAsync,
} from './exec-async.ts';
import {
  defaultIsExecutable,
  isLocalNodeModulesBinDir,
  parseAbsolutePathDirs,
  resolveExecutableInPath,
} from './exec-core.ts';
import { type CommandSpec, type UpgradePlanOutcome } from './executor.ts';
import { isSafeHomebrewPrefix } from './homebrew-origin.ts';
import { compareSemver } from './semver.ts';
import { type UpdateSpinner } from './spinner.ts';
import {
  type ColorChannels,
  type UpdateUi,
  formatElapsedMs,
  paint,
  sanitizeMultilineTail,
} from './ui.ts';
import { type UpgradeFlowDeps } from './update-flow.ts';
import {
  type PackageMetaRef,
  type UpdateIORef,
  formatVersionLabel,
  sanitize,
} from './update-helpers.ts';

const SAFE_FORMULA_REF_RE =
  /^(?:[a-z0-9][a-z0-9._-]{0,63}\/[a-z0-9][a-z0-9._-]{0,63}\/)?[a-z0-9][a-z0-9@._+-]{0,127}$/i;

export interface PerformHomebrewUpgradeContext {
  binName: string;
  meta: PackageMetaRef;
  origin: HomebrewOrigin;
  targetVersion: string;
  hasUpdate: boolean;
  opts: UpdateOptions;
  io: UpdateIORef;
  color: ColorChannels;
  ui: UpdateUi;
  spinner: UpdateSpinner;
  deps: UpgradeFlowDeps;
  locale: Locale;
}

function defaultReadText(path: string): string | null {
  try {
    return readFileSync(path, 'utf8');
  } catch {
    return null;
  }
}

/** 构造面向人类展示与复制的 Homebrew 升级命令 */
export function formatHomebrewUpgradeCommand(
  formulaRef: string,
  reinstall = false,
): string {
  return reinstall
    ? `brew reinstall ${formulaRef}`
    : `brew upgrade ${formulaRef}`;
}

/** 构造 Homebrew 升级计划 (零 shell 拼接, 优先 <prefix>/bin/brew) */
export function buildHomebrewUpgradePlan(input: {
  origin: HomebrewOrigin;
  reinstall: boolean;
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
  const displayCommand = formatHomebrewUpgradeCommand(
    formulaRef,
    input.reinstall,
  );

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
        '当前环境未找到 brew 可执行文件, 无法自动执行 Homebrew 更新',
        'brew executable was not found in PATH or Homebrew prefix',
      ),
      fallbackCommand: displayCommand,
    };
  }

  const plan: CommandSpec = {
    command: brewCommand,
    args: [input.reinstall ? 'reinstall' : 'upgrade', formulaRef],
    displayCommand,
  };
  return { ok: true, plan };
}

/** 通过 Homebrew 稳定的 opt/<formula> 软链读取升级后实际生效的 package.json 版本 */
export function readHomebrewOptPackageVersion(
  origin: HomebrewOrigin,
  packageName: string,
  readText: (path: string) => string | null = defaultReadText,
): string | null {
  const candidates = [
    joinForPath(
      origin.prefix,
      'opt',
      origin.formula,
      'libexec',
      'package.json',
    ),
    joinForPath(
      origin.prefix,
      'opt',
      origin.formula,
      'libexec',
      'lib',
      'node_modules',
      packageName,
      'package.json',
    ),
  ];
  for (const pkgPath of candidates) {
    const raw = readText(pkgPath);
    if (raw === null) continue;
    try {
      const parsed = JSON.parse(raw) as { version?: unknown };
      if (typeof parsed.version === 'string' && parsed.version.trim() !== '') {
        return parsed.version.trim();
      }
    } catch {
      // 忽略损坏的 package.json, 继续尝试备选路径
    }
  }
  return null;
}

function emitHomebrewFailure(input: {
  result: ExecuteUpgradeResult;
  displayCommand: string;
  verbose: boolean;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): number {
  const { result, displayCommand, verbose, io, ui, locale } = input;
  const manualHint = t(
    locale,
    `手动更新命令: ${displayCommand}`,
    `Run manually: ${displayCommand}`,
  );
  if (result.error !== undefined) {
    io.err(
      ui.error(
        t(
          locale,
          `Homebrew 更新启动失败: ${sanitize(result.error.message)}`,
          `Failed to launch brew: ${sanitize(result.error.message)}`,
        ),
      ),
    );
  } else if (result.signal !== undefined && result.signal !== null) {
    io.err(
      ui.error(
        t(
          locale,
          `Homebrew 更新被信号中断 (${result.signal})`,
          `Homebrew upgrade interrupted by signal (${result.signal})`,
        ),
      ),
    );
  } else {
    io.err(
      ui.error(
        t(
          locale,
          `Homebrew 更新失败 (brew 退出码 ${String(result.status ?? 1)})`,
          `Homebrew upgrade failed (brew exited with code ${String(result.status ?? 1)})`,
        ),
      ),
    );
  }

  if (!verbose && typeof result.capturedOutput === 'string') {
    const tail = sanitizeMultilineTail(result.capturedOutput);
    if (tail.lines.length > 0) {
      const isClipped = result.truncated === true || tail.clipped;
      io.err(
        ui.errorHint(
          isClipped
            ? t(locale, '底层输出摘要 (仅显示末尾):', 'Homebrew output (tail):')
            : t(locale, '底层输出摘要:', 'Homebrew output:'),
        ),
      );
      for (const line of tail.lines) {
        io.err(ui.errorLogLine(line));
      }
    }
  }
  io.err(ui.errorHint(manualHint));
  return 1;
}

function warnIfHomebrewBinShadowed(input: {
  binName: string;
  origin: HomebrewOrigin;
  platform: NodeJS.Platform;
  env: NodeJS.ProcessEnv;
  isFile: (path: string) => boolean;
  realpath: (path: string) => string;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): void {
  const { binName, origin, platform, env, isFile, realpath, io, ui, locale } =
    input;
  const dirs = parseAbsolutePathDirs(env, platform);
  let activeBin: string | null = null;
  for (const dir of dirs) {
    if (isLocalNodeModulesBinDir(dir)) continue;
    const candidate = joinForPath(dir, binName);
    if (isFile(candidate)) {
      activeBin = candidate;
      break;
    }
  }
  if (activeBin === null) return;
  const brewBinDir = joinForPath(origin.prefix, 'bin');
  const resolved = realpath(activeBin);
  if (
    isWithinDir(activeBin, brewBinDir) ||
    isWithinDir(resolved, origin.prefix)
  ) {
    return;
  }
  io.out(
    ui.warn(
      t(
        locale,
        `提示: 当前 PATH 中的 ${sanitize(binName)} 指向 ${sanitize(activeBin)}, 可能遮蔽 Homebrew 安装目录 (${sanitize(brewBinDir)}), 请检查 PATH 优先级。`,
        `Note: '${sanitize(binName)}' in PATH resolves to ${sanitize(activeBin)}, which may shadow Homebrew (${sanitize(brewBinDir)}).`,
      ),
    ),
  );
}

/** 执行 Homebrew 原生升级 (`brew upgrade` / `brew reinstall`) 并核对生效版本 */
export async function performHomebrewUpgrade(
  ctx: PerformHomebrewUpgradeContext,
): Promise<number> {
  const {
    binName,
    meta,
    origin,
    targetVersion,
    hasUpdate,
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
  const isFile = deps.isFile ?? defaultIsExecutable;
  const readText = deps.readText ?? defaultReadText;
  const realpathFn = deps.realpath ?? safeRealpath;
  const reinstall = opts.force && !hasUpdate && targetVersion !== 'latest';

  const built = buildHomebrewUpgradePlan({
    origin,
    reinstall,
    platform,
    env,
    isFile,
    locale,
  });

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
      io.err(
        ui.errorHint(
          t(
            locale,
            `手动更新命令: ${built.fallbackCommand}`,
            `Run manually: ${built.fallbackCommand}`,
          ),
        ),
      );
    }
    return 1;
  }

  const targetLabel = formatVersionLabel(sanitize(targetVersion));
  if (opts.verbose) {
    io.out(
      ui.kv(t(locale, '执行命令', 'Command'), built.plan.displayCommand, 'dim'),
    );
  } else {
    spinner.start(
      reinstall
        ? t(
            locale,
            `正在通过 Homebrew 重装 ${sanitize(origin.formulaRef)}`,
            `Reinstalling ${sanitize(origin.formulaRef)} via Homebrew`,
          )
        : t(
            locale,
            `正在通过 Homebrew 升级 ${sanitize(origin.formulaRef)} 至 ${targetLabel}`,
            `Upgrading ${sanitize(origin.formulaRef)} to ${targetLabel} via Homebrew`,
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
    const error = err instanceof Error ? err : new Error(String(err));
    result = { status: null, error };
  } finally {
    spinner.stop();
  }

  if (
    result.error !== undefined ||
    (result.signal !== undefined && result.signal !== null) ||
    result.status !== 0
  ) {
    return emitHomebrewFailure({
      result,
      displayCommand: built.plan.displayCommand,
      verbose: opts.verbose,
      io,
      ui,
      locale,
    });
  }

  const afterVersion = readHomebrewOptPackageVersion(
    origin,
    meta.name,
    readText,
  );
  const expectedHigher =
    targetVersion !== 'latest' &&
    compareSemver(meta.version, targetVersion) === -1;

  if (
    expectedHigher &&
    afterVersion !== null &&
    afterVersion === meta.version
  ) {
    io.out(
      ui.warn(
        t(
          locale,
          `提示: Homebrew 当前生效版本仍为 ${formatVersionLabel(sanitize(afterVersion))} (Tap 配方可能尚未同步至 ${targetLabel}, 或受 HOMEBREW_NO_AUTO_UPDATE 影响)。`,
          `Note: Active Homebrew version is still ${formatVersionLabel(sanitize(afterVersion))} (tap formula may not be synced to ${targetLabel} yet, or HOMEBREW_NO_AUTO_UPDATE skipped refresh).`,
        ),
      ),
    );
    io.out(
      ui.hint(
        t(
          locale,
          `可稍后执行: brew update && ${built.plan.displayCommand}`,
          `Try later: brew update && ${built.plan.displayCommand}`,
        ),
      ),
    );
    return 0;
  }

  const finalLabel =
    afterVersion !== null
      ? formatVersionLabel(sanitize(afterVersion))
      : targetLabel;
  const elapsed = formatElapsedMs(result.durationMs);
  const pkgLabel = paint(sanitize(meta.name), '1', color.stdout);
  const verLabel = paint(finalLabel, '1;36', color.stdout);
  io.out(
    ui.success(
      reinstall
        ? t(
            locale,
            `已通过 Homebrew 重装 ${pkgLabel} (${verLabel})`,
            `Reinstalled ${pkgLabel} (${verLabel}) via Homebrew`,
          )
        : t(
            locale,
            `已通过 Homebrew 更新 ${pkgLabel} 至 ${verLabel}`,
            `Updated ${pkgLabel} to ${verLabel} via Homebrew`,
          ),
      elapsed !== '' ? `(${elapsed})` : undefined,
    ),
  );

  warnIfHomebrewBinShadowed({
    binName,
    origin,
    platform,
    env,
    isFile,
    realpath: realpathFn,
    io,
    ui,
    locale,
  });

  return 0;
}

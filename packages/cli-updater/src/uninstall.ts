/**
 * CLI 自卸载主流程编排 (`runSelfUninstall`):
 * 读包元数据 → 探测安装来源 → 汇总完整清理清单 (CLI 本体 + 可选守护 + XDG 配置目录) →
 * `--dry-run` 预览 或 交互确认 / 非 TTY `--yes` 闸门 → 守护先退 → 卸本体 → 清配置 → PATH 残影复查。
 *
 * 默认执行最彻底清理; 用户可按需传 `--keep-config` 或工具自注册的 `keepFlags` 控制清理深度。
 */
import { type Locale, stripLangArgs, t } from '@iyowei/cli-i18n';

import {
  type ExecuteUpgradeAsyncOptions,
  type ExecuteUpgradeResult,
  type SpawnAsyncLike,
  type UpgradePlanExecutor,
} from './exec-async.ts';
import { type CommandSpec, type SpawnLike } from './executor.ts';
import { type UpdateSpinner } from './spinner.ts';
import {
  type ColorChannels,
  createUpdateUi,
  detectColorChannels,
  stripAnsi,
} from './ui.ts';
import {
  type UninstallKeepFlagSpec,
  formatUninstallHelp,
  parseUninstallArgs,
} from './uninstall-args.ts';
import {
  createDefaultUninstallFsOps,
  defaultPromptUninstallConfirm,
} from './uninstall-exec.ts';
import {
  collectUninstallHookInfo,
  resolveToolConfigPreview,
} from './uninstall-plan.ts';
import { executeUninstallSteps } from './uninstall-runner.ts';
import {
  buildPackageUninstallStep,
  describeUnsupportedOrigin,
  emitDryRunUninstallResult,
  emitUninstallPlanSummary,
  renderUninstallHeader,
} from './uninstall-view.ts';
import { sanitize } from './update-helpers.ts';
import {
  loadPackageMetaOrThrow,
  resolveUpdateLocale,
  resolveUpdateTargetState,
} from './update-json.ts';
import type { PackageMeta, UpdateIO } from './update.ts';

/** 交互确认返回值 */
export type UninstallConfirmResult = 'yes' | 'no' | 'cancelled';

/** 卸载预检阶段由具体 CLI 注入的附加清理项 */
export interface UninstallHookPlanItem {
  id: string;
  label: string;
  paths?: readonly string[];
  requiresElevation?: boolean;
}

/** 卸载执行阶段附加清理钩子结果 */
export interface UninstallHookCleanupResult {
  removed: string[];
  warnings?: string[];
}

/** 工具专属卸载扩展钩子 (各 CLI 独立声明专属保留旗标与清理逻辑, 本库保持通用零业务耦合) */
export interface UninstallExtraHooks {
  /** 工具声明的专属保留旗标清单 (由具体 CLI 注册) */
  keepFlags?: readonly UninstallKeepFlagSpec[];
  /** 可选: 帮助页「彻底清理」说明覆写 (中/英) */
  defaultSummaryZh?: string;
  defaultSummaryEn?: string;
  /** 预检阶段采集额外待清理项 */
  inspect?: (ctx: {
    keptFlags: ReadonlySet<string>;
    keepConfig: boolean;
    locale: Locale;
  }) => Promise<UninstallHookPlanItem[]> | UninstallHookPlanItem[];
  /** 执行阶段在卸本体前先清理额外系统资源 */
  cleanup?: (ctx: {
    keptFlags: ReadonlySet<string>;
    keepConfig: boolean;
    json: boolean;
    locale: Locale;
  }) => Promise<UninstallHookCleanupResult> | UninstallHookCleanupResult;
  /** 若存在外部环境变量配置, 提示其不在默认清理范围内 */
  externalConfigNote?: (ctx: {
    configDir: string;
    locale: Locale;
  }) => string | null;
}

/** runSelfUninstall 入口选项 */
export interface SelfUninstallRunOptions {
  binName: string;
  toolName?: string;
  docsUrl?: string;
  locale?: Locale;
  entryMetaUrl?: string;
  json?: boolean;
  meta?: PackageMeta;
  argv: readonly string[];
  hooks?: UninstallExtraHooks;
  io?: UpdateIO;
  color?: ColorChannels;
  deps?: {
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
    homeDir?: string;
    argvEntry?: string;
    interactive?: boolean;
    pathExists?: (path: string) => boolean;
    isFile?: (path: string) => boolean;
    readText?: (path: string) => string | null;
    listDir?: (dir: string) => string[];
    rmFile?: (path: string) => void;
    rmDirRecursive?: (path: string) => void;
    rmEmptyDir?: (path: string) => void;
    scheduleDelayedCleanup?: (input: {
      binPath?: string;
      binDir?: string;
      runtimeDir?: string;
      dataDir: string;
      pid: number;
      env: NodeJS.ProcessEnv;
      pathExists: (path: string) => boolean;
    }) => boolean;
    isSymlink?: (path: string) => boolean;
    readlink?: (path: string) => string | null;
    realpath?: (path: string) => string;
    probeRoots?: () => ReturnType<
      typeof import('./executor.ts').probeGlobalRoots
    >;
    probeYarn?: () => string | null;
    execPlan?: UpgradePlanExecutor;
    execPlanAsync?: (
      plan: CommandSpec,
      options?: ExecuteUpgradeAsyncOptions,
    ) => Promise<ExecuteUpgradeResult>;
    spawnFn?: SpawnLike;
    spawnAsync?: SpawnAsyncLike;
    spinner?: UpdateSpinner;
    confirm?: (
      question: string,
    ) => Promise<UninstallConfirmResult> | UninstallConfirmResult;
  };
}

function formatUninstallErrorJson(code: string, message: string): string {
  return JSON.stringify({
    ok: false,
    error: { code, message: stripAnsi(message).trim() },
  });
}

async function confirmUninstallExecution(ctx: {
  binName: string;
  yes: boolean;
  jsonMode: boolean;
  interactive: boolean;
  confirmFn: (
    question: string,
  ) => Promise<UninstallConfirmResult> | UninstallConfirmResult;
  rawIo: UpdateIO;
  ui: ReturnType<typeof createUpdateUi>;
  locale: Locale;
  printSummary: () => void;
}): Promise<'proceed' | 'cancelled' | 'rejected'> {
  const {
    binName,
    yes,
    jsonMode,
    interactive,
    confirmFn,
    rawIo,
    ui,
    locale,
    printSummary,
  } = ctx;
  if (!yes && (jsonMode || !interactive)) {
    const msg = t(
      locale,
      `非交互环境或 --json 模式卸载必须显式传入 --yes 确认 (可先用 ${binName} uninstall --dry-run 预览)`,
      `Non-interactive or --json uninstall requires --yes (preview first with '${binName} uninstall --dry-run')`,
    );
    if (jsonMode)
      rawIo.err(formatUninstallErrorJson('CONFIRMATION_REQUIRED', msg));
    else rawIo.err(ui.error(msg));
    return 'rejected';
  }
  if (!jsonMode) {
    printSummary();
    rawIo.out('');
  }
  if (yes) return 'proceed';
  const answer = await confirmFn(
    t(
      locale,
      '确认彻底卸载以上内容? [y/N]: ',
      'Proceed with uninstall? [y/N]: ',
    ),
  );
  if (answer !== 'yes') {
    rawIo.out(
      ui.warn(
        t(
          locale,
          '已取消卸载, 未作任何更改',
          'Uninstall cancelled; nothing was changed',
        ),
      ),
    );
    return 'cancelled';
  }
  return 'proceed';
}

function emitUninstallFailure(ctx: {
  binName: string;
  dryRun: boolean;
  code: string;
  message: string;
  hint?: string;
  hintPrefix?: boolean;
  jsonMode: boolean;
  rawIo: UpdateIO;
  ui: ReturnType<typeof createUpdateUi>;
  color: ColorChannels;
  locale: Locale;
}): number {
  if (ctx.jsonMode) {
    ctx.rawIo.err(formatUninstallErrorJson(ctx.code, ctx.message));
    return 1;
  }
  ctx.rawIo.out(
    renderUninstallHeader(ctx.binName, ctx.dryRun, ctx.color, ctx.locale),
  );
  ctx.rawIo.err(ctx.ui.error(ctx.message));
  if (ctx.hint !== undefined) {
    const line = ctx.hintPrefix
      ? t(
          ctx.locale,
          `可手动执行: ${sanitize(ctx.hint)}`,
          `Try manually: ${sanitize(ctx.hint)}`,
        )
      : ctx.hint;
    ctx.rawIo.err(ctx.ui.errorHint(line));
  }
  return 1;
}

function resolvePreUninstallLocale(options: SelfUninstallRunOptions): Locale {
  const initLocale = resolveUpdateLocale(options);
  const peeked = stripLangArgs(options.argv, {
    fallbackLocale: initLocale,
    valueFlags: new Set(['--pm']),
  });
  return peeked.lang !== undefined
    ? resolveUpdateLocale(options, peeked.lang)
    : initLocale;
}

function formatPackageMetaReadError(err: unknown, locale: Locale): string {
  const msg = err instanceof Error ? err.message : String(err);
  return t(
    locale,
    `读取当前包信息失败: ${sanitize(msg)}`,
    `Failed to read package metadata: ${sanitize(msg)}`,
  );
}

/**
 * 统一 CLI 自卸载主入口 (供全仓 CLI 的 `<cli> uninstall` 子命令调用)。
 * 默认彻底清理 (CLI 本体 + 可选守护 + 工具 XDG 配置目录), 返回进程退出码 (0 / 1)。
 */
export async function runSelfUninstall(
  options: SelfUninstallRunOptions,
): Promise<number> {
  const deps = options.deps ?? {};
  const rawIo: UpdateIO = options.io ?? {
    out: (line) => process.stdout.write(`${line}\n`),
    err: (line) => process.stderr.write(`${line}\n`),
  };
  const env = deps.env ?? process.env;
  const platform = deps.platform ?? process.platform;
  const color: ColorChannels =
    options.color ??
    (options.io !== undefined
      ? { stdout: false, stderr: false }
      : detectColorChannels(env));
  const baseLocale = resolvePreUninstallLocale(options);
  const keepFlags = options.hooks?.keepFlags ?? [];
  const hasDeclaredKeepFlags = keepFlags.length > 0;

  const parsed = parseUninstallArgs(options.argv, baseLocale, {
    binName: options.binName,
    keepFlags,
  });
  const jsonMode =
    options.json === true || (parsed.ok ? parsed.options.json : parsed.json);
  const emitJsonErr = (code: string, message: string): number => {
    rawIo.err(formatUninstallErrorJson(code, message));
    return 1;
  };

  if (!parsed.ok) {
    if (jsonMode) return emitJsonErr('INVALID_ARGUMENT', parsed.message);
    rawIo.err(createUpdateUi(color, baseLocale).error(parsed.message));
    return 1;
  }

  const opts = parsed.options;
  const locale = resolveUpdateLocale(options, opts.lang);
  const ui = createUpdateUi(color, locale);
  const toolName = options.toolName ?? options.binName;

  let meta: PackageMeta;
  try {
    meta = loadPackageMetaOrThrow(options, locale);
  } catch (err) {
    const errMsg = formatPackageMetaReadError(err, locale);
    if (jsonMode) return emitJsonErr('PACKAGE_META_FAILED', errMsg);
    rawIo.err(ui.error(errMsg));
    return 1;
  }

  if (opts.help) {
    const help = formatUninstallHelp(
      options.binName,
      meta.name,
      !jsonMode && color.stdout,
      locale,
      { docsUrl: options.docsUrl, ...options.hooks },
    );
    rawIo.out(jsonMode ? JSON.stringify({ ok: true, help }, null, 2) : help);
    return 0;
  }

  const fsOps = createDefaultUninstallFsOps(deps);
  const { origin, devLinks } = resolveUpdateTargetState({
    meta,
    binName: options.binName,
    explicitPm: opts.pm,
    deps,
  });

  if (
    opts.pm === undefined &&
    origin.kind !== 'homebrew' &&
    origin.kind !== 'global' &&
    origin.kind !== 'standalone'
  ) {
    const refused = describeUnsupportedOrigin(origin, meta, devLinks, locale);
    return emitUninstallFailure({
      binName: options.binName,
      dryRun: opts.dryRun,
      code: refused.code,
      message: refused.message,
      hint: refused.hint,
      jsonMode,
      rawIo,
      ui,
      color,
      locale,
    });
  }

  const built = buildPackageUninstallStep({
    origin,
    meta,
    explicitPm: opts.pm,
    fsOps,
    platform,
    env,
    isFile: deps.isFile,
    probeYarn: deps.probeYarn,
    locale,
  });
  if (!built.ok) {
    return emitUninstallFailure({
      binName: options.binName,
      dryRun: opts.dryRun,
      code: built.code,
      message: built.message,
      hint: built.hint,
      hintPrefix: true,
      jsonMode,
      rawIo,
      ui,
      color,
      locale,
    });
  }

  const { configDir, configExists } = resolveToolConfigPreview({
    toolName,
    homeDir: deps.homeDir,
    env,
    platform,
    pathExists: fsOps.pathExists,
    isSymlink: fsOps.isSymlink,
  });
  const hookInfo = await collectUninstallHookInfo(options.hooks, {
    keptFlags: opts.keptFlags,
    keepConfig: opts.keepConfig,
    configDir,
    locale,
  });
  const { extraItems, externalNote, warnings: hookWarnings } = hookInfo;

  if (opts.dryRun) {
    return emitDryRunUninstallResult({
      binName: options.binName,
      meta,
      originKind: origin.kind,
      step: built.step,
      extraItems,
      configDir,
      configExists,
      keepConfig: opts.keepConfig,
      keptFlags: opts.keptFlags,
      hasDeclaredKeepFlags,
      externalNote,
      warnings: hookWarnings,
      jsonMode,
      rawIo,
      ui,
      color,
      locale,
    });
  }

  const interactive =
    deps.interactive ??
    (process.stdin.isTTY === true && process.stdout.isTTY === true);
  const gate = await confirmUninstallExecution({
    binName: options.binName,
    yes: opts.yes,
    jsonMode,
    interactive,
    confirmFn: deps.confirm ?? defaultPromptUninstallConfirm,
    rawIo,
    ui,
    locale,
    printSummary: () => {
      emitUninstallPlanSummary({
        binName: options.binName,
        meta,
        step: built.step,
        extraItems,
        configDir,
        configExists,
        opts,
        externalNote,
        io: rawIo,
        ui,
        color,
        locale,
      });
      for (const w of hookWarnings) rawIo.out(ui.warn(w));
    },
  });
  if (gate === 'rejected') return 1;
  if (gate === 'cancelled') return 0;

  return await executeUninstallSteps({
    options,
    opts,
    meta,
    origin,
    step: built.step,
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
    initialWarnings: hookWarnings,
  });
}

/**
 * `@iyowei/fan-cli` 顶层入口编排 (支持中英双语、操作系统语言自动探测与独立 `lang` 偏好持久化):
 * 参数解析 -> `-V`/`-h` 短路 -> `lang` 语言设置 -> `update` 自更新 -> `persist` 守护管理 -> `@iyowei/fan` 控制与实时追踪渲染。
 */
import { readFileSync } from 'node:fs';

import {
  type Locale,
  resolveCliLocale,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels } from '@iyowei/cli-tty';
import type {
  SelfUninstallRunOptions,
  SelfUpdateRunOptions,
} from '@iyowei/cli-updater';
import {
  type FanController,
  type FanDaemonIpc,
  type FanStateStore,
  type FanStatusReport,
  type FanTransport,
  type PersistDaemonStatus,
  type PersistDaemonSyncResult,
  createAppleSmcTransport,
  createFanController,
  createMacOsDaemonIpc,
  createMacOsFanStateStore,
  ensurePersistDaemon,
  getPersistDaemonStatus,
  installPersistDaemon,
  isFanError,
  uninstallPersistDaemon,
} from '@iyowei/fan';

import { type CliOptions, parseArgs } from './args.ts';
import {
  detectAttemptedSubcommand,
  emitCliError,
  formatCliErrorLine,
  formatDaemonElevateNotice,
  localizeFanError,
  resolveFanErrorHint,
} from './cli-errors.ts';
import {
  getActionTitle,
  renderWithLiveSettle,
  runWatchLoop,
} from './cli-helpers.ts';
import {
  handleLangSubcommand,
  isFanCliEntry,
  shouldForceNonInteractive,
} from './cli-lang.ts';
import { GITHUB_URL } from './help-catalog.ts';
import { helpText } from './help.ts';
import { renderReport } from './render.ts';
import {
  handlePersistSubcommand,
  handleUninstallSubcommand,
  handleUpdateSubcommand,
} from './update-daemon-sync.ts';

export interface PersistDaemonOps {
  getStatus: () => PersistDaemonStatus;
  install: () => PersistDaemonStatus;
  uninstall: (purgeState?: boolean, locale?: Locale) => PersistDaemonStatus;
  ensure?: () => PersistDaemonSyncResult;
}

export interface CliDeps {
  transport?: FanTransport;
  stateStore?: FanStateStore;
  daemonIpc?: FanDaemonIpc | false;
  persistOps?: PersistDaemonOps;
  runSelfUpdateFn?: (options: SelfUpdateRunOptions) => Promise<number>;
  runSelfUninstallFn?: (options: SelfUninstallRunOptions) => Promise<number>;
  syncDaemonAfterUpdate?: () => PersistDaemonSyncResult;
  stdoutColor?: boolean;
  stderrColor?: boolean;
  out?: (line: string) => void;
  rawWrite?: (chunk: string) => void;
  err?: (line: string) => void;
  version?: string;
  locale?: Locale;
  env?: Record<string, string | undefined>;
  homedir?: string;
  platform?: NodeJS.Platform;
  /** 是否在调速命令后原地刷新追踪实际转速爬升 (默认仅在真 TTY 交互执行时开启) */
  liveSettle?: boolean;
  settleIntervalMs?: number;
  settleMaxMs?: number;
}

function readCliVersion(): string {
  try {
    const raw = readFileSync(
      new URL('../package.json', import.meta.url),
      'utf8',
    );
    const parsed = JSON.parse(raw) as { version?: unknown };
    return typeof parsed.version === 'string' ? parsed.version : 'unknown';
  } catch {
    return 'unknown';
  }
}

function resolveFanLocale(
  deps: CliDeps,
  env: Record<string, string | undefined>,
  flag?: 'system' | 'en' | 'zh',
): Locale {
  if (deps.locale !== undefined) return deps.locale;
  return resolveCliLocale({
    toolName: 'fan',
    flag,
    env,
    homedir: deps.homedir,
    platform: deps.platform,
  }).locale;
}

function executeControllerAction(
  controller: FanController,
  options: CliOptions,
): FanStatusReport {
  const fanOpts = { fanIndex: options.fanIndex, persist: !options.once };
  if (options.command === 'status') {
    return controller.status({ fanIndex: options.fanIndex });
  }
  if (options.command === 'set') {
    return controller.set({
      speed: options.speed!,
      fixed: options.fixed,
      ...fanOpts,
    });
  }
  if (options.command === 'max') return controller.max(fanOpts);
  if (options.command === 'min') {
    return controller.min({ fixed: options.fixed, ...fanOpts });
  }
  if (options.command === 'auto') return controller.auto(fanOpts);
  return controller.apply();
}

async function runControllerFlow(ctx: {
  options: CliOptions;
  deps: CliDeps;
  env: Record<string, string | undefined>;
  hostPlatform: NodeJS.Platform;
  persistOps: PersistDaemonOps;
  ensureFromOps: () => PersistDaemonSyncResult;
  stdoutColor: boolean;
  locale: Locale;
  out: (line: string) => void;
}): Promise<number> {
  const {
    options,
    deps,
    env,
    hostPlatform,
    persistOps,
    ensureFromOps,
    stdoutColor,
    locale,
    out,
  } = ctx;

  if (options.command === 'persist') {
    return handlePersistSubcommand({
      action: options.persistAction ?? 'status',
      getStatus: () => persistOps.getStatus(),
      install: () => persistOps.install(),
      uninstall: () => persistOps.uninstall(),
      ensure: ensureFromOps,
      json: options.json,
      stdoutColor,
      locale,
      out,
    });
  }

  const isDarwinHost = hostPlatform === 'darwin';
  const useDefaultDarwin = deps.transport === undefined && isDarwinHost;
  const shouldManageDaemon = deps.persistOps !== undefined || useDefaultDarwin;
  const nonInteractive = shouldForceNonInteractive(options, env);
  const darwinDeps = { platform: hostPlatform, env, locale, nonInteractive };
  const resolvedTransport =
    deps.transport ??
    createAppleSmcTransport({ platform: hostPlatform, locale, nonInteractive });
  const resolvedStateStore =
    deps.stateStore ??
    (useDefaultDarwin ? createMacOsFanStateStore(darwinDeps) : undefined);
  const resolvedDaemonIpc: FanDaemonIpc | false =
    deps.daemonIpc ??
    (useDefaultDarwin ? createMacOsDaemonIpc(darwinDeps) : false);
  const controller = createFanController({
    transport: resolvedTransport,
    stateStore: resolvedStateStore,
    daemonIpc: resolvedDaemonIpc,
    ensureDaemon: shouldManageDaemon ? ensureFromOps : false,
    platform: hostPlatform,
    locale,
  });

  if (options.command === 'status' && options.watchSeconds !== undefined) {
    return await runWatchLoop({
      controller,
      fanIndex: options.fanIndex,
      intervalSec: options.watchSeconds,
      color: stdoutColor,
      json: options.json,
      locale,
      out,
      watchStdoutPipe: deps.out === undefined,
    });
  }

  const report = executeControllerAction(controller, options);
  const isEmptyApply =
    options.command === 'apply' &&
    (report.persisted === null ||
      report.persisted === undefined ||
      Object.keys(report.persisted.fans).length === 0);
  const title = isEmptyApply
    ? t(locale, '暂无已存预设', 'No Saved Preset')
    : getActionTitle(options.command, locale, {
        fixed: options.fixed,
        once: options.once,
      });
  const isMutatingTuneCmd =
    options.command === 'set' ||
    options.command === 'max' ||
    options.command === 'min' ||
    options.command === 'auto' ||
    (options.command === 'apply' && !isEmptyApply);
  const shouldLiveSettle =
    !options.json &&
    isMutatingTuneCmd &&
    (deps.liveSettle ?? (deps.out === undefined && stdoutColor));

  if (shouldLiveSettle) {
    const writeRaw =
      deps.rawWrite ??
      (deps.out !== undefined
        ? (chunk: string) =>
            deps.out!(chunk.endsWith('\n') ? chunk.slice(0, -1) : chunk)
        : (chunk: string) => process.stdout.write(chunk));
    const columns =
      deps.rawWrite === undefined &&
      deps.out === undefined &&
      process.stdout.isTTY === true
        ? process.stdout.columns
        : undefined;
    await renderWithLiveSettle({
      initialReport: report,
      controller,
      fanIndex: options.fanIndex,
      color: stdoutColor,
      locale,
      title,
      writeRaw,
      intervalMs: deps.settleIntervalMs ?? 80,
      maxMs: deps.settleMaxMs,
      columns,
    });
    return 0;
  }

  out(
    renderReport(report, {
      color: stdoutColor,
      json: options.json,
      title,
      locale,
    }),
  );
  return 0;
}

/** 执行单次 CLI 调用 (可注入 `transport` / `stateStore` / `persistOps` / `locale` 供单测直测) */
export async function runCli(
  argv: readonly string[],
  deps: CliDeps = {},
): Promise<number> {
  const env = deps.env ?? process.env;
  const colors = detectColorChannels(env);
  const stdoutColor = deps.stdoutColor ?? colors.stdout;
  const stderrColor = deps.stderrColor ?? colors.stderr;
  const dashIdx = argv.indexOf('--');
  const preDash = dashIdx === -1 ? argv : argv.slice(0, dashIdx);
  const wantJsonRaw = preDash.includes('--json');
  const out = deps.out ?? ((line: string) => process.stdout.write(`${line}\n`));
  const err =
    deps.err ??
    ((line: string) =>
      process.stderr.write(`${formatCliErrorLine(line, stderrColor)}\n`));

  const baseLocale = resolveFanLocale(deps, env);
  const peeked = stripLangArgs(argv, {
    fallbackLocale: baseLocale,
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveFanLocale(deps, env, peeked.lang)
      : baseLocale;

  const parsed = parseArgs(argv, preLocale);
  if (!parsed.ok) {
    const attemptedSub = detectAttemptedSubcommand(argv);
    const helpCmd = attemptedSub ? `fan ${attemptedSub} --help` : 'fan --help';
    const msg = t(
      preLocale,
      `参数错误: ${parsed.message} (用 ${helpCmd} 查看用法)`,
      `Invalid argument: ${parsed.message} (run '${helpCmd}' for usage)`,
    );
    emitCliError(deps.err, stderrColor, wantJsonRaw, 'INVALID_ARGUMENT', msg);
    return 1;
  }

  const { options } = parsed;
  const locale = resolveFanLocale(deps, env, options.lang);
  const emitJsonError = (code: string, message: string, hint?: string) =>
    emitCliError(deps.err, stderrColor, options.json, code, message, hint);

  if (options.version) {
    const ver = deps.version ?? readCliVersion();
    out(
      options.json ? JSON.stringify({ ok: true, version: ver }, null, 2) : ver,
    );
    return 0;
  }

  if (options.command === 'lang') {
    return handleLangSubcommand({
      options,
      locale,
      homedir: deps.homedir,
      platform: deps.platform,
      docsUrl: GITHUB_URL,
      env,
      color: { stdout: stdoutColor, stderr: stderrColor },
      out,
      err,
      emitJsonError,
    });
  }
  if (options.help) {
    const dashDashIdx = argv.indexOf('--');
    const preDash = dashDashIdx === -1 ? argv : argv.slice(0, dashDashIdx);
    const explicitSub =
      options.command === 'status' && !preDash.includes('status')
        ? undefined
        : options.command;
    const text = helpText(
      options.json ? false : stdoutColor,
      locale,
      explicitSub,
    );
    out(
      options.json ? JSON.stringify({ ok: true, help: text }, null, 2) : text,
    );
    return 0;
  }

  const hostPlatform = deps.platform ?? process.platform;
  const onBeforeElevate =
    !options.json && deps.err === undefined && hostPlatform === 'darwin'
      ? (reason: Parameters<typeof formatDaemonElevateNotice>[0]) => {
          process.stderr.write(
            `${formatDaemonElevateNotice(reason, locale, stderrColor)}\n`,
          );
        }
      : undefined;
  const daemonPaths = {
    platform: hostPlatform,
    env,
    locale,
    nonInteractive: shouldForceNonInteractive(options, env),
    ...(deps.stateStore !== undefined
      ? { statePath: deps.stateStore.path }
      : {}),
    ...(onBeforeElevate !== undefined ? { onBeforeElevate } : {}),
  };
  const persistOps: PersistDaemonOps = deps.persistOps ?? {
    getStatus: () => getPersistDaemonStatus(daemonPaths),
    install: () => installPersistDaemon(daemonPaths),
    uninstall: (purgeState, overrideLocale) =>
      uninstallPersistDaemon({
        ...daemonPaths,
        ...(overrideLocale !== undefined ? { locale: overrideLocale } : {}),
        ...(purgeState === true ? { purgeState: true } : {}),
      }),
    ensure: () => ensurePersistDaemon(daemonPaths),
  };

  const ensureFromOps = (): PersistDaemonSyncResult => {
    if (persistOps.ensure !== undefined) return persistOps.ensure();
    const cur = persistOps.getStatus();
    if (cur.installed && cur.running) {
      return { status: cur, action: 'unchanged' };
    }
    const existed = cur.installed;
    const next = persistOps.install();
    return { status: next, action: existed ? 'updated' : 'installed' };
  };

  try {
    if (options.command === 'update') {
      return await handleUpdateSubcommand({
        updateArgs: options.updateArgs ?? [],
        jsonMode: options.json,
        entryMetaUrl: import.meta.url,
        hostPlatform,
        env,
        homedir: deps.homedir,
        stdoutColor,
        stderrColor,
        locale,
        hasCustomIo: deps.out !== undefined || deps.err !== undefined,
        out,
        err,
        runSelfUpdateFn: deps.runSelfUpdateFn,
        getStatus: () => persistOps.getStatus(),
        ensureInProcess: ensureFromOps,
        preferInProcess: deps.persistOps !== undefined,
        customSync: deps.syncDaemonAfterUpdate,
      });
    }

    if (options.command === 'uninstall') {
      return await handleUninstallSubcommand({
        uninstallArgs: options.uninstallArgs ?? [],
        jsonMode: options.json,
        entryMetaUrl: import.meta.url,
        hostPlatform,
        env,
        homedir: deps.homedir,
        stdoutColor,
        stderrColor,
        locale,
        hasCustomIo: deps.out !== undefined || deps.err !== undefined,
        out,
        err,
        runSelfUninstallFn: deps.runSelfUninstallFn,
        getStatus: () => persistOps.getStatus(),
        uninstallDaemon: (purgeState, overrideLocale) =>
          persistOps.uninstall(purgeState, overrideLocale),
      });
    }

    return await runControllerFlow({
      options,
      deps,
      env,
      hostPlatform,
      persistOps,
      ensureFromOps,
      stdoutColor,
      locale,
      out,
    });
  } catch (error) {
    const localized = localizeFanError(error, locale, hostPlatform);
    const code = isFanError(error) ? error.code : 'COMMAND_FAILED';
    const hint = resolveFanErrorHint(error, locale);
    emitJsonError(code, localized, hint);
    return 1;
  }
}

if (isFanCliEntry(import.meta.url)) {
  process.stdout.on('error', (error: NodeJS.ErrnoException) => {
    if (error?.code === 'EPIPE') {
      process.exitCode = 0;
      return;
    }
    throw error;
  });
  process.exitCode = await runCli(process.argv.slice(2));
}

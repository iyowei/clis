/**
 * CLI 顶层入口编排 (支持中英双语、操作系统语言自动探测与独立 `lang` 偏好持久化):
 * 红线: 向导刚写入配置的当轮强制预览 (即使带 `--yes`); 非 TTY 缺配置拒盲扫退 1;
 * 异常统一收口至 stderr 并返回退出码 1 (权威: `cli-surface.md` 与 ADR 0024)。
 */
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';

import {
  type Locale,
  resolveCliLocale,
  runLangCommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { type ColorChannels, detectColorChannels } from '@iyowei/cli-tty';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import {
  type Config,
  type SweepPlan,
  type SweepProgressEvent,
  createSweeper,
  isSweepError,
  isSweepErrorCode,
  mergeNames,
  resolveConfigPath,
  summarizeReport,
} from '@iyowei/sweep';

import { type CliOptions, parseArgs } from './args.ts';
import {
  collectNameNotes,
  handleInitCommand,
  reportConfig,
  resolveActiveConfig,
} from './cli-commands.ts';
import {
  emitSweepRunOutcome,
  formatSweepErrorJson,
  formatSweepPlanJson,
  runSweepUpdaterSubcommand,
} from './cli-json.ts';
import { helpText } from './help.ts';
import {
  localizePlanTrailer,
  localizeSweepError,
  localizeSweepWarningText,
} from './i18n-messages.ts';
import { runMigrationFlow } from './migrate-cli.ts';
import { toRenderEntry } from './outcome.ts';
import { createSweepProgress, runWithInterrupt } from './progress.ts';
import { paint, render, sanitizeOutputLine, statusWarnLine } from './render.ts';

const RUNTIME_NAME = typeof Bun === 'undefined' ? 'node' : 'bun';
const runtimeLabel = `${RUNTIME_NAME} ${
  (process.versions as Record<string, string | undefined>)[RUNTIME_NAME] ??
  'unknown'
}`;

function interactive(): boolean {
  return process.stdin.isTTY === true && process.stdout.isTTY === true;
}

function print(line: string): void {
  process.stdout.write(`${line}\n`);
}

function warn(
  line: string,
  stderrColor: boolean,
  json = false,
  code = 'SWEEP_ERROR',
): void {
  if (json) {
    process.stderr.write(`${formatSweepErrorJson(code, line)}\n`);
    return;
  }
  const text = sanitizeOutputLine(line);
  process.stderr.write(
    stderrColor ? `${paint('✗', '1;31', stderrColor)} ${text}\n` : `${text}\n`,
  );
}

function notice(line: string): void {
  process.stderr.write(`${sanitizeOutputLine(line)}\n`);
}

function emitCancelLine(line: string, stderrColor: boolean): void {
  const clear = process.stderr.isTTY === true ? '\r\u001b[2K' : '';
  process.stderr.write(
    `${clear}${statusWarnLine(sanitizeOutputLine(line), stderrColor)}\n`,
  );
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

async function sweep(
  config: Config,
  excludeExplicit: boolean,
  options: CliOptions,
  colors: ColorChannels,
  home: string,
  locale: Locale,
): Promise<number> {
  const sweeper = createSweeper({
    roots: config.roots,
    exclude: mergeNames(config.exclude, options.exclude),
    include: mergeNames(config.include, options.include),
    excludeExplicit: excludeExplicit || options.exclude.includes('.gradle'),
    presets: config.presets,
    rules: config.rules,
    home,
    policy: { releaseSuspects: options.force },
  });

  const runtime = process.stdout.isTTY === true ? runtimeLabel : undefined;
  const progress = createSweepProgress({
    enabled:
      !options.json &&
      process.stderr.isTTY === true &&
      process.env.TERM?.toLowerCase() !== 'dumb',
    color: colors.stderr,
    rootCount: config.roots.length,
    locale,
  });

  const collectedWarnings: string[] = [];
  let interrupted = false;
  const onProgress = (event: SweepProgressEvent): void => {
    if (interrupted) return;
    if (event.kind === 'warning') {
      const msg = localizeSweepWarningText(event.warning.message, locale);
      if (options.json) {
        collectedWarnings.push(msg);
        return;
      }
      progress.suspend();
      warn(msg, colors.stderr);
      progress.resume();
      return;
    }
    progress.update(event);
  };

  const nameNotesOf = (plan: SweepPlan): string[] =>
    collectNameNotes(
      plan.nameMatches.exclude,
      plan.nameMatches.include,
      (line) => warn(line, colors.stderr),
      process.stdout.isTTY === true,
      locale,
    );

  const reportCancelled = (error: unknown): number => {
    if (isSweepErrorCode(error, 'CANCELLED')) {
      const partial = error.details?.partial;
      if (partial !== undefined) {
        const doneCount =
          partial.removed.length +
          partial.trashed.length +
          partial.missing.length;
        const failCount = partial.failed.length;
        if (doneCount > 0 || failCount > 0) {
          emitCancelLine(
            t(
              locale,
              `已取消清理 (中断前已完成 ${doneCount} 处 · 失败 ${failCount} 处, 其余保持未动)`,
              `Cleanup cancelled (${doneCount} completed · ${failCount} failed; remaining untouched)`,
            ),
            colors.stderr,
          );
          return 130;
        }
      }
      emitCancelLine(
        t(locale, '已取消, 未执行任何清理', 'Cancelled; no cleanup performed'),
        colors.stderr,
      );
      return 130;
    }
    throw error;
  };

  if (!options.yes) {
    progress.start();
    let plan: SweepPlan;
    try {
      plan = await runWithInterrupt(
        progress,
        () => {
          interrupted = true;
        },
        (signal) => sweeper.plan({ onProgress, signal }),
      );
    } catch (error) {
      return reportCancelled(error);
    }
    if (options.json) {
      print(formatSweepPlanJson(plan, collectedWarnings, locale));
      return 0;
    }
    print(
      render({
        mode: 'preview',
        roots: plan.roots,
        entries: plan.entries.map((e) => toRenderEntry(e, locale)),
        color: colors.stdout,
        home,
        notes: nameNotesOf(plan),
        runtime,
        trailer: localizePlanTrailer(plan.trailer, locale),
        locale,
      }),
    );
    return 0;
  }

  progress.start();
  let report: Awaited<ReturnType<typeof sweeper.run>>;
  try {
    report = await runWithInterrupt(
      progress,
      () => {
        interrupted = true;
      },
      (signal) => sweeper.run({ onProgress, signal }),
    );
  } catch (error) {
    return reportCancelled(error);
  }

  return emitSweepRunOutcome({
    report,
    summary: summarizeReport(report),
    collectedWarnings,
    json: options.json,
    stdoutColor: colors.stdout,
    stderrColor: colors.stderr,
    home,
    notes: nameNotesOf(report.plan),
    runtime,
    locale,
    print,
    warn: (line) => warn(line, colors.stderr),
  });
}

async function main(): Promise<number> {
  const colors = detectColorChannels();
  const rawArgv = process.argv.slice(2);
  const dashIdx = rawArgv.indexOf('--');
  const preDashRaw = dashIdx === -1 ? rawArgv : rawArgv.slice(0, dashIdx);
  const wantJsonRaw = preDashRaw.includes('--json');
  const home = homedir();

  const baseLocale = resolveCliLocale({
    toolName: 'sweep',
    homedir: home,
  }).locale;
  const peeked = stripLangArgs(rawArgv, {
    fallbackLocale: baseLocale,
    valueFlags: new Set([
      '--exclude',
      '--include',
      '--config',
      ...UPDATE_VALUE_FLAGS,
      ...UNINSTALL_VALUE_FLAGS,
    ]),
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveCliLocale({
          toolName: 'sweep',
          flag: peeked.lang,
          homedir: home,
        }).locale
      : baseLocale;

  const parsed = parseArgs(rawArgv, preLocale);
  if (!parsed.ok) {
    warn(
      t(
        preLocale,
        `参数错误: ${parsed.message} (用 --help 查看用法)`,
        `Invalid argument: ${parsed.message} (run 'sweep --help' for usage)`,
      ),
      colors.stderr,
      wantJsonRaw,
      'INVALID_ARGUMENT',
    );
    return 1;
  }

  const { options } = parsed;
  const locale = resolveCliLocale({
    toolName: 'sweep',
    flag: options.lang,
    homedir: home,
  }).locale;
  const emitErr = (line: string, code = 'SWEEP_ERROR') =>
    warn(line, colors.stderr, options.json, code);

  if (options.command === 'lang') {
    const stripped = stripLangArgs(options.langArgs ?? [], {
      fallbackLocale: locale,
    });
    if (stripped.error !== undefined) {
      emitErr(stripped.error, 'INVALID_ARGUMENT');
      return 1;
    }
    return runLangCommand({
      toolName: 'sweep',
      binName: 'sweep',
      argv: stripped.argv,
      flag: stripped.lang,
      supportsJson: true,
      json: options.json,
      color: colors,
      homedir: home,
      out: print,
      err: options.json
        ? (line) => process.stderr.write(`${line}\n`)
        : (line) => warn(line, colors.stderr),
    });
  }

  if (options.version) {
    const version = readCliVersion();
    print(
      options.json ? JSON.stringify({ ok: true, version }, null, 2) : version,
    );
    return 0;
  }
  if (options.help) {
    const help = helpText(options.json ? false : colors.stdout, locale);
    print(options.json ? JSON.stringify({ ok: true, help }, null, 2) : help);
    return 0;
  }

  let activeConfigPath: string | undefined;

  try {
    if (options.command === 'update' || options.command === 'uninstall') {
      return await runSweepUpdaterSubcommand({
        command: options.command,
        args:
          options.command === 'update'
            ? (options.updateArgs ?? [])
            : (options.uninstallArgs ?? []),
        json: options.json,
        entryMetaUrl: import.meta.url,
        colors,
      });
    }

    const resolvedPath = resolveConfigPath({
      flag: options.config,
      homedir: home,
    });
    activeConfigPath = resolvedPath.path;

    if (options.command === 'init') {
      return await handleInitCommand({
        configPath: resolvedPath.path,
        defaultConfig: options.defaultConfig,
        interactive: interactive() && !options.json,
        json: options.json,
        colors,
        home,
        locale,
        print,
        warn: (line) => emitErr(line, 'CONFIG_ERROR'),
      });
    }

    if (options.command === 'migrate') {
      const outcome = await runMigrationFlow({
        resolved: resolvedPath,
        explicit: true,
        interactive: interactive() && !options.json,
        colors,
        home,
        locale,
        print: options.json ? () => {} : print,
        warn: (line) => emitErr(line, 'CONFIG_MIGRATION_FAILED'),
        notice: options.json ? () => {} : notice,
      });
      if (outcome.state === 'error') return 1;
      if (options.json) {
        print(
          JSON.stringify(
            {
              ok: true,
              state: outcome.state,
              ...(outcome.state === 'migrated'
                ? { backupPath: outcome.backupPath, config: outcome.config }
                : {}),
            },
            null,
            2,
          ),
        );
      }
      return 0;
    }

    if (options.command === 'config') {
      return await reportConfig(
        resolvedPath,
        colors.stdout,
        print,
        locale,
        options.json,
      );
    }

    const resolved = await resolveActiveConfig({
      resolved: resolvedPath,
      colors,
      home,
      locale,
      interactive: interactive() && !options.json,
      print: options.json ? () => {} : print,
      warn: (line) => emitErr(line, 'CONFIG_ABSENT'),
      notice: options.json ? () => {} : notice,
    });
    if (resolved.state === 'abort') return resolved.exitCode;

    const freshConfig = resolved.source === 'wizard';
    if (freshConfig && options.yes) {
      process.stderr.write(
        `\n${statusWarnLine(
          t(
            locale,
            '首次配置已生成; 本轮先预览, 复核后可再运行 --yes 执行',
            'Initial configuration created; showing preview first. Rerun with --yes to clean',
          ),
          colors.stderr,
        )}\n\n`,
      );
    } else if (
      !options.json &&
      (freshConfig || (resolved.source === 'migrated' && interactive()))
    ) {
      print('');
    }

    return await sweep(
      resolved.config,
      resolved.excludeExplicit,
      freshConfig ? { ...options, yes: false } : options,
      colors,
      home,
      locale,
    );
  } catch (error) {
    const code = isSweepError(error) ? error.code : 'SWEEP_ERROR';
    emitErr(localizeSweepError(error, activeConfigPath, locale), code);
    return 1;
  }
}

process.exitCode = await main();

/**
 * `@iyowei/doze-cli` 顶层 CLI 入口与双语调度主干 (`@iyowei/doze` 领域薄壳)。
 * 先于参数解析剥离 `--lang`, 统一处理 `-V`/`-h`/`lang`/`update`/`uninstall`/`list`/`doctor`/`init` 及核心休眠流程。
 */
import { readFileSync, realpathSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type Locale,
  resolveCliLocale,
  runLangCommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels } from '@iyowei/cli-tty';
import {
  isWithinDir,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import {
  type DozeDeps,
  diagnoseDoze,
  dozeTarget,
  isDozeError,
  resolveDozeConfigPath,
  tryLoadDozeConfig,
} from '@iyowei/doze';

import { detectPreDashJson } from './args-helpers.ts';
import { type CliOptions, parseArgs, resolveDozeValueFlags } from './args.ts';
import { runWithDozeInterrupt } from './cli-interrupt.ts';
import { helpText } from './help.ts';
import { runInitCommand } from './init.ts';
import { localizeDozeError } from './localize.ts';
import {
  paint,
  sanitizeOutputLine,
  statusWarnLine,
} from './render-primitives.ts';
import {
  renderDoctorReport,
  renderDozeReport,
  renderListReport,
  renderProgressLine,
} from './render.ts';

export interface DozeCliRuntimeHooks {
  deps?: DozeDeps;
  out?: (line: string) => void;
  err?: (line: string) => void;
  stderrWrite?: (chunk: string) => void;
  isInteractive?: () => boolean;
  colorChannels?: () => { stdout: boolean; stderr: boolean };
  version?: string;
}

function readPackageVersion(): string {
  try {
    const raw = readFileSync(
      new URL('../package.json', import.meta.url),
      'utf8',
    );
    const parsed = JSON.parse(raw) as { version?: unknown };
    return typeof parsed.version === 'string' ? parsed.version : '0.0.0';
  } catch {
    return '0.0.0';
  }
}

function printErr(
  message: string,
  stderrColor: boolean,
  err: (line: string) => void,
  json = false,
  code = 'DOZE_ERROR',
): void {
  const clean = sanitizeOutputLine(message);
  if (json) {
    err(JSON.stringify({ ok: false, error: { code, message: clean } }));
    return;
  }
  err(stderrColor ? `${paint('✗', '1;31', stderrColor)} ${clean}` : clean);
}

async function executeDoctorFlow(params: {
  opts: CliOptions;
  locale: Locale;
  colors: { stdout: boolean; stderr: boolean };
  out: (line: string) => void;
  err: (line: string) => void;
  stderrWrite: (chunk: string) => void;
  deps?: DozeDeps;
}): Promise<number> {
  const { opts, locale, colors, out, err, stderrWrite, deps } = params;
  try {
    const report = await runWithDozeInterrupt(
      stderrWrite,
      () => {},
      (signal) =>
        diagnoseDoze(
          {
            ...(opts.target !== undefined ? { target: opts.target } : {}),
            ...(opts.configPath !== undefined
              ? { configPath: opts.configPath }
              : {}),
            ...(opts.os !== undefined ? { os: opts.os } : {}),
            ...(opts.host !== undefined ? { host: opts.host } : {}),
            ...(opts.port !== undefined ? { port: opts.port } : {}),
            ...(opts.sshTimeoutMs !== undefined
              ? { sshTimeoutMs: opts.sshTimeoutMs }
              : {}),
            locale,
            signal,
          },
          deps,
        ),
    );
    out(
      renderDoctorReport(report, {
        color: colors.stdout,
        json: opts.json,
        locale,
      }),
    );
    return 0;
  } catch (error) {
    if (isDozeError(error) && error.code === 'CANCELLED') {
      const msg = t(
        locale,
        '已取消只读诊断 (Ctrl+C 中断)',
        'Diagnostics cancelled (interrupted via Ctrl+C)',
      );
      if (opts.json) printErr(msg, colors.stderr, err, true, 'CANCELLED');
      else stderrWrite(`${statusWarnLine(msg, colors.stderr)}\n`);
      return 130;
    }
    throw error;
  }
}

async function executeDozeFlow(params: {
  opts: CliOptions;
  locale: Locale;
  colors: { stdout: boolean; stderr: boolean };
  out: (line: string) => void;
  err: (line: string) => void;
  stderrWrite: (chunk: string) => void;
  deps?: DozeDeps;
}): Promise<number> {
  const { opts, locale, colors, out, err, stderrWrite, deps } = params;
  const showLiveProgress = !opts.json && colors.stderr;
  let tick = 0;
  let wroteProgress = false;
  let interrupted = false;

  let report: Awaited<ReturnType<typeof dozeTarget>>;
  try {
    report = await runWithDozeInterrupt(
      stderrWrite,
      () => {
        interrupted = true;
        if (wroteProgress) {
          stderrWrite('\r\u001B[2K');
          wroteProgress = false;
        }
      },
      (signal) =>
        dozeTarget(
          {
            ...(opts.target !== undefined ? { target: opts.target } : {}),
            ...(opts.configPath !== undefined
              ? { configPath: opts.configPath }
              : {}),
            ...(opts.os !== undefined ? { os: opts.os } : {}),
            ...(opts.host !== undefined ? { host: opts.host } : {}),
            ...(opts.port !== undefined ? { port: opts.port } : {}),
            ...(opts.hibernate ? { hibernate: true } : {}),
            ...(opts.delayMs !== undefined ? { delayMs: opts.delayMs } : {}),
            wait: opts.wait,
            ...(opts.waitTimeoutMs !== undefined
              ? { waitTimeoutMs: opts.waitTimeoutMs }
              : {}),
            ...(opts.sshTimeoutMs !== undefined
              ? { sshTimeoutMs: opts.sshTimeoutMs }
              : {}),
            dryRun: opts.dryRun,
            force: opts.force,
            locale,
            signal,
            onProgress: showLiveProgress
              ? (event) => {
                  if (interrupted) return;
                  tick += 1;
                  wroteProgress = true;
                  stderrWrite(
                    `\r\u001B[2K${renderProgressLine(event, tick, colors.stderr, locale)}`,
                  );
                }
              : undefined,
          },
          deps,
        ),
    );
  } catch (error) {
    if (isDozeError(error) && error.code === 'CANCELLED') {
      const cancelMsg = t(
        locale,
        '已取消远程休眠操作 (Ctrl+C 中断)',
        'Remote sleep operation cancelled (interrupted via Ctrl+C)',
      );
      if (opts.json) {
        printErr(cancelMsg, colors.stderr, err, true, 'CANCELLED');
      } else {
        const prefix = process.stderr.isTTY === true ? '\n' : '';
        stderrWrite(
          `\r\u001B[2K${prefix}${statusWarnLine(cancelMsg, colors.stderr)}\n`,
        );
      }
      return 130;
    }
    if (wroteProgress) {
      stderrWrite('\r\u001B[2K');
      wroteProgress = false;
    }
    throw error;
  }

  if (wroteProgress) stderrWrite('\r\u001B[2K');

  out(
    renderDozeReport(report, {
      color: colors.stdout,
      json: opts.json,
      locale,
    }),
  );

  if (report.status === 'timeout') {
    if (!opts.json) {
      printErr(
        t(
          locale,
          '已下发休眠指令但主机超时仍在线 (建议运行 doze doctor 排查唤醒锁)',
          'Sleep dispatched but host stayed online until timeout (run `doze doctor` to inspect sleep blockers)',
        ),
        colors.stderr,
        err,
      );
    }
    return 1;
  }
  return 0;
}

/** 运行 `doze` CLI 并返回标准退出码 (`0` / `1` / `130`) */
export async function runDozeCli(
  rawArgv: readonly string[],
  hooks: DozeCliRuntimeHooks = {},
): Promise<number> {
  const hasCustomOut = hooks.out !== undefined;
  const hasCustomErr = hooks.err !== undefined;
  const hasCustomIo = hasCustomOut || hasCustomErr;
  const out =
    hooks.out ?? ((line: string) => process.stdout.write(`${line}\n`));
  const err =
    hooks.err ?? ((line: string) => process.stderr.write(`${line}\n`));
  const stderrWrite =
    hooks.stderrWrite ?? ((chunk: string) => process.stderr.write(chunk));
  const colors = hooks.colorChannels?.() ?? detectColorChannels();
  const interactive =
    hooks.isInteractive ??
    (() => process.stdin.isTTY === true && process.stdout.isTTY === true);
  const version = hooks.version ?? readPackageVersion();

  const scopedValueFlags = resolveDozeValueFlags(rawArgv);
  const wantJsonRaw = detectPreDashJson(rawArgv, scopedValueFlags);

  const preLocale = resolveCliLocale({ toolName: 'doze' });
  const stripped = stripLangArgs(rawArgv, {
    fallbackLocale: preLocale.locale,
    systemLocale: preLocale.system.locale,
    valueFlags: scopedValueFlags,
  });
  if (stripped.error !== undefined) {
    printErr(
      stripped.error,
      colors.stderr,
      err,
      wantJsonRaw,
      'INVALID_ARGUMENT',
    );
    return 1;
  }

  const resolvedLocale = resolveCliLocale({
    toolName: 'doze',
    flag: stripped.lang,
  });
  const locale: Locale = resolvedLocale.locale;

  const parsed = parseArgs(stripped.argv, locale);
  if (!parsed.ok) {
    printErr(
      parsed.message,
      colors.stderr,
      err,
      wantJsonRaw,
      'INVALID_ARGUMENT',
    );
    return 1;
  }

  const opts = parsed.options;

  if (opts.version) {
    out(opts.json ? JSON.stringify({ ok: true, version }, null, 2) : version);
    return 0;
  }
  if (opts.help) {
    const text = helpText(version, opts.json ? false : colors.stdout, locale);
    out(opts.json ? JSON.stringify({ ok: true, help: text }, null, 2) : text);
    return 0;
  }

  const dozeDocsUrl =
    'https://github.com/iyowei/clis/tree/main/packages/doze-cli';

  if (opts.command === 'lang') {
    return runLangCommand({
      toolName: 'doze',
      binName: 'doze',
      docsUrl: dozeDocsUrl,
      argv: opts.langArgs ?? [],
      flag: stripped.lang,
      supportsJson: true,
      json: opts.json,
      color: colors,
      ...(hasCustomOut ? { out } : {}),
      ...(hasCustomErr ? { err } : {}),
    });
  }

  try {
    if (opts.command === 'update') {
      return await runSelfUpdate({
        binName: 'doze',
        toolName: 'doze',
        docsUrl: dozeDocsUrl,
        entryMetaUrl: import.meta.url,
        argv: opts.updateArgs ?? [],
        json: opts.json,
        locale,
        ...(hasCustomIo ? { io: { out, err } } : {}),
        color: colors,
      });
    }

    if (opts.command === 'uninstall') {
      return await runSelfUninstall({
        binName: 'doze',
        toolName: 'doze',
        docsUrl: dozeDocsUrl,
        entryMetaUrl: import.meta.url,
        argv: opts.uninstallArgs ?? [],
        json: opts.json,
        locale,
        ...(hasCustomIo ? { io: { out, err } } : {}),
        color: colors,
        hooks: {
          externalConfigNote: ({ configDir, locale: loc }) => {
            const custom = process.env.DOZE_CONFIG?.trim();
            if (!custom || isWithinDir(custom, configDir)) return null;
            return t(
              loc,
              `环境变量 DOZE_CONFIG 指向外部文件 (${custom}), 默认不会删除`,
              `DOZE_CONFIG points outside the config dir (${custom}); leaving it untouched`,
            );
          },
        },
      });
    }

    if (opts.command === 'list') {
      const cfgPath = resolveDozeConfigPath({ configPath: opts.configPath });
      const maybe = tryLoadDozeConfig(cfgPath, locale);
      out(
        renderListReport(cfgPath, maybe.exists ? maybe.loaded.config : null, {
          color: colors.stdout,
          json: opts.json,
          locale,
        }),
      );
      return 0;
    }

    if (opts.command === 'doctor') {
      return await executeDoctorFlow({
        opts,
        locale,
        colors,
        out,
        err,
        stderrWrite,
        deps: hooks.deps,
      });
    }

    if (opts.command === 'init') {
      return await runInitCommand({
        cli: opts,
        locale,
        color: colors.stdout,
        stderrColor: colors.stderr,
        interactive: interactive(),
        out,
        err,
      });
    }

    return await executeDozeFlow({
      opts,
      locale,
      colors,
      out,
      err,
      stderrWrite,
      deps: hooks.deps,
    });
  } catch (error) {
    const code = isDozeError(error) ? error.code : 'DOZE_ERROR';
    printErr(
      localizeDozeError(error, locale),
      colors.stderr,
      err,
      opts.json,
      code,
    );
    return 1;
  }
}

function stripWin32ExtendedPrefix(p: string): string {
  if (p.startsWith('\\\\?\\UNC\\') || p.startsWith('\\\\?\\unc\\')) {
    return `\\\\${p.slice(8)}`;
  }
  if (p.startsWith('\\\\?\\')) return p.slice(4);
  return p;
}

function normalizeEntryPath(p: string): string {
  const stripped =
    process.platform === 'win32' ? stripWin32ExtendedPrefix(p) : p;
  let abs = resolve(stripped);
  try {
    abs = (realpathSync.native ?? realpathSync)(abs);
  } catch {
    // realpath 不可用时退回规范绝对路径
  }
  const clean =
    process.platform === 'win32' ? stripWin32ExtendedPrefix(abs) : abs;
  return process.platform === 'win32' ? clean.toLowerCase() : clean;
}

function isDozeCliEntry(): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(import.meta.url, {
    windows: process.platform === 'win32',
  });
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', 'doze.mjs');
  const invoked = normalizeEntryPath(entryArg);
  return (
    invoked === normalizeEntryPath(selfPath) ||
    invoked === normalizeEntryPath(launcherPath)
  );
}

if (isDozeCliEntry()) {
  process.exitCode = await runDozeCli(process.argv.slice(2));
}

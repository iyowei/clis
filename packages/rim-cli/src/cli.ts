/**
 * `@iyowei/rim-cli` 顶层 CLI 薄壳入口 (`@iyowei/rim` 领域引擎)。
 * 严格遵循跨 CLI 公共契约 (ADR 0028 / ADR 0031 / ADR 0034):
 * - 唯一锁定 `--lang <system|en|zh>`, 拒绝 `--locale`;
 * - 全命令支持确定性 `--json` 信封 (`{ ok: true, ... }` / `{ ok: false, error: { code, message } }`);
 * - 无 TTY / `--json` 永不挂死等待确认, `SIGINT`/`SIGTERM` 清理子进程并退出 `130`。
 */
import { readFileSync, realpathSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type Locale,
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels, paintSgr } from '@iyowei/cli-tty';
import { runSelfUninstall, runSelfUpdate } from '@iyowei/cli-updater';
import { type RimDeps, diagnoseRim, isRimError, runRim } from '@iyowei/rim';

import { detectPreDashJson, parseArgs, resolveRimValueFlags } from './args.ts';
import { runBaselineCommand } from './baseline-cmd.ts';
import { runWithRimInterrupt } from './cli-interrupt.ts';
import { helpText } from './help.ts';
import { runInitCommand } from './init.ts';
import { renderDoctorReport, renderGateReport } from './render.ts';

const TOOL_NAME = 'rim';
const BIN_NAME = 'rim';
const DOCS_URL = 'https://github.com/iyowei/clis/tree/main/packages/rim-cli';

export interface RimCliRuntimeHooks {
  readonly deps?: RimDeps;
  readonly cwd?: string;
  readonly baselineCacheDir?: string;
  readonly out?: (line: string) => void;
  readonly err?: (line: string) => void;
  readonly stderrWrite?: (chunk: string) => void;
  readonly isInteractive?: () => boolean;
  readonly colorChannels?: () => { stdout: boolean; stderr: boolean };
  readonly version?: string;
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
  json: boolean,
  code: string,
): void {
  const clean = sanitizeCliText(message);
  if (json) {
    err(JSON.stringify({ ok: false, error: { code, message: clean } }));
    return;
  }
  err(stderrColor ? `${paintSgr('✗', '1;31', stderrColor)} ${clean}` : clean);
}

async function executeAuditFlow(input: {
  readonly opts: ReturnType<typeof parseArgs> extends infer P
    ? P extends { ok: true; options: infer O }
      ? O
      : never
    : never;
  readonly cwd: string;
  readonly baselineCacheDir?: string;
  readonly locale: Locale;
  readonly colors: { stdout: boolean; stderr: boolean };
  readonly out: (line: string) => void;
  readonly stderrWrite: (chunk: string) => void;
  readonly deps?: RimDeps;
}): Promise<number> {
  const {
    opts,
    cwd,
    baselineCacheDir,
    locale,
    colors,
    out,
    stderrWrite,
    deps,
  } = input;
  const showProgress = !opts.json && colors.stderr;
  let wroteProgress = false;
  const clearProgressLine = (): void => {
    if (!wroteProgress) return;
    stderrWrite('\r\u001B[2K');
    wroteProgress = false;
  };

  const mobileOverrides = {
    ...(opts.mobileMinPerf !== undefined
      ? { minPerf: opts.mobileMinPerf }
      : {}),
    ...(opts.mobileMaxLongTasks !== undefined
      ? { maxLongTasks: opts.mobileMaxLongTasks }
      : {}),
  };
  const desktopOverrides = {
    ...(opts.desktopMinPerf !== undefined
      ? { minPerf: opts.desktopMinPerf }
      : {}),
    ...(opts.desktopMaxLongTasks !== undefined
      ? { maxLongTasks: opts.desktopMaxLongTasks }
      : {}),
  };
  const deviceThresholds =
    Object.keys(mobileOverrides).length > 0 ||
    Object.keys(desktopOverrides).length > 0
      ? {
          ...(Object.keys(mobileOverrides).length > 0
            ? { mobile: mobileOverrides }
            : {}),
          ...(Object.keys(desktopOverrides).length > 0
            ? { desktop: desktopOverrides }
            : {}),
        }
      : undefined;

  const report = await runWithRimInterrupt(clearProgressLine, (signal) =>
    runRim(
      {
        cwd,
        configPath: opts.configPath,
        url: opts.url,
        local: opts.local,
        paths: opts.paths,
        serveDir: opts.serveDir,
        bridgeModule: opts.bridgeModule,
        startCommand: opts.startCommand,
        preset: opts.preset,
        siteProfile: opts.siteProfile,
        devices: opts.devices,
        only: opts.only,
        skip: opts.skip,
        rules: opts.rules,
        strict: opts.strict,
        minPerf: opts.minPerf,
        minA11y: opts.minA11y,
        minBp: opts.minBp,
        minSeo: opts.minSeo,
        maxLongTasks: opts.maxLongTasks,
        ...(deviceThresholds !== undefined ? { deviceThresholds } : {}),
        cpuSlowdown: opts.cpuSlowdown,
        coldGpu: opts.coldGpu,
        noiseRetries: opts.noiseRetries,
        outDir: opts.outDir,
        writeReports: opts.writeReports,
        htmlReportPath: opts.htmlReportPath,
        saveBaseline: opts.saveBaseline,
        diffBaseline: opts.diffBaseline,
        baselineCacheDir,
        allowLoad: opts.allowLoad,
        chromePath: opts.chromePath,
        timeoutMs: opts.timeoutMs,
        locale,
        signal,
        onProgress: showProgress
          ? (evt) => {
              wroteProgress = true;
              stderrWrite(
                `\r\u001B[2K${paintSgr('…', '36', true)} ${sanitizeCliText(evt.detail)}`,
              );
            }
          : undefined,
      },
      deps,
    ),
  );

  clearProgressLine();
  out(
    renderGateReport(report, {
      color: colors.stdout,
      json: opts.json,
      locale,
    }),
  );
  return report.passed ? 0 : 1;
}

/** 依据 `RIM_NO_COLOR` / `NO_COLOR` / `TERM=dumb` 与流 TTY 状态解析着色通道 */
export function resolveRimColorChannels(
  env: NodeJS.ProcessEnv = process.env,
  tty?: { readonly stdout?: boolean; readonly stderr?: boolean },
): { readonly stdout: boolean; readonly stderr: boolean } {
  const colorEnv =
    env.RIM_NO_COLOR !== undefined && env.RIM_NO_COLOR !== ''
      ? { ...env, NO_COLOR: env.RIM_NO_COLOR }
      : env;
  return detectColorChannels(colorEnv, tty);
}

/** 运行 `rim` CLI 并返回标准退出码 (`0` / `1` / `130`) */
export async function runRimCli(
  rawArgv: readonly string[],
  hooks: RimCliRuntimeHooks = {},
): Promise<number> {
  const hasCustomIo = hooks.out !== undefined || hooks.err !== undefined;
  const out =
    hooks.out ?? ((line: string) => process.stdout.write(`${line}\n`));
  const err =
    hooks.err ?? ((line: string) => process.stderr.write(`${line}\n`));
  const stderrWrite =
    hooks.stderrWrite ?? ((chunk: string) => process.stderr.write(chunk));
  const colors = hooks.colorChannels?.() ?? resolveRimColorChannels();
  const interactive =
    hooks.isInteractive ??
    (() => process.stdin.isTTY === true && process.stdout.isTTY === true);
  const version = hooks.version ?? readPackageVersion();
  const cwd = hooks.cwd ?? process.cwd();

  const scopedValueFlags = resolveRimValueFlags(rawArgv);
  const wantJsonRaw = detectPreDashJson(rawArgv, scopedValueFlags);

  const preLocale = resolveCliLocale({ toolName: TOOL_NAME });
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

  const locale: Locale = resolveCliLocale({
    toolName: TOOL_NAME,
    flag: stripped.lang,
  }).locale;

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

  if (opts.command === 'lang') {
    return runLangCommand({
      toolName: TOOL_NAME,
      binName: BIN_NAME,
      docsUrl: DOCS_URL,
      argv: opts.passthroughArgs ?? [],
      flag: stripped.lang,
      supportsJson: true,
      json: opts.json,
      color: colors,
      ...(hooks.out !== undefined ? { out } : {}),
      ...(hooks.err !== undefined ? { err } : {}),
    });
  }

  try {
    if (opts.command === 'update') {
      return await runSelfUpdate({
        binName: BIN_NAME,
        toolName: TOOL_NAME,
        docsUrl: DOCS_URL,
        entryMetaUrl: import.meta.url,
        argv: opts.passthroughArgs ?? [],
        json: opts.json,
        locale,
        ...(hasCustomIo ? { io: { out, err } } : {}),
        color: colors,
      });
    }

    if (opts.command === 'uninstall') {
      return await runSelfUninstall({
        binName: BIN_NAME,
        toolName: TOOL_NAME,
        docsUrl: DOCS_URL,
        entryMetaUrl: import.meta.url,
        argv: opts.passthroughArgs ?? [],
        json: opts.json,
        locale,
        ...(hasCustomIo ? { io: { out, err } } : {}),
        color: colors,
      });
    }

    if (opts.command === 'doctor') {
      const doctor = diagnoseRim(
        {
          cwd,
          configPath: opts.configPath,
          chromePath: opts.chromePath,
          locale,
        },
        hooks.deps,
      );
      out(
        renderDoctorReport(doctor, {
          color: colors.stdout,
          json: opts.json,
          locale,
        }),
      );
      return 0;
    }

    if (opts.command === 'init') {
      return await runInitCommand({
        cwd,
        configPath: opts.configPath,
        url: opts.url,
        serveDir: opts.serveDir,
        bridgeModule: opts.bridgeModule,
        startCommand: opts.startCommand,
        siteProfile: opts.siteProfile,
        yes: opts.yes,
        force: opts.force,
        json: opts.json,
        interactive: interactive(),
        locale,
        out,
        err,
      });
    }

    if (opts.command === 'baseline') {
      return runBaselineCommand({
        action: opts.baselineAction,
        target: opts.baselineTarget,
        keep: opts.keep,
        json: opts.json,
        color: colors.stdout,
        locale,
        cacheDir: hooks.baselineCacheDir,
        out,
        err,
      });
    }

    return await executeAuditFlow({
      opts,
      cwd,
      baselineCacheDir: hooks.baselineCacheDir,
      locale,
      colors,
      out,
      stderrWrite,
      deps: hooks.deps,
    });
  } catch (error) {
    if (isRimError(error) && error.code === 'CANCELLED') {
      const msg = t(
        locale,
        '已取消站点质量门禁 (Ctrl+C 中断)',
        'Rim audit cancelled (interrupted via Ctrl+C)',
      );
      printErr(msg, colors.stderr, err, opts.json, 'CANCELLED');
      return 130;
    }
    const code = isRimError(error) ? error.code : 'RIM_ERROR';
    const msg = error instanceof Error ? error.message : String(error);
    printErr(msg, colors.stderr, err, opts.json, code);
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

function isRimCliEntry(): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(import.meta.url, {
    windows: process.platform === 'win32',
  });
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', 'rim.mjs');
  const invoked = normalizeEntryPath(entryArg);
  return (
    invoked === normalizeEntryPath(selfPath) ||
    invoked === normalizeEntryPath(launcherPath)
  );
}

if (isRimCliEntry()) {
  process.exitCode = await runRimCli(process.argv.slice(2));
}

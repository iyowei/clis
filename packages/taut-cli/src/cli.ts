/**
 * `@iyowei/taut-cli` CLI 入口薄壳 (原生双语 + AI Agent 确定性 JSON 契约 + 自更新/卸载)。
 */
import { realpathSync } from 'node:fs';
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
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  readPackageMeta,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import {
  ALL_DIMENSIONS,
  type TautDimension,
  type TautRuntimeOptions,
  diagnoseTaut,
  runTaut,
} from '@iyowei/taut';

import {
  BIN,
  DOCS_URL,
  TOOL_NAME,
  renderDoctorHuman,
  renderHelp,
  renderReportHuman,
} from './cli-render.ts';
import {
  RUNTIME_VALUE_FLAGS,
  type RuntimeParseState,
  finalizeRuntimeOptions,
  tryParseRuntimeFlag,
} from './cli-runtime.ts';

interface ParsedRunOptions {
  readonly wantVersion: boolean;
  readonly wantHelp: boolean;
  readonly strict: boolean;
  readonly only?: TautDimension[];
  readonly diffPath?: string;
  readonly runtime?: TautRuntimeOptions;
  readonly targetDir?: string;
  readonly error?: string;
}

function emitError(message: string, code: string, json: boolean): void {
  const safeMsg = sanitizeCliText(message);
  if (json) {
    process.stderr.write(
      `${JSON.stringify({ ok: false, error: { code, message: safeMsg } })}\n`,
    );
    return;
  }
  process.stderr.write(`${safeMsg}\n`);
}

function normalizeFsPath(p: string): string {
  let abs = resolve(p);
  try {
    abs = (realpathSync.native ?? realpathSync)(abs);
  } catch {
    // realpath 不可用时退回规范绝对路径
  }
  if (/^\\\\\?\\unc\\/i.test(abs)) abs = `\\\\${abs.slice(8)}`;
  else if (abs.startsWith('\\\\?\\')) abs = abs.slice(4);
  return process.platform === 'win32' ? abs.toLowerCase() : abs;
}

function isCliEntry(): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(import.meta.url);
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', `${BIN}.mjs`);
  const invoked = normalizeFsPath(entryArg);
  return (
    invoked === normalizeFsPath(selfPath) ||
    invoked === normalizeFsPath(launcherPath)
  );
}

function peelJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } {
  let json = false;
  let afterDash = false;
  let expectValue = false;
  const clean: string[] = [];
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (afterDash) {
      clean.push(tok);
      continue;
    }
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') {
        json = true;
        clean.push(tok);
        continue;
      }
      if (tok === '--' || !tok.startsWith('-')) {
        clean.push(tok);
        continue;
      }
    }
    if (tok === '--') {
      afterDash = true;
      clean.push(tok);
      continue;
    }
    if (tok === '--json') {
      json = true;
      continue;
    }
    if (valueFlags.has(tok)) expectValue = true;
    clean.push(tok);
  }
  return { json, clean };
}

function subcommandValueFlags(argv: readonly string[]): ReadonlySet<string> {
  let i = 0;
  while (i < argv.length) {
    const tok = argv[i]!;
    if (tok === '--json') {
      i += 1;
      continue;
    }
    if (tok === '--lang') {
      const next = argv[i + 1];
      i += next !== undefined && !next.startsWith('-') ? 2 : 1;
      continue;
    }
    if (tok.startsWith('--lang=')) {
      i += 1;
      continue;
    }
    break;
  }
  const head = argv[i];
  if (head === 'update') return new Set([...UPDATE_VALUE_FLAGS, '--lang']);
  if (head === 'uninstall')
    return new Set([...UNINSTALL_VALUE_FLAGS, '--lang']);
  if (head === 'lang') return new Set(['--lang']);
  return new Set(['--lang', '--only', '--diff', ...RUNTIME_VALUE_FLAGS]);
}

function parseOnlyDimensions(
  raw: string,
  locale: Locale,
): { dims?: TautDimension[]; error?: string } {
  const dims: TautDimension[] = [];
  for (const part of raw.split(',')) {
    const trimmed = part.trim();
    if (trimmed.length === 0) continue;
    if (!(ALL_DIMENSIONS as readonly string[]).includes(trimmed)) {
      return {
        error: t(
          locale,
          `无效维度 "${trimmed}", 可选: ${ALL_DIMENSIONS.join(', ')}`,
          `Invalid dimension "${trimmed}", expected one of: ${ALL_DIMENSIONS.join(', ')}`,
        ),
      };
    }
    const dim = trimmed as TautDimension;
    if (!dims.includes(dim)) dims.push(dim);
  }
  if (dims.length === 0) {
    return {
      error: t(
        locale,
        '--only 至少需要一个维度 (dead,copy,artifact,runtime)',
        '--only requires at least one dimension (dead,copy,artifact,runtime)',
      ),
    };
  }
  return { dims };
}

function parseRunOptions(
  clean: readonly string[],
  mode: 'run' | 'doctor',
  startIdx: number,
  locale: Locale,
): ParsedRunOptions {
  let wantVersion = false;
  let wantHelp = false;
  let strict = false;
  let only: TautDimension[] | undefined;
  let diffPath: string | undefined;
  let targetDir: string | undefined;
  let afterDash = false;
  const runtimeState: RuntimeParseState = { cfg: {}, hasFlag: false };

  const fail = (error: string): ParsedRunOptions => ({
    wantVersion,
    wantHelp,
    strict,
    error,
  });

  for (let i = startIdx; i < clean.length; i += 1) {
    const arg = clean[i]!;
    if (!afterDash && arg === '--') {
      afterDash = true;
      continue;
    }
    if (!afterDash && (arg === '-V' || arg === '--version')) {
      wantVersion = true;
      continue;
    }
    if (!afterDash && (arg === '-h' || arg === '--help')) {
      wantHelp = true;
      continue;
    }
    if (!afterDash && mode === 'run' && arg === '--strict') {
      strict = true;
      continue;
    }
    if (
      !afterDash &&
      mode === 'run' &&
      (arg === '--only' || arg.startsWith('--only='))
    ) {
      let val: string | undefined;
      if (arg === '--only') {
        i += 1;
        val = clean[i];
      } else {
        val = arg.slice('--only='.length);
      }
      if (val === undefined || val.startsWith('-')) {
        return fail(t(locale, '--only 缺少参数值', '--only requires a value'));
      }
      const parsed = parseOnlyDimensions(val, locale);
      if (parsed.error !== undefined) return fail(parsed.error);
      only = parsed.dims;
      continue;
    }
    if (
      !afterDash &&
      mode === 'run' &&
      (arg === '--diff' || arg.startsWith('--diff='))
    ) {
      const isInline = arg.startsWith('--diff=');
      let val: string | undefined;
      if (isInline) {
        val = arg.slice('--diff='.length);
      } else {
        i += 1;
        val = clean[i];
      }
      if (
        val === undefined ||
        val.length === 0 ||
        (!isInline && val.startsWith('-'))
      ) {
        return fail(
          t(
            locale,
            '--diff 缺少基线文件路径',
            '--diff requires a baseline file path',
          ),
        );
      }
      diffPath = val;
      continue;
    }
    if (!afterDash && mode === 'run') {
      const parsedRuntime = tryParseRuntimeFlag(
        arg,
        clean,
        i,
        locale,
        runtimeState,
      );
      if (parsedRuntime.matched) {
        if (parsedRuntime.error !== undefined) return fail(parsedRuntime.error);
        i = parsedRuntime.nextIndex;
        continue;
      }
    }
    if (!afterDash && arg.startsWith('-')) {
      return fail(t(locale, `未知参数: ${arg}`, `Unknown argument: ${arg}`));
    }
    if (targetDir === undefined && (afterDash || !arg.startsWith('-'))) {
      targetDir = arg;
      continue;
    }
    return fail(t(locale, `未知参数: ${arg}`, `Unknown argument: ${arg}`));
  }

  const finalizedRuntime = finalizeRuntimeOptions(runtimeState, only, locale);
  if (finalizedRuntime.error !== undefined) {
    return fail(finalizedRuntime.error);
  }
  const runtime = finalizedRuntime.runtime;

  return {
    wantVersion,
    wantHelp,
    strict,
    only,
    diffPath,
    ...(runtime !== undefined ? { runtime } : {}),
    targetDir,
  };
}

export async function runCli(argv: readonly string[]): Promise<number> {
  const subValueFlags = subcommandValueFlags(argv);
  const wantJsonRaw = peelJson(argv, subValueFlags).json;

  const baseResolved = resolveCliLocale({ toolName: TOOL_NAME });
  const baseLocale = baseResolved.locale;
  const stripped = stripLangArgs(argv, {
    fallbackLocale: baseLocale,
    systemLocale: baseResolved.system.locale,
    valueFlags: subValueFlags,
  });
  if (stripped.error !== undefined) {
    emitError(stripped.error, 'INVALID_ARGUMENT', wantJsonRaw);
    return 2;
  }

  const locale = resolveCliLocale({
    toolName: TOOL_NAME,
    flag: stripped.lang,
  }).locale;
  const peeled = peelJson(stripped.argv, subValueFlags);
  const json = peeled.json;
  const version = readPackageMeta(import.meta.url, locale).version;

  if (peeled.clean[0] === 'lang') {
    return runLangCommand({
      toolName: TOOL_NAME,
      binName: BIN,
      docsUrl: DOCS_URL,
      argv: peeled.clean.slice(1),
      flag: stripped.lang,
      supportsJson: true,
      json,
    });
  }
  if (peeled.clean[0] === 'update') {
    return await runSelfUpdate({
      binName: BIN,
      toolName: TOOL_NAME,
      docsUrl: DOCS_URL,
      entryMetaUrl: import.meta.url,
      argv: peeled.clean.slice(1),
      json,
      locale,
    });
  }
  if (peeled.clean[0] === 'uninstall') {
    return await runSelfUninstall({
      binName: BIN,
      toolName: TOOL_NAME,
      docsUrl: DOCS_URL,
      entryMetaUrl: import.meta.url,
      argv: peeled.clean.slice(1),
      json,
      locale,
    });
  }

  let mode: 'run' | 'doctor' = 'run';
  let startIdx = 0;
  if (peeled.clean[0] === 'doctor') {
    mode = 'doctor';
    startIdx = 1;
  } else if (peeled.clean[0] === 'run') {
    mode = 'run';
    startIdx = 1;
  }

  const parsed = parseRunOptions(peeled.clean, mode, startIdx, locale);
  if (parsed.error !== undefined) {
    emitError(parsed.error, 'INVALID_ARGUMENT', json);
    return 2;
  }

  if (parsed.wantVersion) {
    process.stdout.write(
      json
        ? `${JSON.stringify({ ok: true, version }, null, 2)}\n`
        : `${version}\n`,
    );
    return 0;
  }
  if (parsed.wantHelp) {
    const help = renderHelp(version, locale);
    if (json) {
      process.stdout.write(`${JSON.stringify({ ok: true, help }, null, 2)}\n`);
    } else {
      process.stdout.write(help.endsWith('\n') ? help : `${help}\n`);
    }
    return 0;
  }

  try {
    if (mode === 'doctor') {
      const report = diagnoseTaut({ targetDir: parsed.targetDir, locale });
      process.stdout.write(
        json
          ? `${JSON.stringify(report, null, 2)}\n`
          : renderDoctorHuman(report, locale),
      );
      return 0;
    }
    const report = runTaut({
      targetDir: parsed.targetDir,
      only: parsed.only,
      strict: parsed.strict,
      diffPath: parsed.diffPath,
      locale,
      ...(parsed.runtime !== undefined ? { runtime: parsed.runtime } : {}),
    });
    process.stdout.write(
      json
        ? `${JSON.stringify(report, null, 2)}\n`
        : renderReportHuman(report, locale),
    );
    return report.exitCode;
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    emitError(message, 'RUNTIME_ERROR', json);
    return 1;
  }
}

if (isCliEntry()) {
  process.exitCode = await runCli(process.argv.slice(2));
}

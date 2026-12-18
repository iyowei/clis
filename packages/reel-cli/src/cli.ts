/**
 * `@iyowei/reel-cli` 顶层 CLI 薄壳入口 (`@iyowei/reel` 领域引擎)。
 * 默认语言跟随操作系统 (`system`), 支持 `reel lang` 持久化与 `--lang <system|en|zh>` 单次覆盖。
 */
import { realpathSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { detectColorChannels, paintSgr } from '@iyowei/cli-tty';
import {
  readPackageMeta,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import {
  BUILTIN_THEMES,
  RESOLUTION_PRESETS,
  type ReelDeps,
  diagnoseReel,
  isReelError,
  renderReel,
} from '@iyowei/reel';

import { parseReelArgs, resolveReelValueFlags } from './args.ts';
import { renderHelpText } from './help.ts';
import {
  renderDoctorView,
  renderResultView,
  renderThemesView,
} from './render.ts';

const BIN = 'reel';
const TOOL_NAME = 'reel';
const DOCS_URL = 'https://github.com/iyowei/clis/tree/main/packages/reel-cli';

export interface ReelCliHooks {
  readonly cwd?: string;
  readonly deps?: ReelDeps;
  readonly out?: (line: string) => void;
  readonly err?: (line: string) => void;
  readonly colorChannels?: () => { stdout: boolean; stderr: boolean };
}

function emitError(
  message: string,
  code: string,
  json: boolean,
  stderrColor: boolean,
  errOut: (line: string) => void,
): void {
  const safeMsg = sanitizeCliText(message);
  if (json) {
    errOut(JSON.stringify({ ok: false, error: { code, message: safeMsg } }));
    return;
  }
  errOut(stderrColor ? `${paintSgr('✗', '1;31', true)} ${safeMsg}` : safeMsg);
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

export async function runCli(
  argv: readonly string[],
  hooks: ReelCliHooks = {},
): Promise<number> {
  const out =
    hooks.out ?? ((line: string) => process.stdout.write(`${line}\n`));
  const errOut =
    hooks.err ?? ((line: string) => process.stderr.write(`${line}\n`));
  const colors = hooks.colorChannels
    ? hooks.colorChannels()
    : detectColorChannels();

  const subValueFlags = resolveReelValueFlags(argv);
  const wantJsonRaw = peelJson(argv, subValueFlags).json;

  const baseResolved = resolveCliLocale({ toolName: TOOL_NAME });
  const stripped = stripLangArgs(argv, {
    fallbackLocale: baseResolved.locale,
    systemLocale: baseResolved.system.locale,
    valueFlags: subValueFlags,
  });
  if (stripped.error !== undefined) {
    emitError(
      stripped.error,
      'INVALID_ARGUMENT',
      wantJsonRaw,
      colors.stderr,
      errOut,
    );
    return 1;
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

  const cwd = hooks.cwd ?? process.cwd();

  try {
    const parsed = parseReelArgs(peeled.clean, locale);

    if (parsed.kind === 'version') {
      out(json ? JSON.stringify({ ok: true, version }, null, 2) : version);
      return 0;
    }

    if (parsed.kind === 'help') {
      const help = renderHelpText(
        version,
        json ? false : colors.stdout,
        locale,
      );
      out(json ? JSON.stringify({ ok: true, help }, null, 2) : help);
      return 0;
    }

    if (parsed.kind === 'doctor') {
      const report = diagnoseReel({ cwd, locale }, hooks.deps);
      out(
        json
          ? JSON.stringify(report, null, 2)
          : renderDoctorView(report, colors.stdout, locale),
      );
      return report.ok ? 0 : 1;
    }

    if (parsed.kind === 'themes') {
      out(
        json
          ? JSON.stringify(
              {
                ok: true,
                themes: BUILTIN_THEMES,
                resolutions: RESOLUTION_PRESETS,
              },
              null,
              2,
            )
          : renderThemesView(colors.stdout, locale),
      );
      return 0;
    }

    const result = renderReel(
      {
        ...(parsed.tapeFile !== undefined ? { tapeFile: parsed.tapeFile } : {}),
        ...(parsed.commands.length > 0 ? { commands: parsed.commands } : {}),
        ...(parsed.setup.length > 0 ? { setup: parsed.setup } : {}),
        ...(parsed.teardown.length > 0 ? { teardown: parsed.teardown } : {}),
        ...(parsed.outputs.length > 0 ? { outputs: parsed.outputs } : {}),
        ...(parsed.resolution !== undefined
          ? { resolution: parsed.resolution }
          : {}),
        ...(parsed.fps !== undefined ? { fps: parsed.fps } : {}),
        ...(parsed.chrome !== undefined ? { chrome: parsed.chrome } : {}),
        shadow: parsed.shadow,
        ...(parsed.theme !== undefined ? { theme: parsed.theme } : {}),
        ...(parsed.backdropColor !== undefined
          ? { backdropColor: parsed.backdropColor }
          : {}),
        ...(parsed.fontFamily !== undefined
          ? { fontFamily: parsed.fontFamily }
          : {}),
        ...(parsed.fontSize !== undefined ? { fontSize: parsed.fontSize } : {}),
        ...(parsed.shell !== undefined ? { shell: parsed.shell } : {}),
        ...(parsed.prompt !== undefined ? { prompt: parsed.prompt } : {}),
        ...(parsed.sleep !== undefined ? { sleep: parsed.sleep } : {}),
        ...(parsed.endSleep !== undefined ? { endSleep: parsed.endSleep } : {}),
        ...(parsed.typingSpeed !== undefined
          ? { typingSpeed: parsed.typingSpeed }
          : {}),
        ...(parsed.cursorBlink !== undefined
          ? { cursorBlink: parsed.cursorBlink }
          : {}),
        ...(parsed.crf !== undefined ? { crf: parsed.crf } : {}),
        ...(parsed.preset !== undefined ? { preset: parsed.preset } : {}),
        ...(Object.keys(parsed.env).length > 0 ? { env: parsed.env } : {}),
        ...(parsed.demoLocale !== undefined
          ? { demoLocale: parsed.demoLocale }
          : {}),
        overwrite: parsed.overwrite,
        dryRun: parsed.dryRun,
        keepTemp: parsed.keepTemp,
        cwd,
        locale,
      },
      hooks.deps,
    );

    out(
      json
        ? JSON.stringify({ ok: true, ...result }, null, 2)
        : renderResultView(result, colors.stdout, locale),
    );
    return 0;
  } catch (err) {
    if (isReelError(err)) {
      emitError(err.message, err.code, json, colors.stderr, errOut);
      return 1;
    }
    const msg =
      err instanceof Error
        ? err.message
        : t(locale, '发生未知错误', 'Unexpected error');
    emitError(msg, 'UNEXPECTED_ERROR', json, colors.stderr, errOut);
    return 1;
  }
}

if (isCliEntry()) {
  process.exitCode = await runCli(process.argv.slice(2));
}

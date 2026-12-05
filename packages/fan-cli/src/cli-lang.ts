/**
 * `@iyowei/fan-cli` `lang` 子命令编排 (`--json` 与交互看板双通道)。
 */
import { realpathSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type Locale,
  formatLangHelp,
  parseLangPreference,
  resolveCliLocale,
  runLangCommand,
  stripLangArgs,
  t,
  writePersistedLang,
} from '@iyowei/cli-i18n';
import { type FanStateStore, getEnvSourcedStatePath } from '@iyowei/fan';

import type { CliOptions } from './args.ts';

/** 一次解析 fan 当前生效语言与操作系统原始系统语言 (兼顾单测显式 locale 覆盖) */
export function resolveFanLocaleContext(
  deps: {
    locale?: Locale;
    homedir?: string;
    platform?: NodeJS.Platform;
  },
  env: Record<string, string | undefined>,
  flag?: 'system' | 'en' | 'zh',
): { locale: Locale; systemLocale: Locale } {
  if (deps.locale !== undefined) {
    return { locale: deps.locale, systemLocale: deps.locale };
  }
  const r = resolveCliLocale({
    toolName: 'fan',
    flag,
    env,
    homedir: deps.homedir,
    platform: deps.platform,
  });
  return { locale: r.locale, systemLocale: r.system.locale };
}

/** 构造守护操作路径选项: 环境变量来源 stateStore 透传为 FAN_STATE_PATH 以保留特权路径拒止 */
export function resolveDaemonStateOption(
  stateStore: FanStateStore | undefined,
  env: Record<string, string | undefined>,
):
  | { env: Record<string, string | undefined> }
  | { statePath: string }
  | Record<string, never> {
  if (stateStore === undefined) return {};
  const envStatePath = getEnvSourcedStatePath(stateStore);
  return envStatePath !== undefined
    ? { env: { ...env, FAN_STATE_PATH: envStatePath } }
    : { statePath: stateStore.path };
}

export interface LangSubcommandContext {
  options: CliOptions;
  locale: Locale;
  systemLocale?: Locale;
  homedir?: string;
  platform?: NodeJS.Platform;
  docsUrl?: string;
  env: Record<string, string | undefined>;
  color: { stdout: boolean; stderr: boolean };
  out: (line: string) => void;
  err: (line: string) => void;
  emitJsonError: (code: string, msg: string) => void;
}

function wrapLangUsageError(message: string, locale: Locale): string {
  return t(
    locale,
    `参数错误: ${message} (用 fan lang --help 查看用法)`,
    `Invalid argument: ${message} (run 'fan lang --help' for usage)`,
  );
}

export function handleLangSubcommand(
  ctx: LangSubcommandContext,
): Promise<number> | number {
  const { options, locale, systemLocale, env, color, out, emitJsonError } = ctx;
  const langStripped = stripLangArgs(options.langArgs ?? [], {
    fallbackLocale: locale,
    systemLocale,
  });
  if (langStripped.error !== undefined) {
    let errLocale: Locale = locale;
    if (langStripped.lang === 'en' || langStripped.lang === 'zh') {
      errLocale = langStripped.lang;
    } else if (langStripped.lang === 'system' && systemLocale !== undefined) {
      errLocale = systemLocale;
    }
    emitJsonError(
      'INVALID_ARGUMENT',
      wrapLangUsageError(langStripped.error, errLocale),
    );
    return 1;
  }
  const current = resolveCliLocale({
    toolName: 'fan',
    flag: langStripped.lang ?? options.lang,
    env,
    homedir: ctx.homedir,
    platform: ctx.platform,
  });

  let isHelp = false;
  let afterDashDash = false;
  const positionals: string[] = [];
  for (const tok of langStripped.argv) {
    if (!afterDashDash && tok === '--') {
      afterDashDash = true;
      continue;
    }
    if (!afterDashDash && (tok === '--help' || tok === '-h')) {
      isHelp = true;
      continue;
    }
    if (!afterDashDash && tok.startsWith('-')) {
      emitJsonError(
        'INVALID_ARGUMENT',
        wrapLangUsageError(
          t(current.locale, `未知选项: ${tok}`, `Unknown option: ${tok}`),
          current.locale,
        ),
      );
      return 1;
    }
    positionals.push(tok);
  }

  if (!isHelp && positionals.length > 1) {
    emitJsonError(
      'INVALID_ARGUMENT',
      wrapLangUsageError(
        t(
          current.locale,
          '子命令 lang 至多接受 1 个参数 (用法: fan lang [system|en|zh])',
          "Too many arguments for 'lang' (usage: fan lang [system|en|zh])",
        ),
        current.locale,
      ),
    );
    return 1;
  }
  if (isHelp && positionals.length > 0) {
    emitJsonError(
      'INVALID_ARGUMENT',
      wrapLangUsageError(
        t(
          current.locale,
          `多余的参数: ${positionals[0]!}`,
          `Unexpected argument: ${positionals[0]!}`,
        ),
        current.locale,
      ),
    );
    return 1;
  }
  if (
    !isHelp &&
    positionals.length === 1 &&
    parseLangPreference(positionals[0]!) === null
  ) {
    emitJsonError(
      'INVALID_ARGUMENT',
      wrapLangUsageError(
        t(
          current.locale,
          `不支持的语言选项 "${positionals[0]!}" (可选值: system | en | zh)`,
          `Unsupported language "${positionals[0]!}" (expected: system | en | zh)`,
        ),
        current.locale,
      ),
    );
    return 1;
  }
  const args = isHelp ? ['--help'] : positionals;

  if (!options.json) {
    return runLangCommand({
      toolName: 'fan',
      binName: 'fan',
      argv: args,
      flag: langStripped.lang,
      supportsJson: true,
      docsUrl: ctx.docsUrl,
      color,
      env,
      homedir: ctx.homedir,
      platform: ctx.platform,
      out,
      err: ctx.err,
    });
  }

  if (isHelp) {
    out(
      JSON.stringify(
        {
          ok: true,
          help: formatLangHelp({
            binName: 'fan',
            envVarName: current.envVarName,
            configPath: current.configPath,
            locale: current.locale,
            color: false,
            homedir: ctx.homedir,
            supportsJson: true,
            docsUrl: ctx.docsUrl,
          }),
        },
        null,
        2,
      ),
    );
    return 0;
  }
  if (args.length === 1) {
    const target = parseLangPreference(args[0]!)!;
    try {
      writePersistedLang(current.configPath, target);
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      emitJsonError(
        'CONFIG_WRITE_FAILED',
        t(
          current.locale,
          `写入语言配置失败 (${current.configPath}): ${msg}`,
          `Failed to save language preference (${current.configPath}): ${msg}`,
        ),
      );
      return 1;
    }
    const updated = resolveCliLocale({
      toolName: 'fan',
      flag: langStripped.lang ?? options.lang,
      env,
      homedir: ctx.homedir,
      platform: ctx.platform,
    });
    out(
      JSON.stringify(
        {
          ok: true,
          updated: true,
          tool: 'fan',
          savedPreference: target,
          ...updated,
        },
        null,
        2,
      ),
    );
    return 0;
  }
  out(JSON.stringify({ ok: true, tool: 'fan', ...current }, null, 2));
  return 0;
}

/** 仅允许交互式 TTY 下的 `fan update` 拉起的 `fan persist sync --json` 豁免 `sudo -n` */
export function shouldForceNonInteractive(
  options: CliOptions,
  env: Record<string, string | undefined>,
  stdinIsTTY: boolean = Boolean(process.stdin.isTTY),
): boolean {
  const allowInteractiveSync =
    stdinIsTTY &&
    options.command === 'persist' &&
    options.persistAction === 'sync' &&
    env.FAN_ALLOW_INTERACTIVE_ELEVATION === '1';
  return options.json && !allowInteractiveSync;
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
    // ignore realpath failures
  }
  const clean =
    process.platform === 'win32' ? stripWin32ExtendedPrefix(abs) : abs;
  return process.platform === 'win32' ? clean.toLowerCase() : clean;
}

/** 跨 Bun / Node 双运行时判断当前模块是否作为 CLI 入口直接或经 bin/fan.mjs 启动 */
export function isFanCliEntry(metaUrl: string): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(metaUrl, {
    windows: process.platform === 'win32',
  });
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', 'fan.mjs');
  const invoked = normalizeEntryPath(entryArg);
  return (
    invoked === normalizeEntryPath(selfPath) ||
    invoked === normalizeEntryPath(launcherPath)
  );
}

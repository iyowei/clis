/**
 * `@iyowei/fan-cli` `lang` 子命令编排 (`--json` 与交互看板双通道)。
 */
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

import type { CliOptions } from './args.ts';

export interface LangSubcommandContext {
  options: CliOptions;
  locale: Locale;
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
  const { options, locale, env, color, out, emitJsonError } = ctx;
  const langStripped = stripLangArgs(options.langArgs ?? [], {
    fallbackLocale: locale,
  });
  if (langStripped.error !== undefined) {
    emitJsonError(
      'INVALID_ARGUMENT',
      wrapLangUsageError(langStripped.error, locale),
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
      env: {
        ...env,
        [current.envVarName]: undefined,
        CLIS_LANG: undefined,
      },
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

/**
 * redd CLI 纯参数解析模块 (支持中英双语错误提示, 供 `cli.ts` 与单元测试消费)。
 */
import {
  type LangPreference,
  type Locale,
  parseLangPreference,
  scopeValueFlagsForSubcommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import { ConfigError, type RotateMode } from '@iyowei/redd';

/** CLI 参数解析错误 (JSON 错误码统一收口为 `INVALID_ARGUMENT`) */
export class CliArgError extends ConfigError {
  constructor(message: string) {
    super(message);
    this.name = 'CliArgError';
  }
}

export interface CliFlags {
  manifestPath?: string;
  outDir?: string;
  local: boolean;
  globalOnly: boolean;
  rotate: RotateMode;
  bootstrap: boolean;
  newFingerprint: boolean;
  dryRun: boolean;
  json: boolean;
  wizard: boolean;
  initSchema: boolean;
  list: boolean;
  lang?: LangPreference;
  langSubcommand?: boolean;
  langArgs?: string[];
  update: boolean;
  updateArgs?: string[];
  uninstall: boolean;
  uninstallArgs?: string[];
  help: boolean;
  version: boolean;
}

function failArg(locale: Locale, zh: string, en: string): never {
  throw new CliArgError(t(locale, zh, en));
}

const takeFlagValue = (
  argv: string[],
  index: number,
  flag: string,
  locale: Locale,
): string => {
  const next = argv[index + 1];
  if (next === undefined || next.trim() === '' || next.startsWith('-')) {
    failArg(
      locale,
      `参数 ${flag} 缺少取值 (正确用法: ${flag} <路径>), 请运行 redd --help 查看说明`,
      `Option ${flag} requires a value (usage: ${flag} <path>); run 'redd --help' for details`,
    );
  }
  return next;
};

const takeInlineValue = (
  arg: string,
  prefix: string,
  locale: Locale,
): string => {
  const val = arg.slice(prefix.length);
  if (val.trim() === '') {
    failArg(
      locale,
      `参数 ${prefix.slice(0, -1)} 缺少取值`,
      `Option ${prefix.slice(0, -1)} requires a value`,
    );
  }
  return val;
};

const assignManifestPath = (
  flags: CliFlags,
  token: string,
  source: string,
  locale: Locale,
): void => {
  if (token.trim() === '') {
    failArg(
      locale,
      `${source} 不能为空字符串, 请提供有效的 JSON 清单路径`,
      `${source} cannot be empty; provide a valid JSON manifest path`,
    );
  }
  if (flags.manifestPath !== undefined) {
    failArg(
      locale,
      `重复指定配置文件路径「${token}」(已指定「${flags.manifestPath}」), 请仅指定一份清单或运行 redd --help 查看用法`,
      `Duplicate manifest path '${token}' (already set to '${flags.manifestPath}'); specify only one manifest`,
    );
  }
  flags.manifestPath = token;
};

const hasGenerateFlags = (flags: CliFlags): boolean =>
  flags.dryRun ||
  flags.outDir !== undefined ||
  flags.rotate !== 'none' ||
  flags.bootstrap ||
  flags.newFingerprint;

const hasDomainFlag = (flags: CliFlags): boolean =>
  flags.local ||
  flags.globalOnly ||
  flags.dryRun ||
  flags.wizard ||
  flags.initSchema ||
  flags.list ||
  flags.bootstrap ||
  flags.newFingerprint ||
  flags.rotate !== 'none' ||
  flags.manifestPath !== undefined ||
  flags.outDir !== undefined;

const validateExclusiveModes = (flags: CliFlags, locale: Locale): void => {
  const gen = hasGenerateFlags(flags);
  if (flags.bootstrap && flags.rotate !== 'none') {
    failArg(
      locale,
      '--bootstrap 仅用于尚未首次部署的实例重新生成初始凭据, 不能与 --rotate / --rotate-all 同时使用',
      '--bootstrap is only for re-emitting initial bundles before first deployment and cannot be combined with --rotate or --rotate-all',
    );
  }
  if (flags.local && flags.globalOnly) {
    failArg(
      locale,
      '--local 与 --global-only 为互斥选项, 请择一使用',
      '--local and --global-only are mutually exclusive; choose one',
    );
  }
  if (flags.initSchema && flags.wizard) {
    failArg(
      locale,
      'init 与 wizard 为互斥子命令, 请分别执行 redd init 或 redd wizard',
      "'init' and 'wizard' are mutually exclusive; run 'redd init' or 'redd wizard' separately",
    );
  }
  if (flags.initSchema && flags.manifestPath !== undefined) {
    failArg(
      locale,
      `init 子命令仅用于导出参考模板, 不能与清单路径「${flags.manifestPath}」同时使用`,
      `'init' exports starter templates and cannot be combined with manifest path '${flags.manifestPath}'`,
    );
  }
  if (flags.initSchema && gen) {
    failArg(
      locale,
      'init 子命令会直接导出 schema/参考清单, 不支持与 --dry-run / --out / --rotate / --bootstrap / --new-fingerprint 组合使用',
      "'init' cannot be combined with --dry-run, --out, --rotate, --bootstrap, or --new-fingerprint",
    );
  }
  if (flags.list && (flags.wizard || flags.initSchema)) {
    failArg(
      locale,
      'list 与 init / wizard 为互斥子命令, 请分别执行',
      "'list' cannot be combined with 'init' or 'wizard'; run them separately",
    );
  }
  if (
    flags.list &&
    (flags.globalOnly || flags.manifestPath !== undefined || gen)
  ) {
    failArg(
      locale,
      'list 子命令仅用于查看全局索引或当前目录清单, 不支持与 --global-only / 清单路径 / --dry-run / --out / --rotate / --bootstrap / --new-fingerprint 组合使用',
      "'list' only inspects inventory and cannot be combined with --global-only, a manifest path, --dry-run, --out, --rotate, --bootstrap, or --new-fingerprint",
    );
  }
};

const parseRequiredLang = (
  raw: string | undefined,
  locale: Locale,
): LangPreference => {
  if (raw === undefined || raw.trim() === '' || raw.startsWith('-')) {
    failArg(
      locale,
      '参数 --lang 缺少取值 (可选值: system | en | zh)',
      'Option --lang requires a value (expected: system | en | zh)',
    );
  }
  const parsed = parseLangPreference(raw);
  if (parsed === null) {
    failArg(
      locale,
      `参数 --lang 不支持 "${raw}" (可选值: system | en | zh)`,
      `Invalid --lang value "${raw}" (expected: system | en | zh)`,
    );
  }
  return parsed;
};

const extractLeadingLang = (
  argv: string[],
  locale: Locale,
): { rest: string[]; lang?: LangPreference; json: boolean } => {
  let i = 0;
  let lang: LangPreference | undefined;
  let json = false;
  while (i < argv.length) {
    const arg = argv[i]!;
    if (arg === '--json') {
      json = true;
      i += 1;
      continue;
    }
    if (arg === '--lang') {
      lang = parseRequiredLang(argv[i + 1], locale);
      i += 2;
      continue;
    }
    if (arg.startsWith('--lang=')) {
      lang = parseRequiredLang(takeInlineValue(arg, '--lang=', locale), locale);
      i += 1;
      continue;
    }
    break;
  }
  return { rest: argv.slice(i), json, ...(lang !== undefined ? { lang } : {}) };
};

const peelJsonFromSubArgs = (
  args: string[],
  leadingJson: boolean,
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } => {
  let json = leadingJson;
  let afterDash = false;
  let expectValue = false;
  const clean: string[] = [];
  for (let i = 0; i < args.length; i += 1) {
    const tok = args[i]!;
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
      if (!tok.startsWith('-')) {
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
};

const tryApplyLeadingSubcommand = (
  leading: { rest: string[]; lang?: LangPreference; json: boolean },
  flags: CliFlags,
): boolean => {
  const head = leading.rest[0];
  if (head !== 'update' && head !== 'uninstall' && head !== 'lang') {
    return false;
  }
  let valueFlags: ReadonlySet<string>;
  if (head === 'update') {
    valueFlags = new Set([...UPDATE_VALUE_FLAGS, '--lang']);
  } else if (head === 'uninstall') {
    valueFlags = new Set([...UNINSTALL_VALUE_FLAGS, '--lang']);
  } else {
    valueFlags = new Set(['--lang']);
  }
  const peeled = peelJsonFromSubArgs(
    leading.rest.slice(1),
    leading.json,
    valueFlags,
  );
  flags.json = peeled.json;
  if (head === 'update') {
    flags.update = true;
    flags.updateArgs = peeled.clean;
  } else if (head === 'uninstall') {
    flags.uninstall = true;
    flags.uninstallArgs = peeled.clean;
  } else {
    flags.langSubcommand = true;
    flags.langArgs = peeled.clean;
  }
  if (leading.lang !== undefined) flags.lang = leading.lang;
  return true;
};

export const parseCliArgs = (
  argv: string[],
  rawLocale: Locale = 'zh',
  systemLocale?: Locale,
): CliFlags => {
  const preValueFlags = scopeValueFlagsForSubcommand(argv, {
    rootFlags: ['-c', '--config', '-o', '--out'],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
  });
  const preLang = stripLangArgs(argv, {
    fallbackLocale: rawLocale,
    systemLocale,
    valueFlags: preValueFlags,
  }).lang;
  let locale: Locale = rawLocale;
  if (preLang === 'en' || preLang === 'zh') locale = preLang;
  else if (preLang === 'system' && systemLocale !== undefined) {
    locale = systemLocale;
  }
  const flags: CliFlags = {
    local: false,
    globalOnly: false,
    rotate: 'none',
    bootstrap: false,
    newFingerprint: false,
    dryRun: false,
    json: false,
    wizard: false,
    initSchema: false,
    list: false,
    update: false,
    uninstall: false,
    help: false,
    version: false,
  };

  const leading = extractLeadingLang(argv, locale);
  if (tryApplyLeadingSubcommand(leading, flags)) return flags;

  const dashIdx = argv.indexOf('--');
  const preDashArgs = dashIdx === -1 ? argv : argv.slice(0, dashIdx);
  const hasHelpFlag =
    preDashArgs.includes('--help') || preDashArgs.includes('-h');

  let afterDash = false;
  let i = 0;

  while (i < argv.length) {
    const arg = argv[i]!;
    if (afterDash) {
      assignManifestPath(
        flags,
        arg,
        t(locale, '位置参数', 'Positional argument'),
        locale,
      );
      i += 1;
      continue;
    }
    if (arg === '--') {
      afterDash = true;
      i += 1;
      continue;
    }
    if (arg === 'update' || arg === 'uninstall' || arg === 'lang') {
      if (hasHelpFlag && !hasDomainFlag(flags)) {
        flags.help = true;
        i += 1;
        continue;
      }
      const usageMap: Record<'update' | 'uninstall' | 'lang', string> = {
        update:
          'redd update [--check | --force | --pm <name> | --registry <url> | --verbose]',
        uninstall: 'redd uninstall [--dry-run | --keep-config | --yes]',
        lang: 'redd lang [system|en|zh]',
      };
      failArg(
        locale,
        `${arg} 必须作为首个子命令使用 (正确用法: ${usageMap[arg]})`,
        `'${arg}' must be the first subcommand (usage: ${usageMap[arg]})`,
      );
    }
    if (arg === '--help' || arg === '-h') {
      flags.help = true;
    } else if (arg === '--version' || arg === '-V' || arg === '-v') {
      flags.version = true;
    } else if (arg === 'wizard' || arg === '--wizard' || arg === '-i') {
      flags.wizard = true;
    } else if (arg === 'init' || arg === '--init-schema') {
      flags.initSchema = true;
    } else if (arg === 'list' || arg === 'ls') {
      flags.list = true;
    } else if (arg === '--dry-run') {
      flags.dryRun = true;
    } else if (arg === '--local') {
      flags.local = true;
    } else if (arg === '--global-only') {
      flags.globalOnly = true;
    } else if (arg === '--json') {
      flags.json = true;
    } else if (arg === '--bootstrap') {
      flags.bootstrap = true;
    } else if (arg === '--new-fingerprint') {
      flags.newFingerprint = true;
    } else if (arg === '--rotate-all') {
      flags.rotate = 'all';
    } else if (arg === '--rotate') {
      if (flags.rotate !== 'all') flags.rotate = 'apps';
    } else if (arg === '--lang') {
      flags.lang = parseRequiredLang(argv[i + 1], locale);
      i += 1;
    } else if (arg.startsWith('--lang=')) {
      flags.lang = parseRequiredLang(
        takeInlineValue(arg, '--lang=', locale),
        locale,
      );
    } else if (arg === '-c' || arg === '--config') {
      assignManifestPath(
        flags,
        takeFlagValue(argv, i, arg, locale),
        arg,
        locale,
      );
      i += 1;
    } else if (arg.startsWith('--config=')) {
      assignManifestPath(
        flags,
        takeInlineValue(arg, '--config=', locale),
        '--config',
        locale,
      );
    } else if (arg === '-o' || arg === '--out') {
      flags.outDir = takeFlagValue(argv, i, arg, locale);
      i += 1;
    } else if (arg.startsWith('--out=')) {
      flags.outDir = takeInlineValue(arg, '--out=', locale);
    } else if (arg.startsWith('-')) {
      throw new CliArgError(
        t(
          locale,
          `未知选项「${arg}」, 请运行 redd --help 查看支持的命令与参数`,
          `Unknown option '${arg}'; run 'redd --help' for supported commands and flags`,
        ),
      );
    } else {
      assignManifestPath(
        flags,
        arg,
        t(locale, '位置参数', 'Positional argument'),
        locale,
      );
    }
    i += 1;
  }

  validateExclusiveModes(flags, locale);
  return flags;
};

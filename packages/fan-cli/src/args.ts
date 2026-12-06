/**
 * `@iyowei/fan-cli` 纯参数解析模块 (零 IO, 支持中英双语错误文案):
 * 支持 `status` / `set <speed>` / `max` / `min` / `auto` / `boost [start [full]|default]` / `apply` /
 * `persist [status|install|sync|uninstall]` / `lang [system|en|zh]` / `update` / `uninstall` 子命令,
 * 以及 `--fan` / `--fixed` / `--once` / `--no-save` / `--json` / `-w` / `--lang` / `-V` / `-h`。
 */
import {
  type LangPreference,
  type Locale,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';

import {
  type FanSubcommand,
  consumeLangOption,
  isFlagToken,
  parseFanIndexValue,
  parseWatchInterval,
  peelPassthroughRest,
  unexpectedTokenMessage,
  validateCommandConstraints,
} from './args-hints.ts';
import { resolveFanValueFlags } from './cli-errors.ts';
import {
  ALL_SUBCOMMANDS,
  NATIVE_SUBCOMMANDS,
  SUBCOMMAND_SPECS,
  isPassthroughSubcommand,
} from './command-spec.ts';

export type { FanSubcommand };
export { ALL_SUBCOMMANDS, NATIVE_SUBCOMMANDS as SUBCOMMANDS, SUBCOMMAND_SPECS };

export type PersistAction = 'status' | 'install' | 'sync' | 'uninstall';

export interface CliOptions {
  command: FanSubcommand;
  speed?: string;
  boostTemp?: string;
  boostFullTemp?: string;
  persistAction?: PersistAction;
  fanIndex?: number;
  fixed: boolean;
  once: boolean;
  json: boolean;
  watchSeconds?: number;
  lang?: LangPreference;
  langArgs?: string[];
  updateArgs?: string[];
  uninstallArgs?: string[];
  help: boolean;
  version: boolean;
}

export type ParseResult =
  { ok: true; options: CliOptions } | { ok: false; message: string };

const PERSIST_ACTIONS: ReadonlySet<string> = new Set([
  'status',
  'install',
  'sync',
  'uninstall',
]);

function parseEarlyPassthrough(
  argv: readonly string[],
  locale: Locale,
): ParseResult | null {
  let lang: LangPreference | undefined;
  let json = false;
  let help = false;
  let version = false;
  let afterRootDash = false;
  let i = 0;

  while (i < argv.length) {
    const arg = argv[i]!;
    if (arg === '--') {
      afterRootDash = true;
      i += 1;
      break;
    }
    if (arg === '-h' || arg === '--help') {
      help = true;
      i += 1;
      continue;
    }
    if (arg === '-V' || arg === '--version') {
      version = true;
      i += 1;
      continue;
    }
    if (arg === '--json') {
      json = true;
      i += 1;
      continue;
    }
    const langTok = consumeLangOption(argv, i, locale);
    if (langTok.matched) {
      if (!langTok.ok) return { ok: false, message: langTok.message };
      if ('missing' in langTok) return null;
      lang = langTok.value;
      i = langTok.nextIndex;
      continue;
    }
    break;
  }

  const head = argv[i];
  if (!isPassthroughSubcommand(head)) return null;

  const peeled = peelPassthroughRest({
    rest: argv.slice(i + 1),
    passthroughValueFlags: SUBCOMMAND_SPECS[head].passthroughValueFlags,
    afterRootDash,
    initialJson: json,
    initialLang: lang,
    locale,
  });
  if (!peeled.ok) return peeled;
  const { forwarded, subVersionTok } = peeled;
  json = peeled.json;
  lang = peeled.lang;
  const effLocale: Locale = lang === 'en' || lang === 'zh' ? lang : locale;
  if (version && forwarded.length > 0) {
    return {
      ok: false,
      message: t(
        effLocale,
        `多余的参数: ${forwarded[0]}`,
        `Unexpected argument: ${forwarded[0]}`,
      ),
    };
  }
  if (subVersionTok !== null) {
    if (forwarded.length === 0 && !afterRootDash) {
      version = true;
    } else {
      forwarded.push(subVersionTok);
    }
  }
  if (afterRootDash && forwarded[0] !== '--') {
    forwarded.unshift('--');
  }
  if (help && !afterRootDash) {
    forwarded.unshift('--help');
  }
  if (lang !== undefined) {
    forwarded.unshift('--lang', lang);
  }

  if (head === 'update' || head === 'uninstall') {
    const key = head === 'update' ? 'updateArgs' : 'uninstallArgs';
    return {
      ok: true,
      options: {
        command: head,
        fixed: false,
        once: false,
        json,
        ...(lang !== undefined ? { lang } : {}),
        [key]: forwarded,
        help: false,
        version,
      },
    };
  }
  return {
    ok: true,
    options: {
      command: 'lang',
      fixed: false,
      once: false,
      json,
      ...(lang !== undefined ? { lang } : {}),
      langArgs: forwarded,
      help: false,
      version,
    },
  };
}

interface PositionalParseState {
  command: FanSubcommand | undefined;
  speed: string | undefined;
  boostTemp: string | undefined;
  boostFullTemp: string | undefined;
  persistAction: PersistAction | undefined;
}

function invalidWatchError(raw: string, locale: Locale): string {
  return t(
    locale,
    `无效的轮询间隔: ${raw} (支持 0.1–3600 秒, 如 -w 1 或 -w 1s)`,
    `Invalid watch interval: ${raw} (expected 0.1–3600 seconds, e.g. -w 1 or -w 1s)`,
  );
}

function consumePositionalToken(
  token: string,
  state: PositionalParseState,
  afterDashDash: boolean,
  locale: Locale,
): string | null {
  if (state.command === undefined && NATIVE_SUBCOMMANDS.has(token)) {
    state.command = token as FanSubcommand;
    return null;
  }
  const spec =
    state.command !== undefined ? SUBCOMMAND_SPECS[state.command] : undefined;
  const canTakeSpeed =
    afterDashDash || !token.startsWith('-') || /^-\d/.test(token);
  if (
    spec?.requiresSpeed === true &&
    state.speed === undefined &&
    canTakeSpeed
  ) {
    state.speed = token;
    return null;
  }
  if (spec?.acceptsBoostTemp === true && canTakeSpeed) {
    if (state.boostTemp === undefined) {
      state.boostTemp = token;
      return null;
    }
    if (state.boostFullTemp === undefined) {
      state.boostFullTemp = token;
      return null;
    }
  }
  const canTakePersist = afterDashDash || !token.startsWith('-');
  if (
    spec?.acceptsPersistAction === true &&
    state.persistAction === undefined &&
    canTakePersist
  ) {
    if (!PERSIST_ACTIONS.has(token)) {
      return t(
        locale,
        `persist 子命令不支持动作 ${token} (可选: status / install / sync / uninstall)`,
        `Unsupported 'persist' action "${token}" (expected: status | install | sync | uninstall)`,
      );
    }
    state.persistAction = token as PersistAction;
    return null;
  }
  return unexpectedTokenMessage(token, state.command, locale, afterDashDash);
}

function resolveFanPreLocale(
  argv: readonly string[],
  rawLocale: Locale,
  systemLocale?: Locale,
): Locale {
  const preLang = stripLangArgs(argv, {
    fallbackLocale: rawLocale,
    systemLocale,
    valueFlags: resolveFanValueFlags(argv),
  }).lang;
  if (preLang === 'en' || preLang === 'zh') return preLang;
  if (preLang === 'system' && systemLocale !== undefined) return systemLocale;
  return rawLocale;
}

/** 解析命令行参数为强类型 `CliOptions` */
export function parseArgs(
  argv: readonly string[],
  rawLocale: Locale = 'zh',
  systemLocale?: Locale,
): ParseResult {
  const locale = resolveFanPreLocale(argv, rawLocale, systemLocale);
  const early = parseEarlyPassthrough(argv, locale);
  if (early !== null) return early;

  const pos: PositionalParseState = {
    command: undefined,
    speed: undefined,
    boostTemp: undefined,
    boostFullTemp: undefined,
    persistAction: undefined,
  };
  let fanIndex: number | undefined;
  let fixed = false;
  let once = false;
  let json = false;
  let watchSeconds: number | undefined;
  let lang: LangPreference | undefined;
  let help = false;
  let version = false;
  const dashIdx = argv.indexOf('--');
  const preDash = dashIdx === -1 ? argv : argv.slice(0, dashIdx);
  const hasHelpFlag = preDash.includes('-h') || preDash.includes('--help');

  let i = 0;
  while (i < argv.length) {
    const arg = argv[i]!;
    if (arg === '-h' || arg === '--help') {
      help = true;
    } else if (arg === '-V' || arg === '--version') {
      version = true;
    } else if (arg === '--fixed') {
      fixed = true;
    } else if (arg === '--once' || arg === '--no-save') {
      once = true;
    } else if (arg === '--json') {
      json = true;
    } else if (arg === '--lang' || arg.startsWith('--lang=')) {
      const langTok = consumeLangOption(argv, i, locale);
      if (langTok.matched) {
        if (!langTok.ok) return { ok: false, message: langTok.message };
        if ('missing' in langTok) {
          return {
            ok: false,
            message: t(
              locale,
              '参数 --lang 缺少取值 (可选值: system | en | zh)',
              'Option --lang requires a value (expected: system | en | zh)',
            ),
          };
        }
        lang = langTok.value;
        i = langTok.nextIndex;
        continue;
      }
    } else if (arg === '--fan') {
      const next = argv[i + 1];
      if (
        next === undefined ||
        next === '' ||
        (next.startsWith('-') && !/^-\d/.test(next))
      ) {
        return {
          ok: false,
          message: t(
            locale,
            '参数 --fan 缺少风扇编号 (例如 --fan 0)',
            'Option --fan requires a fan index (e.g. --fan 0)',
          ),
        };
      }
      const res = parseFanIndexValue(next, locale);
      if (!res.ok) return res;
      fanIndex = res.value;
      i += 2;
      continue;
    } else if (arg.startsWith('--fan=')) {
      const res = parseFanIndexValue(arg.slice('--fan='.length), locale);
      if (!res.ok) return res;
      fanIndex = res.value;
    } else if (arg === '--') {
      for (let restIdx = i + 1; restIdx < argv.length; restIdx += 1) {
        const err = consumePositionalToken(argv[restIdx]!, pos, true, locale);
        if (err !== null) return { ok: false, message: err };
      }
      break;
    } else if (arg === '-w' || arg === '--watch') {
      const next = argv[i + 1];
      const looksLikeOption =
        next !== undefined && next.startsWith('-') && !/^-\d/.test(next);
      if (
        next !== undefined &&
        !NATIVE_SUBCOMMANDS.has(next) &&
        !isPassthroughSubcommand(next) &&
        !looksLikeOption &&
        !isFlagToken(next)
      ) {
        const parsedWatch = parseWatchInterval(next);
        if (parsedWatch !== null) {
          watchSeconds = parsedWatch;
          i += 2;
          continue;
        }
        return { ok: false, message: invalidWatchError(next, locale) };
      }
      watchSeconds = 1.0;
    } else if (arg.startsWith('--watch=')) {
      const raw = arg.slice('--watch='.length);
      const parsed = parseWatchInterval(raw);
      if (parsed === null) {
        return { ok: false, message: invalidWatchError(raw, locale) };
      }
      watchSeconds = parsed;
    } else if (
      isPassthroughSubcommand(arg) &&
      !(
        hasHelpFlag &&
        !fixed &&
        !once &&
        fanIndex === undefined &&
        watchSeconds === undefined &&
        pos.command === undefined
      ) &&
      !(
        pos.command === 'persist' &&
        arg === 'uninstall' &&
        pos.persistAction === undefined
      )
    ) {
      let message: string;
      if (arg === 'update') {
        message = t(
          locale,
          'update 必须作为首个子命令使用 (用法: fan update [--check])',
          "'update' must be the first subcommand (usage: fan update [--check])",
        );
      } else if (arg === 'uninstall') {
        message = t(
          locale,
          'uninstall 必须作为首个子命令使用 (用法: fan uninstall [--dry-run])',
          "'uninstall' must be the first subcommand (usage: fan uninstall [--dry-run])",
        );
      } else {
        message = t(
          locale,
          'lang 必须作为首个子命令使用 (用法: fan lang [system|en|zh])',
          "'lang' must be the first subcommand (usage: fan lang [system|en|zh])",
        );
      }
      return { ok: false, message };
    } else if (
      !isPassthroughSubcommand(arg) ||
      (pos.command === 'persist' && arg === 'uninstall')
    ) {
      const err = consumePositionalToken(arg, pos, false, locale);
      if (err !== null) return { ok: false, message: err };
    }
    i += 1;
  }

  const resolvedCommand = pos.command ?? 'status';
  const persistAction =
    resolvedCommand === 'persist' && pos.persistAction === undefined
      ? 'status'
      : pos.persistAction;

  if (!help && !version) {
    const constraintErr = validateCommandConstraints({
      resolvedCommand,
      speed: pos.speed,
      watchSeconds,
      fixed,
      once,
      fanIndex,
      locale,
    });
    if (constraintErr !== null) return { ok: false, message: constraintErr };
  }

  return {
    ok: true,
    options: {
      command: resolvedCommand,
      speed: pos.speed,
      ...(pos.boostTemp !== undefined ? { boostTemp: pos.boostTemp } : {}),
      ...(pos.boostFullTemp !== undefined
        ? { boostFullTemp: pos.boostFullTemp }
        : {}),
      persistAction,
      fanIndex,
      fixed,
      once,
      json,
      watchSeconds,
      lang,
      help,
      version,
    },
  };
}

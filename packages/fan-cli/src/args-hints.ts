/**
 * `@iyowei/fan-cli` 参数约束校验与新手误操作引导辅助。
 */
import {
  type LangPreference,
  type Locale,
  parseLangPreference,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';

import {
  type FanSubcommand,
  type NativeOptionFlag,
  SUBCOMMAND_SPECS,
} from './command-spec.ts';

export type { FanSubcommand };

interface FlagConstraintRule {
  readonly flag: NativeOptionFlag;
  readonly isSet: (input: {
    fixed: boolean;
    watchSeconds: number | undefined;
    once: boolean;
    fanIndex: number | undefined;
  }) => boolean;
  readonly message: (cmd: FanSubcommand, locale: Locale) => string;
}

const FLAG_CONSTRAINTS: readonly FlagConstraintRule[] = [
  {
    flag: '--fixed',
    isSet: (i) => i.fixed,
    message: (_cmd, locale) =>
      t(
        locale,
        '--fixed 仅支持用于 set 或 min',
        '--fixed can only be used with set or min',
      ),
  },
  {
    flag: '--watch',
    isSet: (i) => i.watchSeconds !== undefined,
    message: (_cmd, locale) =>
      t(
        locale,
        '--watch 仅支持与 status 配合使用',
        '--watch can only be used with status',
      ),
  },
  {
    flag: '--once',
    isSet: (i) => i.once,
    message: (_cmd, locale) =>
      t(
        locale,
        '--once / --no-save 仅支持用于 set / max / min / auto',
        '--once / --no-save can only be used with set, max, min, or auto',
      ),
  },
  {
    flag: '--fan',
    isSet: (i) => i.fanIndex !== undefined,
    message: (cmd, locale) =>
      t(
        locale,
        `--fan 不适用于 ${cmd} 子命令`,
        `--fan cannot be used with '${cmd}'`,
      ),
  },
];

export function validateCommandConstraints(input: {
  resolvedCommand: FanSubcommand;
  speed: string | undefined;
  watchSeconds: number | undefined;
  fixed: boolean;
  once: boolean;
  fanIndex: number | undefined;
  locale: Locale;
}): string | null {
  const { resolvedCommand, speed, locale } = input;
  const spec = SUBCOMMAND_SPECS[resolvedCommand];
  if (spec.requiresSpeed === true && speed === undefined) {
    return t(
      locale,
      'set 子命令缺少目标转速 (例如 fan set 3000 或 fan set 60%)',
      "Missing target speed for 'set' (e.g. fan set 3000 or fan set 60%)",
    );
  }
  for (const rule of FLAG_CONSTRAINTS) {
    if (rule.isSet(input) && !spec.allowedFlags.has(rule.flag)) {
      return rule.message(resolvedCommand, locale);
    }
  }
  return null;
}

export function unexpectedTokenMessage(
  arg: string,
  command: FanSubcommand | undefined,
  locale: Locale,
  afterDashDash = false,
): string {
  if (!afterDashDash && arg.startsWith('-')) {
    return t(locale, `未知选项: ${arg}`, `Unknown option: ${arg}`);
  }
  if (command === undefined) {
    const lower = arg.toLowerCase();
    if (
      lower === 'stop' ||
      lower === 'reset' ||
      lower === 'off' ||
      lower === 'default' ||
      lower === 'restore'
    ) {
      return t(
        locale,
        `未知子命令 "${arg}" (如需停转或恢复系统自动温控, 请使用 fan auto)`,
        `Unknown subcommand "${arg}" (use 'fan auto' to spin down and restore macOS thermal control)`,
      );
    }
    if (lower === 'full') {
      return t(
        locale,
        `未知子命令 "${arg}" (如需拉满全速运转, 请使用 fan max)`,
        `Unknown subcommand "${arg}" (use 'fan max' for full speed)`,
      );
    }
    if (lower === 'speed' || lower === 'rpm') {
      return t(
        locale,
        `未知子命令 "${arg}" (请使用 fan set <转速>, 如 fan set 3000 或 fan set 60%)`,
        `Unknown subcommand "${arg}" (use 'fan set <speed>', e.g. 'fan set 3000' or 'fan set 60%')`,
      );
    }
    if (lower === 'temp' || lower === 'threshold' || lower === 'thermal') {
      return t(
        locale,
        `未知子命令 "${arg}" (查看或调整积极散热曲线请使用 fan boost [起始温度 [满速温度]|default], 如 fan boost 55 80)`,
        `Unknown subcommand "${arg}" (use 'fan boost [start [full]|default]' to inspect or tune the boost curve, e.g. 'fan boost 55 80')`,
      );
    }
    if (/^\d+(?:\.\d+)?%$/.test(arg) || /^\d+(?:\.\d+)?(?:rpm)?$/i.test(arg)) {
      return t(
        locale,
        `未知子命令 "${arg}" (请配合 set 使用, 例如 fan set ${arg})`,
        `Unknown subcommand "${arg}" (did you mean 'fan set ${arg}'?)`,
      );
    }
    return t(locale, `未知子命令: ${arg}`, `Unknown subcommand: ${arg}`);
  }
  return t(locale, `多余的参数: ${arg}`, `Unexpected argument: ${arg}`);
}

export function parseWatchInterval(raw: string): number | null {
  const cleaned = raw.trim().replace(/s$/i, '');
  if (cleaned === '') return null;
  const num = Number(cleaned);
  if (!Number.isFinite(num) || num < 0.1 || num > 3600) return null;
  return num;
}

export function isFlagToken(token: string): boolean {
  return (
    token === '--' ||
    token === '-h' ||
    token === '--help' ||
    token === '-V' ||
    token === '--version' ||
    token === '--fixed' ||
    token === '--once' ||
    token === '--no-save' ||
    token === '--json' ||
    token === '--fan' ||
    token.startsWith('--fan=') ||
    token === '-w' ||
    token === '--watch' ||
    token.startsWith('--watch=') ||
    token === '--lang' ||
    token.startsWith('--lang=')
  );
}

function parseLangValue(
  raw: string,
  locale: Locale,
): { ok: true; value: LangPreference } | { ok: false; message: string } {
  const parsed = parseLangPreference(raw);
  if (parsed === null) {
    return {
      ok: false,
      message: t(
        locale,
        `参数 --lang 不支持 "${raw}" (可选值: system | en | zh)`,
        `Invalid --lang value "${raw}" (expected: system | en | zh)`,
      ),
    };
  }
  return { ok: true, value: parsed };
}

export function consumeLangOption(
  argv: readonly string[],
  index: number,
  locale: Locale,
):
  | { matched: false }
  | { matched: true; ok: true; value: LangPreference; nextIndex: number }
  | { matched: true; ok: true; missing: true }
  | { matched: true; ok: false; message: string } {
  const arg = argv[index]!;
  if (arg === '--lang') {
    const next = argv[index + 1];
    if (next === undefined || next === '' || next.startsWith('-')) {
      return { matched: true, ok: true, missing: true };
    }
    const res = parseLangValue(next, locale);
    return res.ok
      ? { matched: true, ok: true, value: res.value, nextIndex: index + 2 }
      : { matched: true, ok: false, message: res.message };
  }
  if (arg.startsWith('--lang=')) {
    const res = parseLangValue(arg.slice('--lang='.length), locale);
    return res.ok
      ? { matched: true, ok: true, value: res.value, nextIndex: index + 1 }
      : { matched: true, ok: false, message: res.message };
  }
  return { matched: false };
}

export function parseFanIndexValue(
  raw: string,
  locale: Locale,
): { ok: true; value: number } | { ok: false; message: string } {
  const trimmed = raw.trim();
  const val = /^\d+$/.test(trimmed) ? Number(trimmed) : Number.NaN;
  if (!Number.isSafeInteger(val) || val < 0) {
    return {
      ok: false,
      message: t(locale, `无效的风扇编号: ${raw}`, `Invalid fan index: ${raw}`),
    };
  }
  return { ok: true, value: val };
}

export type PeelPassthroughOutcome =
  | {
      ok: true;
      forwarded: string[];
      json: boolean;
      lang?: LangPreference;
      subVersionTok: string | null;
    }
  | { ok: false; message: string };

function consumeValueSlotInPeel(
  rest: readonly string[],
  j: number,
  effectiveLocale: Locale,
  forwarded: string[],
): {
  consumed: boolean;
  nextIndex: number;
  json?: boolean;
  lang?: LangPreference;
} {
  const tok = rest[j]!;
  if (tok === '--json') {
    forwarded.push(tok);
    return { consumed: true, nextIndex: j + 1, json: true };
  }
  if (tok === '--lang' || tok.startsWith('--lang=')) {
    const langTok = consumeLangOption(rest, j, effectiveLocale);
    if (langTok.matched && langTok.ok && !('missing' in langTok)) {
      // 以 `--lang=<val>` 占位: 令前序值旗标报错缺值且绝不吞掉紧随的真实 `--`
      forwarded.push(`--lang=${langTok.value}`);
      return {
        consumed: true,
        nextIndex: langTok.nextIndex,
        lang: langTok.value,
      };
    }
    if (tok === '--lang') {
      const nextAfter = rest[j + 1];
      if (
        nextAfter !== undefined &&
        (nextAfter === '--' || !nextAfter.startsWith('-'))
      ) {
        forwarded.push(tok, nextAfter);
        return { consumed: true, nextIndex: j + 2 };
      }
    }
    forwarded.push(tok);
    return { consumed: true, nextIndex: j + 1 };
  }
  if (tok === '--' || !tok.startsWith('-')) {
    forwarded.push(tok);
    return { consumed: true, nextIndex: j + 1 };
  }
  return { consumed: false, nextIndex: j };
}

/** 有状态剥离透传子命令 (`lang`/`update`/`uninstall`) 的 `--json`/`--lang`/`-V` 旗标 */
export function peelPassthroughRest(input: {
  rest: readonly string[];
  passthroughValueFlags: ReadonlySet<string> | undefined;
  afterRootDash: boolean;
  initialJson: boolean;
  initialLang: LangPreference | undefined;
  locale: Locale;
}): PeelPassthroughOutcome {
  const { rest, passthroughValueFlags, afterRootDash, locale } = input;
  const preLang = afterRootDash
    ? input.initialLang
    : (stripLangArgs(rest, {
        fallbackLocale: locale,
        valueFlags: passthroughValueFlags,
      }).lang ?? input.initialLang);
  const effectiveLocale: Locale =
    preLang === 'en' || preLang === 'zh' ? preLang : locale;

  const forwarded: string[] = [];
  let json = input.initialJson;
  let lang = input.initialLang;
  let afterDashDash = afterRootDash;
  let expectValue = false;
  let j = 0;

  while (j < rest.length) {
    const tok = rest[j]!;
    if (afterDashDash) {
      forwarded.push(tok);
      j += 1;
      continue;
    }
    if (expectValue) {
      expectValue = false;
      const slot = consumeValueSlotInPeel(rest, j, effectiveLocale, forwarded);
      if (slot.consumed) {
        if (slot.json === true) json = true;
        if (slot.lang !== undefined) lang = slot.lang;
        j = slot.nextIndex;
        continue;
      }
    }
    if (tok === '--') {
      afterDashDash = true;
      forwarded.push(tok);
      j += 1;
      continue;
    }
    if (tok === '--lang' || tok.startsWith('--lang=')) {
      const langTok = consumeLangOption(rest, j, effectiveLocale);
      if (langTok.matched) {
        if (!langTok.ok) return { ok: false, message: langTok.message };
        if ('missing' in langTok) {
          forwarded.push(tok);
          expectValue = true;
          j += 1;
          continue;
        }
        lang = langTok.value;
        j = langTok.nextIndex;
        continue;
      }
    }
    if (tok === '--json') {
      json = true;
      j += 1;
      continue;
    }
    if (passthroughValueFlags?.has(tok) === true) expectValue = true;
    forwarded.push(tok);
    j += 1;
  }

  let subVersionTok: string | null = null;
  if (
    !afterRootDash &&
    forwarded.length > 0 &&
    forwarded.every((tok) => tok === '-V' || tok === '--version')
  ) {
    subVersionTok = forwarded[forwarded.length - 1]!;
    forwarded.length = 0;
  }

  return {
    ok: true,
    forwarded,
    json,
    ...(lang !== undefined ? { lang } : {}),
    subVersionTok,
  };
}

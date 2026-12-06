/**
 * `@iyowei/doze-cli` 参数解析器: 支持免配置 SSH 目标、可选配置目标、只读子命令 (`list` / `doctor`)、配置向导 (`init`)、`lang`、`update` 与 `uninstall`。
 */
import {
  type LangPreference,
  type Locale,
  scopeValueFlagsForSubcommand,
  t,
} from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import {
  type DozeOsPreference,
  validateDelayMs,
  validateOsPreference,
  validatePort,
  validateSafeHost,
  validateSafeSshTarget,
  validateTargetName,
} from '@iyowei/doze';

import { parseEarlyPassthrough, validateCommandFlags } from './args-helpers.ts';
import { localizeDozeError } from './localize.ts';

export type DozeSubcommand =
  'doze' | 'list' | 'init' | 'doctor' | 'lang' | 'update' | 'uninstall';

export interface CliOptions {
  command: DozeSubcommand;
  target?: string;
  configPath?: string;
  os?: DozeOsPreference;
  ssh?: string;
  host?: string;
  port?: number;
  hibernate: boolean;
  delayMs?: number;
  wait: boolean;
  waitTimeoutMs?: number;
  sshTimeoutMs?: number;
  dryRun: boolean;
  force: boolean;
  json: boolean;
  name?: string;
  setDefault: boolean;
  yes: boolean;
  lang?: LangPreference;
  langArgs?: string[];
  updateArgs?: string[];
  uninstallArgs?: string[];
  help: boolean;
  version: boolean;
}

export type ParseResult =
  { ok: true; options: CliOptions } | { ok: false; message: string };

const VALUE_OPT_NAMES: ReadonlySet<string> = new Set([
  '-c',
  '--config',
  '-o',
  '--os',
  '-d',
  '--delay',
  '-t',
  '--timeout',
  '--ssh-timeout',
  '-H',
  '--host',
  '-p',
  '--port',
  '--name',
  '--ssh',
]);

/** 按子命令作用域计算有效值旗标集合 (仅 update/uninstall 子命令纳入其专属值旗标) */
export function resolveDozeValueFlags(
  argv: readonly string[],
): ReadonlySet<string> {
  return scopeValueFlagsForSubcommand(argv, {
    rootFlags: [...VALUE_OPT_NAMES],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
  });
}

const SUBCOMMANDS: ReadonlySet<string> = new Set(['list', 'init', 'doctor']);

const PASSTHROUGH_SUBCOMMANDS: ReadonlySet<string> = new Set([
  'lang',
  'update',
  'uninstall',
]);

interface MutableParseState {
  command?: DozeSubcommand;
  target?: string;
  configPath?: string;
  os?: DozeOsPreference;
  ssh?: string;
  host?: string;
  port?: number;
  hibernate: boolean;
  delayMs?: number;
  wait: boolean;
  waitTimeoutMs?: number;
  sshTimeoutMs?: number;
  dryRun: boolean;
  force: boolean;
  json: boolean;
  name?: string;
  setDefault: boolean;
  yes: boolean;
  help: boolean;
  version: boolean;
}

function readOptionValue(
  argv: readonly string[],
  index: number,
  flag: string,
  inlineValue: string | undefined,
  locale: Locale,
):
  | { ok: true; value: string; nextIdx: number }
  | { ok: false; message: string } {
  if (inlineValue !== undefined) {
    if (inlineValue.trim() === '') {
      return {
        ok: false,
        message: t(
          locale,
          `选项 ${flag} 需要非空参数值`,
          `Option ${flag} requires a non-empty value`,
        ),
      };
    }
    return { ok: true, value: inlineValue, nextIdx: index };
  }
  const next = argv[index + 1];
  if (next === undefined || next === '' || next.startsWith('-')) {
    return {
      ok: false,
      message: t(
        locale,
        `选项 ${flag} 需要参数值`,
        `Option ${flag} requires a value`,
      ),
    };
  }
  return { ok: true, value: next, nextIdx: index + 1 };
}

function parseSecondsInRange(
  raw: string,
  minSec: number,
  maxSec: number,
  labelZh: string,
  labelEn: string,
  locale: Locale,
): number | string {
  const sec = Number(raw.trim());
  if (!Number.isFinite(sec) || sec < minSec || sec > maxSec) {
    return t(
      locale,
      `无效的${labelZh}: ${raw} (期望 ${String(minSec)}-${String(maxSec)} 秒)`,
      `Invalid ${labelEn}: ${raw} (expected ${String(minSec)}-${String(maxSec)} seconds)`,
    );
  }
  return Math.round(sec * 1_000);
}

function splitEqualsFlag(token: string): {
  flag: string;
  inlineValue?: string;
} {
  if (!token.startsWith('--')) return { flag: token };
  const eqIdx = token.indexOf('=');
  if (eqIdx === -1) return { flag: token };
  return {
    flag: token.slice(0, eqIdx),
    inlineValue: token.slice(eqIdx + 1),
  };
}

function applyBooleanFlag(state: MutableParseState, flag: string): boolean {
  switch (flag) {
    case '-h':
    case '--help':
      state.help = true;
      return true;
    case '-V':
    case '--version':
      state.version = true;
      return true;
    case '--json':
      state.json = true;
      return true;
    case '--hibernate':
      state.hibernate = true;
      return true;
    case '--no-wait':
      state.wait = false;
      return true;
    case '--dry-run':
      state.dryRun = true;
      return true;
    case '--force':
      state.force = true;
      return true;
    case '--default':
      state.setDefault = true;
      return true;
    case '--yes':
    case '-y':
      state.yes = true;
      return true;
    default:
      return false;
  }
}

function applyValueFlag(
  state: MutableParseState,
  flag: string,
  value: string,
  locale: Locale,
): string | null {
  try {
    if (flag === '-c' || flag === '--config') {
      state.configPath = value.trim();
      return null;
    }
    if (flag === '-o' || flag === '--os') {
      state.os = validateOsPreference(value, locale);
      return null;
    }
    if (flag === '-d' || flag === '--delay') {
      const ms = parseSecondsInRange(
        value,
        0,
        600,
        '延迟秒数',
        'delay in seconds',
        locale,
      );
      if (typeof ms === 'string') return ms;
      state.delayMs = validateDelayMs(ms, locale);
      return null;
    }
    if (flag === '-t' || flag === '--timeout') {
      const ms = parseSecondsInRange(
        value,
        1,
        300,
        '等待下线超时秒数',
        'wait timeout in seconds',
        locale,
      );
      if (typeof ms === 'string') return ms;
      state.waitTimeoutMs = Math.max(1_000, ms);
      return null;
    }
    if (flag === '--ssh-timeout') {
      const ms = parseSecondsInRange(
        value,
        2,
        60,
        'SSH 超时秒数',
        'SSH timeout in seconds',
        locale,
      );
      if (typeof ms === 'string') return ms;
      state.sshTimeoutMs = Math.max(2_000, ms);
      return null;
    }
    if (flag === '-H' || flag === '--host') {
      state.host = validateSafeHost(value, locale);
      return null;
    }
    if (flag === '-p' || flag === '--port') {
      state.port = validatePort(value, 22, locale);
      return null;
    }
    if (flag === '--ssh') {
      state.ssh = validateSafeSshTarget(value, locale);
      return null;
    }
    state.name = validateTargetName(value, locale);
    return null;
  } catch (error) {
    return localizeDozeError(error, locale);
  }
}

function consumePositional(
  state: MutableParseState,
  rawArg: string,
  afterDoubleDash: boolean,
  locale: Locale,
): string | null {
  if (
    state.command === undefined &&
    !afterDoubleDash &&
    PASSTHROUGH_SUBCOMMANDS.has(rawArg)
  ) {
    return t(
      locale,
      `子命令 ${rawArg} 必须作为首个参数传入 (仅允许前置 --lang / --json; 若目标别名同名请使用 -- ${rawArg})`,
      `Subcommand '${rawArg}' must be the first argument (only leading --lang / --json are allowed; use '-- ${rawArg}' for a target with that name)`,
    );
  }
  if (
    state.command === undefined &&
    !afterDoubleDash &&
    SUBCOMMANDS.has(rawArg)
  ) {
    state.command = rawArg as DozeSubcommand;
    return null;
  }
  if (state.target !== undefined) {
    return t(locale, `多余的参数: ${rawArg}`, `Unexpected argument: ${rawArg}`);
  }
  if (state.command === undefined) state.command = 'doze';
  try {
    state.target =
      state.command === 'init'
        ? validateTargetName(rawArg, locale)
        : validateSafeSshTarget(rawArg, locale);
    return null;
  } catch (error) {
    return localizeDozeError(error, locale);
  }
}

/** 解析命令行参数为强类型 `CliOptions` */
export function parseArgs(
  argv: readonly string[],
  locale: Locale = 'zh',
): ParseResult {
  const early = parseEarlyPassthrough(argv);
  if (early !== null) return early;

  const state: MutableParseState = {
    hibernate: false,
    wait: true,
    dryRun: false,
    force: false,
    json: false,
    setDefault: false,
    yes: false,
    help: false,
    version: false,
  };

  let afterDoubleDash = false;
  for (let i = 0; i < argv.length; i += 1) {
    const rawArg = argv[i]!;
    if (rawArg === '--' && !afterDoubleDash) {
      afterDoubleDash = true;
      continue;
    }

    if (!afterDoubleDash && rawArg.startsWith('-')) {
      const { flag, inlineValue } = splitEqualsFlag(rawArg);
      if (inlineValue === undefined && applyBooleanFlag(state, flag)) continue;
      if (inlineValue !== undefined && applyBooleanFlag({ ...state }, flag)) {
        return {
          ok: false,
          message: t(
            locale,
            `布尔选项 ${flag} 不接受参数值: ${rawArg}`,
            `Boolean option ${flag} does not accept a value: ${rawArg}`,
          ),
        };
      }
      if (!VALUE_OPT_NAMES.has(flag)) {
        return {
          ok: false,
          message: t(
            locale,
            `未知选项: ${rawArg}`,
            `Unknown option: ${rawArg}`,
          ),
        };
      }
      const read = readOptionValue(argv, i, flag, inlineValue, locale);
      if (!read.ok) return read;
      i = read.nextIdx;
      const err = applyValueFlag(state, flag, read.value, locale);
      if (err !== null) return { ok: false, message: err };
      continue;
    }

    const posErr = consumePositional(state, rawArg, afterDoubleDash, locale);
    if (posErr !== null) return { ok: false, message: posErr };
  }

  const options: CliOptions = {
    command: state.command ?? 'doze',
    ...(state.target !== undefined ? { target: state.target } : {}),
    ...(state.configPath !== undefined ? { configPath: state.configPath } : {}),
    ...(state.os !== undefined ? { os: state.os } : {}),
    ...(state.ssh !== undefined ? { ssh: state.ssh } : {}),
    ...(state.host !== undefined ? { host: state.host } : {}),
    ...(state.port !== undefined ? { port: state.port } : {}),
    hibernate: state.hibernate,
    ...(state.delayMs !== undefined ? { delayMs: state.delayMs } : {}),
    wait: state.wait,
    ...(state.waitTimeoutMs !== undefined
      ? { waitTimeoutMs: state.waitTimeoutMs }
      : {}),
    ...(state.sshTimeoutMs !== undefined
      ? { sshTimeoutMs: state.sshTimeoutMs }
      : {}),
    dryRun: state.dryRun,
    force: state.force,
    json: state.json,
    ...(state.name !== undefined ? { name: state.name } : {}),
    setDefault: state.setDefault,
    yes: state.yes,
    help: state.help,
    version: state.version,
  };

  const err = validateCommandFlags(options, locale);
  if (err !== null) return { ok: false, message: err };

  return { ok: true, options };
}

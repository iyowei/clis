/**
 * `@iyowei/site-gate-cli` 命令行参数解析器 (`args.ts`)。
 * 永久锁定 `--lang` (由 `@iyowei/cli-i18n` 前置剥离), 显式拒绝 `--locale` (ADR 0034)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import type { GateKind, LighthousePreset } from '@iyowei/site-gate';

import {
  detectPreDashJson,
  extractSharedSubcommand,
  parseBoundedNum,
  parseGateList,
  parsePresetValue,
  resolveSiteGateValueFlags,
  splitFlagEquals,
} from './args-helpers.ts';

export { detectPreDashJson, resolveSiteGateValueFlags };

export type SiteGateSubcommand =
  'audit' | 'doctor' | 'init' | 'lang' | 'update' | 'uninstall';

export interface ParsedSiteGateArgs {
  readonly command: SiteGateSubcommand;
  readonly version: boolean;
  readonly help: boolean;
  readonly json: boolean;
  readonly url?: string;
  readonly path?: string;
  readonly configPath?: string;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
  readonly presets?: readonly LighthousePreset[];
  readonly only?: readonly GateKind[];
  readonly skip?: readonly GateKind[];
  readonly strict?: boolean;
  readonly minPerf?: number;
  readonly minA11y?: number;
  readonly minBp?: number;
  readonly minSeo?: number;
  readonly maxLongTasks?: number;
  readonly cpuSlowdown?: number;
  readonly coldGpu?: boolean;
  readonly outDir?: string;
  readonly writeReports?: boolean;
  readonly chromePath?: string;
  readonly timeoutMs?: number;
  readonly yes: boolean;
  readonly force: boolean;
  readonly passthroughArgs?: readonly string[];
}

export type ParseArgsResult =
  | { readonly ok: true; readonly options: ParsedSiteGateArgs }
  | { readonly ok: false; readonly message: string };

interface MutableParseState {
  command: SiteGateSubcommand;
  commandExplicit: boolean;
  version: boolean;
  help: boolean;
  json: boolean;
  url?: string;
  path?: string;
  configPath?: string;
  serveDir?: string;
  bridgeModule?: string;
  startCommand?: string;
  presets?: readonly LighthousePreset[];
  only?: readonly GateKind[];
  skip?: readonly GateKind[];
  strict?: boolean;
  minPerf?: number;
  minA11y?: number;
  minBp?: number;
  minSeo?: number;
  maxLongTasks?: number;
  cpuSlowdown?: number;
  coldGpu?: boolean;
  outDir?: string;
  writeReports?: boolean;
  chromePath?: string;
  timeoutMs?: number;
  yes: boolean;
  force: boolean;
}

function applyBooleanFlag(
  flag: string,
  inlineVal: string | undefined,
  state: MutableParseState,
  locale: Locale,
): string | null | undefined {
  if (flag === '--json') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        '--json 不接受赋值参数',
        '--json does not accept a value',
      );
    }
    state.json = true;
    return null;
  }
  if (flag === '-V' || flag === '--version') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        `${flag} 不接受赋值参数`,
        `${flag} does not accept a value`,
      );
    }
    state.version = true;
    return null;
  }
  if (flag === '-h' || flag === '--help') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        `${flag} 不接受赋值参数`,
        `${flag} does not accept a value`,
      );
    }
    state.help = true;
    return null;
  }
  if (flag === '--strict') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        '--strict 不接受赋值参数',
        '--strict does not accept a value',
      );
    }
    state.strict = true;
    return null;
  }
  if (flag === '--cold-gpu') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        '--cold-gpu 不接受赋值参数',
        '--cold-gpu does not accept a value',
      );
    }
    state.coldGpu = true;
    return null;
  }
  if (flag === '--no-report') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        '--no-report 不接受赋值参数',
        '--no-report does not accept a value',
      );
    }
    state.writeReports = false;
    return null;
  }
  if (flag === '-y' || flag === '--yes') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        `${flag} 不接受赋值参数`,
        `${flag} does not accept a value`,
      );
    }
    state.yes = true;
    return null;
  }
  if (flag === '--force') {
    if (inlineVal !== undefined) {
      return t(
        locale,
        '--force 不接受赋值参数',
        '--force does not accept a value',
      );
    }
    state.force = true;
    return null;
  }
  return undefined;
}

const STRING_FLAG_MAP: Readonly<
  Record<
    string,
    | 'configPath'
    | 'url'
    | 'path'
    | 'serveDir'
    | 'bridgeModule'
    | 'startCommand'
    | 'outDir'
    | 'chromePath'
  >
> = {
  '-c': 'configPath',
  '--config': 'configPath',
  '--url': 'url',
  '--path': 'path',
  '--serve-dir': 'serveDir',
  '--bridge': 'bridgeModule',
  '--start': 'startCommand',
  '--out-dir': 'outDir',
  '--chrome-path': 'chromePath',
};

const NUM_FLAG_SPECS: Readonly<
  Record<
    string,
    {
      field:
        | 'minPerf'
        | 'minA11y'
        | 'minBp'
        | 'minSeo'
        | 'maxLongTasks'
        | 'cpuSlowdown'
        | 'timeoutMs';
      min: number;
      max: number;
      transform?: (n: number) => number;
    }
  >
> = {
  '--min-perf': { field: 'minPerf', min: 0, max: 100 },
  '--min-a11y': { field: 'minA11y', min: 0, max: 100 },
  '--min-bp': { field: 'minBp', min: 0, max: 100 },
  '--min-seo': { field: 'minSeo', min: 0, max: 100 },
  '--max-long-tasks': {
    field: 'maxLongTasks',
    min: 0,
    max: 1000,
    transform: (n) => Math.round(n),
  },
  '--cpu-slowdown': { field: 'cpuSlowdown', min: 0.5, max: 20 },
  '--timeout': {
    field: 'timeoutMs',
    min: 1,
    max: 600,
    transform: (n) => Math.round(n * 1000),
  },
};

function applyValueFlag(options: {
  flag: string;
  inlineVal: string | undefined;
  argv: readonly string[];
  idxRef: { i: number };
  state: MutableParseState;
  locale: Locale;
}): string | null | undefined {
  const { flag, inlineVal, argv, idxRef, state, locale } = options;
  const take = (): string | null => {
    if (inlineVal !== undefined)
      return inlineVal.trim() !== '' ? inlineVal : null;
    const next = argv[idxRef.i + 1];
    if (next === undefined || next === '' || next.startsWith('-')) return null;
    idxRef.i += 1;
    return next;
  };
  const missing = (): string =>
    t(locale, `选项 ${flag} 缺少参数值`, `Option ${flag} requires a value`);

  const strField = STRING_FLAG_MAP[flag];
  if (strField !== undefined) {
    const val = take();
    if (val === null) return missing();
    state[strField] = val;
    return null;
  }

  const numSpec = NUM_FLAG_SPECS[flag];
  if (numSpec !== undefined) {
    const val = take();
    if (val === null) return missing();
    const num = parseBoundedNum(val, flag, numSpec.min, numSpec.max, locale);
    if (typeof num === 'string') return num;
    state[numSpec.field] = numSpec.transform ? numSpec.transform(num) : num;
    return null;
  }

  if (flag === '--preset') {
    const val = take();
    if (val === null) return missing();
    const parsedPreset = parsePresetValue(val, locale);
    if (typeof parsedPreset === 'string') return parsedPreset;
    state.presets = parsedPreset;
    return null;
  }
  if (flag === '--only' || flag === '--skip') {
    const val = take();
    if (val === null) return missing();
    const list = parseGateList(val, flag, locale);
    if (typeof list === 'string') return list;
    if (flag === '--only') state.only = list;
    else state.skip = list;
    return null;
  }
  return undefined;
}

/** 解析 `site-gate` 参数 (输入为 stripLangArgs 处理后的 argv) */
export function parseArgs(
  argv: readonly string[],
  locale: Locale = 'zh',
): ParseArgsResult {
  const shared = extractSharedSubcommand(argv);
  if (shared !== null) {
    return {
      ok: true,
      options: {
        command: shared.command,
        version: false,
        help: false,
        json: shared.json,
        yes: false,
        force: false,
        passthroughArgs: shared.rest,
      },
    };
  }

  const state: MutableParseState = {
    command: 'audit',
    commandExplicit: false,
    version: false,
    help: false,
    json: false,
    yes: false,
    force: false,
  };

  let afterDash = false;
  const idxRef = { i: 0 };
  for (; idxRef.i < argv.length; idxRef.i += 1) {
    const rawTok = argv[idxRef.i]!;
    if (!afterDash && rawTok === '--') {
      afterDash = true;
      continue;
    }
    if (!afterDash && rawTok.startsWith('-')) {
      const { flag, inlineVal } = splitFlagEquals(rawTok);
      if (flag === '--locale') {
        return {
          ok: false,
          message: t(
            locale,
            '不支持 --locale, 请使用唯一标准参数 --lang <system|en|zh>',
            '--locale is not supported; use --lang <system|en|zh>',
          ),
        };
      }
      const boolRes = applyBooleanFlag(flag, inlineVal, state, locale);
      if (boolRes === null) continue;
      if (boolRes !== undefined) return { ok: false, message: boolRes };

      const valRes = applyValueFlag({
        flag,
        inlineVal,
        argv,
        idxRef,
        state,
        locale,
      });
      if (valRes === null) continue;
      if (valRes !== undefined) return { ok: false, message: valRes };

      return {
        ok: false,
        message: t(locale, `未知选项: ${rawTok}`, `Unknown option: ${rawTok}`),
      };
    }

    if (
      !afterDash &&
      !state.commandExplicit &&
      state.url === undefined &&
      (rawTok === 'audit' || rawTok === 'doctor' || rawTok === 'init')
    ) {
      state.command = rawTok;
      state.commandExplicit = true;
      continue;
    }
    if (
      state.command === 'audit' &&
      state.url === undefined &&
      /^https?:\/\//i.test(rawTok)
    ) {
      state.url = rawTok;
      continue;
    }
    return {
      ok: false,
      message: t(
        locale,
        `未知位置参数: ${rawTok}`,
        `Unexpected argument: ${rawTok}`,
      ),
    };
  }

  const { commandExplicit: _unused, ...options } = state;
  return { ok: true, options };
}

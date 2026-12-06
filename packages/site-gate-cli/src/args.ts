/**
 * `@iyowei/site-gate-cli` 命令行参数解析器 (`args.ts`)。
 * 永久锁定 `--lang` (由 `@iyowei/cli-i18n` 前置剥离), 显式拒绝 `--locale` (ADR 0034)。
 * 严格分离 `--preset <quick|ci|full>` 与 `--device <mobile|desktop|both>`, 支持可重复 `--path`。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import type { AuditPreset, DeviceMode, ProbeId } from '@iyowei/site-gate';

import {
  detectPreDashJson,
  extractSharedSubcommand,
  parseBoundedNum,
  parseDeviceValue,
  parsePresetValue,
  parseProbeList,
  resolveSiteGateValueFlags,
  splitFlagEquals,
} from './args-helpers.ts';

export { detectPreDashJson, resolveSiteGateValueFlags };

export type SiteGateSubcommand =
  'audit' | 'doctor' | 'init' | 'baseline' | 'lang' | 'update' | 'uninstall';

export type BaselineAction = 'list' | 'diff' | 'prune';

export interface ParsedSiteGateArgs {
  readonly command: SiteGateSubcommand;
  readonly baselineAction?: BaselineAction;
  readonly baselineTarget?: string;
  readonly keep?: number;
  readonly version: boolean;
  readonly help: boolean;
  readonly json: boolean;
  readonly url?: string;
  readonly local?: boolean;
  readonly paths?: readonly string[];
  readonly configPath?: string;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
  readonly preset?: AuditPreset;
  readonly devices?: readonly DeviceMode[];
  readonly only?: readonly ProbeId[];
  readonly skip?: readonly ProbeId[];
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
  readonly htmlReportPath?: string;
  readonly saveBaseline?: boolean;
  readonly diffBaseline?: boolean;
  readonly allowLoad?: boolean;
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
  baselineAction?: BaselineAction;
  baselineTarget?: string;
  keep?: number;
  version: boolean;
  help: boolean;
  json: boolean;
  url?: string;
  local?: boolean;
  paths: string[];
  configPath?: string;
  serveDir?: string;
  bridgeModule?: string;
  startCommand?: string;
  preset?: AuditPreset;
  devices?: readonly DeviceMode[];
  only?: readonly ProbeId[];
  skip?: readonly ProbeId[];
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
  htmlReportPath?: string;
  saveBaseline?: boolean;
  diffBaseline?: boolean;
  allowLoad?: boolean;
  chromePath?: string;
  timeoutMs?: number;
  yes: boolean;
  force: boolean;
}

const BOOL_FLAG_SETTERS: Readonly<
  Record<string, (state: MutableParseState) => void>
> = {
  '--json': (s) => {
    s.json = true;
  },
  '-V': (s) => {
    s.version = true;
  },
  '--version': (s) => {
    s.version = true;
  },
  '-h': (s) => {
    s.help = true;
  },
  '--help': (s) => {
    s.help = true;
  },
  '--strict': (s) => {
    s.strict = true;
  },
  '--local': (s) => {
    s.local = true;
  },
  '--cold-gpu': (s) => {
    s.coldGpu = true;
  },
  '--no-report': (s) => {
    s.writeReports = false;
  },
  '--save-baseline': (s) => {
    s.saveBaseline = true;
  },
  '--diff': (s) => {
    s.diffBaseline = true;
  },
  '--allow-load': (s) => {
    s.allowLoad = true;
  },
  '-y': (s) => {
    s.yes = true;
  },
  '--yes': (s) => {
    s.yes = true;
  },
  '--force': (s) => {
    s.force = true;
  },
};

function applyBooleanFlag(
  flag: string,
  inlineVal: string | undefined,
  state: MutableParseState,
  locale: Locale,
): string | null | undefined {
  const setter = BOOL_FLAG_SETTERS[flag];
  if (setter === undefined) return undefined;
  if (inlineVal !== undefined) {
    return t(
      locale,
      `${flag} 不接受赋值参数`,
      `${flag} does not accept a value`,
    );
  }
  setter(state);
  return null;
}

const STRING_FLAG_MAP: Readonly<
  Record<
    string,
    | 'configPath'
    | 'url'
    | 'serveDir'
    | 'bridgeModule'
    | 'startCommand'
    | 'outDir'
    | 'htmlReportPath'
    | 'chromePath'
  >
> = {
  '-c': 'configPath',
  '--config': 'configPath',
  '--url': 'url',
  '--serve-dir': 'serveDir',
  '--bridge': 'bridgeModule',
  '--start': 'startCommand',
  '--out-dir': 'outDir',
  '--html': 'htmlReportPath',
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
        | 'timeoutMs'
        | 'keep';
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
  '--keep': {
    field: 'keep',
    min: 0,
    max: 1000,
    transform: (n) => Math.round(n),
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

  if (flag === '--path') {
    const val = take();
    if (val === null) return missing();
    state.paths.push(val);
    return null;
  }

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
    if (
      parsedPreset !== 'quick' &&
      parsedPreset !== 'ci' &&
      parsedPreset !== 'full'
    ) {
      return parsedPreset;
    }
    state.preset = parsedPreset;
    return null;
  }

  if (flag === '--device') {
    const val = take();
    if (val === null) return missing();
    const parsedDev = parseDeviceValue(val, locale);
    if (typeof parsedDev === 'string') return parsedDev;
    state.devices = parsedDev;
    return null;
  }

  if (flag === '--only' || flag === '--skip') {
    const val = take();
    if (val === null) return missing();
    const list = parseProbeList(val, flag, locale);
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
    paths: [],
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
      (rawTok === 'audit' ||
        rawTok === 'doctor' ||
        rawTok === 'init' ||
        rawTok === 'baseline')
    ) {
      state.command = rawTok;
      state.commandExplicit = true;
      continue;
    }

    if (state.command === 'baseline') {
      if (state.baselineAction === undefined) {
        if (rawTok === 'list' || rawTok === 'diff' || rawTok === 'prune') {
          state.baselineAction = rawTok;
          continue;
        }
        return {
          ok: false,
          message: t(
            locale,
            `baseline 子命令无效: ${rawTok} (仅支持 list | diff | prune)`,
            `Invalid baseline action: ${rawTok} (expected list | diff | prune)`,
          ),
        };
      }
      if (state.baselineTarget === undefined) {
        state.baselineTarget = rawTok;
        continue;
      }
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

  const { commandExplicit: _unused, paths, ...rest } = state;
  return {
    ok: true,
    options: {
      ...rest,
      ...(paths.length > 0 ? { paths } : {}),
    },
  };
}

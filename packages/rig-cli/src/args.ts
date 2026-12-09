/**
 * `@iyowei/rig-cli` 命令行参数解析器 (严格遵循跨 CLI 公共契约)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import {
  ALL_PROBE_IDS,
  type RigPreset,
  type RigProbeId,
  type RigStackId,
} from '@iyowei/rig';

export type RigSubcommand =
  | 'audit'
  | 'doctor'
  | 'rules'
  | 'init'
  | 'baseline'
  | 'lang'
  | 'update'
  | 'uninstall';

export interface ParsedRigOptions {
  readonly subcommand: RigSubcommand;
  readonly targetDir?: string;
  readonly configPath?: string;
  readonly containerfile?: string;
  readonly composePaths: readonly string[];
  readonly service?: string;
  readonly preset?: RigPreset;
  readonly only?: readonly RigProbeId[];
  readonly skip?: readonly RigProbeId[];
  readonly rules?: readonly string[];
  readonly stacks?: readonly RigStackId[];
  readonly strict: boolean;
  readonly runtime: boolean;
  readonly image?: string;
  readonly saveBaseline: boolean;
  readonly diffBaseline: boolean;
  readonly force: boolean;
  readonly probeFilter?: RigProbeId;
  readonly json: boolean;
  readonly help: boolean;
  readonly version: boolean;
}

export type ParseArgsResult =
  | { readonly ok: true; readonly options: ParsedRigOptions }
  | { readonly ok: false; readonly message: string; readonly code: string };

const RIG_VALUE_FLAGS = new Set<string>([
  '--lang',
  '--config',
  '--containerfile',
  '--compose',
  '--service',
  '--preset',
  '--only',
  '--skip',
  '--rule',
  '--stack',
  '--image',
  '--probe',
]);

const VALID_PROBES = new Set<string>(ALL_PROBE_IDS);
const VALID_PRESETS = new Set<string>(['quick', 'ci', 'full']);
const VALID_STACKS = new Set<string>([
  'bun-ts',
  'node-ts',
  'go',
  'rust',
  'python',
]);

export function resolveRigValueFlags(
  argv: readonly string[],
): ReadonlySet<string> {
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
  if (head === 'uninstall') {
    return new Set([...UNINSTALL_VALUE_FLAGS, '--lang']);
  }
  if (head === 'lang') return new Set(['--lang']);
  return RIG_VALUE_FLAGS;
}

function splitCsv(raw: string): string[] {
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

function takeValue(
  argv: readonly string[],
  idx: number,
  flag: string,
  locale: Locale,
): { value: string; nextIdx: number } | { error: string } {
  const eq = flag.indexOf('=');
  if (eq !== -1) {
    const val = flag.slice(eq + 1).trim();
    if (!val) {
      return {
        error: t(
          locale,
          `选项 ${flag.slice(0, eq)} 缺少参数值`,
          `Missing value for ${flag.slice(0, eq)}`,
        ),
      };
    }
    return { value: val, nextIdx: idx };
  }
  const next = argv[idx + 1];
  if (next === undefined || next.startsWith('-')) {
    return {
      error: t(locale, `选项 ${flag} 缺少参数值`, `Missing value for ${flag}`),
    };
  }
  return { value: next, nextIdx: idx + 1 };
}

interface MutableArgState {
  configPath?: string;
  containerfile?: string;
  composePaths: string[];
  service?: string;
  preset?: RigPreset;
  only: RigProbeId[];
  skip: RigProbeId[];
  rules: string[];
  stacks: RigStackId[];
  image?: string;
  probeFilter?: RigProbeId;
}

const VALUE_FLAG_SET = new Set<string>([
  '--config',
  '--containerfile',
  '--compose',
  '--service',
  '--preset',
  '--only',
  '--skip',
  '--rule',
  '--stack',
  '--image',
  '--probe',
]);

function applyValueFlag(
  flagName: string,
  val: string,
  state: MutableArgState,
  locale: Locale,
): string | null {
  if (flagName === '--config') {
    state.configPath = val;
    return null;
  }
  if (flagName === '--containerfile') {
    state.containerfile = val;
    return null;
  }
  if (flagName === '--compose') {
    state.composePaths.push(...splitCsv(val));
    return null;
  }
  if (flagName === '--service') {
    state.service = val;
    return null;
  }
  if (flagName === '--image') {
    state.image = val;
    return null;
  }
  if (flagName === '--rule') {
    state.rules.push(...splitCsv(val));
    return null;
  }
  if (flagName === '--preset') {
    if (!VALID_PRESETS.has(val)) {
      return t(
        locale,
        `非法 preset: ${val}（可选 quick | ci | full）`,
        `Invalid preset: ${val} (expected quick | ci | full)`,
      );
    }
    state.preset = val as RigPreset;
    return null;
  }
  if (flagName === '--probe') {
    if (!VALID_PROBES.has(val)) {
      return t(locale, `未知探针: ${val}`, `Unknown probe: ${val}`);
    }
    state.probeFilter = val as RigProbeId;
    return null;
  }
  if (flagName === '--only' || flagName === '--skip') {
    const dest = flagName === '--only' ? state.only : state.skip;
    for (const p of splitCsv(val)) {
      if (!VALID_PROBES.has(p)) {
        return t(
          locale,
          `未知探针: ${p}（可选 ${ALL_PROBE_IDS.join(' | ')}）`,
          `Unknown probe: ${p} (expected ${ALL_PROBE_IDS.join(' | ')})`,
        );
      }
      dest.push(p as RigProbeId);
    }
    return null;
  }
  for (const s of splitCsv(val)) {
    if (!VALID_STACKS.has(s)) {
      return t(locale, `未知技术栈: ${s}`, `Unknown stack: ${s}`);
    }
    state.stacks.push(s as RigStackId);
  }
  return null;
}

export function parseRigArgs(
  argv: readonly string[],
  locale: Locale,
  json: boolean,
): ParseArgsResult {
  let subcommand: RigSubcommand = 'audit';
  let startIdx = 0;
  const first = argv[0];
  if (
    first === 'doctor' ||
    first === 'rules' ||
    first === 'init' ||
    first === 'baseline'
  ) {
    subcommand = first;
    startIdx = 1;
  }

  let targetDir: string | undefined;
  const state: MutableArgState = {
    composePaths: [],
    only: [],
    skip: [],
    rules: [],
    stacks: [],
  };
  let strict = false;
  let runtime = false;
  let saveBaseline = false;
  let diffBaseline = false;
  let force = false;
  let help = false;
  let version = false;
  let afterDash = false;

  for (let i = startIdx; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (!afterDash && arg === '--') {
      afterDash = true;
      continue;
    }
    if (afterDash || !arg.startsWith('-')) {
      if (targetDir !== undefined) {
        return {
          ok: false,
          code: 'INVALID_ARGUMENT',
          message: t(
            locale,
            `多余的位置参数: ${arg}`,
            `Unexpected positional argument: ${arg}`,
          ),
        };
      }
      targetDir = arg;
      continue;
    }

    if (arg === '-h' || arg === '--help') {
      help = true;
      continue;
    }
    if (arg === '-V' || arg === '--version') {
      version = true;
      continue;
    }
    if (arg === '--strict') {
      strict = true;
      continue;
    }
    if (arg === '--runtime') {
      runtime = true;
      continue;
    }
    if (arg === '--save-baseline') {
      saveBaseline = true;
      continue;
    }
    if (arg === '--diff') {
      diffBaseline = true;
      continue;
    }
    if (arg === '--force') {
      force = true;
      continue;
    }
    if (arg === '--locale' || arg.startsWith('--locale=')) {
      return {
        ok: false,
        code: 'INVALID_ARGUMENT',
        message: t(
          locale,
          '不支持 --locale，请改用 --lang <system|en|zh>',
          'Unsupported flag --locale; use --lang <system|en|zh> instead',
        ),
      };
    }

    const eqIdx = arg.indexOf('=');
    const flagName = eqIdx === -1 ? arg : arg.slice(0, eqIdx);

    if (VALUE_FLAG_SET.has(flagName)) {
      const taken = takeValue(argv, i, arg, locale);
      if ('error' in taken) {
        return { ok: false, code: 'INVALID_ARGUMENT', message: taken.error };
      }
      i = taken.nextIdx;
      const errMsg = applyValueFlag(flagName, taken.value, state, locale);
      if (errMsg !== null) {
        return { ok: false, code: 'INVALID_ARGUMENT', message: errMsg };
      }
      continue;
    }

    return {
      ok: false,
      code: 'INVALID_ARGUMENT',
      message: t(locale, `未知参数: ${arg}`, `Unknown argument: ${arg}`),
    };
  }

  return {
    ok: true,
    options: {
      subcommand,
      ...(targetDir !== undefined ? { targetDir } : {}),
      ...(state.configPath !== undefined
        ? { configPath: state.configPath }
        : {}),
      ...(state.containerfile !== undefined
        ? { containerfile: state.containerfile }
        : {}),
      composePaths: state.composePaths,
      ...(state.service !== undefined ? { service: state.service } : {}),
      ...(state.preset !== undefined ? { preset: state.preset } : {}),
      ...(state.only.length > 0 ? { only: state.only } : {}),
      ...(state.skip.length > 0 ? { skip: state.skip } : {}),
      ...(state.rules.length > 0 ? { rules: state.rules } : {}),
      ...(state.stacks.length > 0 ? { stacks: state.stacks } : {}),
      strict,
      runtime,
      ...(state.image !== undefined ? { image: state.image } : {}),
      saveBaseline,
      diffBaseline,
      force,
      ...(state.probeFilter !== undefined
        ? { probeFilter: state.probeFilter }
        : {}),
      json,
      help,
      version,
    },
  };
}

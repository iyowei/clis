/**
 * `@iyowei/reel-cli` 命令行参数解析器。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import {
  type DemoLocaleSetting,
  type EncoderPreset,
  ReelError,
  type WindowChrome,
} from '@iyowei/reel';

export type ReelCommandKind =
  'render' | 'doctor' | 'themes' | 'help' | 'version';

export interface ParsedReelCli {
  readonly kind: ReelCommandKind;
  readonly tapeFile?: string;
  readonly commands: readonly string[];
  readonly setup: readonly string[];
  readonly teardown: readonly string[];
  readonly outputs: readonly string[];
  readonly resolution?: string;
  readonly fps?: number;
  readonly chrome?: WindowChrome;
  readonly shadow: boolean;
  readonly theme?: string;
  readonly backdropColor?: string;
  readonly fontFamily?: string;
  readonly fontSize?: number;
  readonly shell?: string;
  readonly prompt?: string;
  readonly sleep?: string;
  readonly endSleep?: string;
  readonly typingSpeed?: string;
  readonly cursorBlink?: boolean;
  readonly crf?: number;
  readonly preset?: EncoderPreset;
  readonly env: Readonly<Record<string, string>>;
  readonly demoLocale?: DemoLocaleSetting;
  readonly overwrite: boolean;
  readonly dryRun: boolean;
  readonly keepTemp: boolean;
}

interface MutableParseState {
  tapeFile?: string;
  commands: string[];
  setup: string[];
  teardown: string[];
  outputs: string[];
  resolution?: string;
  fps?: number;
  chrome?: WindowChrome;
  shadow: boolean;
  theme?: string;
  backdropColor?: string;
  fontFamily?: string;
  fontSize?: number;
  shell?: string;
  prompt?: string;
  sleep?: string;
  endSleep?: string;
  typingSpeed?: string;
  cursorBlink?: boolean;
  crf?: number;
  preset?: EncoderPreset;
  env: Record<string, string>;
  demoLocale?: DemoLocaleSetting;
  overwrite: boolean;
  dryRun: boolean;
  keepTemp: boolean;
  wantVersion: boolean;
  wantHelp: boolean;
}

export const RENDER_VALUE_FLAGS: ReadonlySet<string> = new Set([
  '-o',
  '--output',
  '--cmd',
  '--setup',
  '--teardown',
  '-r',
  '--resolution',
  '--fps',
  '--chrome',
  '--theme',
  '--bg',
  '--font',
  '--font-size',
  '--shell',
  '--prompt',
  '--sleep',
  '--end-sleep',
  '--typing-speed',
  '--crf',
  '--preset',
  '-e',
  '--env',
  '--demo-lang',
  '--lang',
]);

export function resolveReelValueFlags(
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
  if (head === 'lang' || head === 'doctor' || head === 'themes') {
    return new Set(['--lang']);
  }
  return RENDER_VALUE_FLAGS;
}

function failArg(locale: Locale, zh: string, en: string): never {
  throw new ReelError('INVALID_ARGUMENT', t(locale, zh, en));
}

function takeValue(
  argv: readonly string[],
  index: number,
  flag: string,
  locale: Locale,
  allowDashValue = false,
): { value: string; nextIndex: number } {
  const next = argv[index + 1];
  if (
    next === undefined ||
    next.trim() === '' ||
    (!allowDashValue && next.startsWith('-'))
  ) {
    failArg(
      locale,
      `选项 ${flag} 缺少取值, 请运行 reel --help 查看用法`,
      `Option ${flag} requires a value; run 'reel --help' for usage`,
    );
  }
  return { value: next, nextIndex: index + 1 };
}

function parseIntFlag(raw: string, flag: string, locale: Locale): number {
  if (!/^-?\d+$/.test(raw.trim())) {
    failArg(
      locale,
      `选项 ${flag} 需要整数, 收到 "${raw}"`,
      `Option ${flag} expects an integer, got "${raw}"`,
    );
  }
  return Number.parseInt(raw.trim(), 10);
}

function parseEnvEntry(raw: string, locale: Locale): readonly [string, string] {
  const eq = raw.indexOf('=');
  if (eq <= 0) {
    failArg(
      locale,
      `环境变量格式非法 "${raw}": 须为 KEY=VALUE 形式`,
      `Invalid environment entry "${raw}": expected KEY=VALUE`,
    );
  }
  const key = raw.slice(0, eq).trim();
  const val = raw.slice(eq + 1);
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(key)) {
    failArg(
      locale,
      `环境变量名非法 "${key}": 须仅包含字母、数字或下划线`,
      `Invalid environment variable name "${key}"`,
    );
  }
  return [key, val];
}

function parseSubcommandNoArgs(
  sub: 'doctor' | 'themes',
  rest: readonly string[],
  locale: Locale,
): ParsedReelCli {
  let wantHelp = false;
  for (const tok of rest) {
    if (tok === '-h' || tok === '--help') {
      wantHelp = true;
      continue;
    }
    failArg(
      locale,
      `子命令 ${sub} 不接受参数: ${tok}`,
      `Subcommand '${sub}' does not accept argument: ${tok}`,
    );
  }
  return {
    kind: wantHelp ? 'help' : sub,
    commands: [],
    setup: [],
    teardown: [],
    outputs: [],
    shadow: true,
    env: {},
    overwrite: true,
    dryRun: false,
    keepTemp: false,
  };
}

function applyFlagToken(
  flag: string,
  raw: string,
  readVal: (allowDashValue?: boolean) => string,
  state: MutableParseState,
  locale: Locale,
): void {
  switch (flag) {
    case '-V':
    case '--version':
      state.wantVersion = true;
      return;
    case '-h':
    case '--help':
      state.wantHelp = true;
      return;
    case '-o':
    case '--output':
      state.outputs.push(readVal());
      return;
    case '--cmd':
      state.commands.push(readVal(true));
      return;
    case '--setup':
      state.setup.push(readVal(true));
      return;
    case '--teardown':
      state.teardown.push(readVal(true));
      return;
    case '-r':
    case '--resolution':
      state.resolution = readVal();
      return;
    case '--fps':
      state.fps = parseIntFlag(readVal(), flag, locale);
      return;
    case '--chrome': {
      const val = readVal().trim().toLowerCase();
      if (val !== 'macos' && val !== 'none') {
        failArg(
          locale,
          `非法 --chrome 取值 "${val}": 仅支持 macos 或 none`,
          `Invalid --chrome value "${val}": expected macos or none`,
        );
      }
      state.chrome = val;
      return;
    }
    case '--no-shadow':
      state.shadow = false;
      return;
    case '--shadow':
      state.shadow = true;
      return;
    case '--theme':
      state.theme = readVal();
      return;
    case '--bg':
      state.backdropColor = readVal();
      return;
    case '--font':
      state.fontFamily = readVal();
      return;
    case '--font-size':
      state.fontSize = parseIntFlag(readVal(), flag, locale);
      return;
    case '--shell':
      state.shell = readVal();
      return;
    case '--prompt':
      state.prompt = readVal(true);
      return;
    case '--sleep':
      state.sleep = readVal();
      return;
    case '--end-sleep':
      state.endSleep = readVal();
      return;
    case '--typing-speed':
      state.typingSpeed = readVal();
      return;
    case '--cursor-blink':
      state.cursorBlink = true;
      return;
    case '--crf':
      state.crf = parseIntFlag(readVal(), flag, locale);
      return;
    case '--preset':
      state.preset = readVal().trim().toLowerCase() as EncoderPreset;
      return;
    case '-e':
    case '--env': {
      const [k, v] = parseEnvEntry(readVal(true), locale);
      state.env[k] = v;
      return;
    }
    case '--demo-lang': {
      const val = readVal().trim().toLowerCase();
      if (val !== 'system' && val !== 'zh' && val !== 'en') {
        failArg(
          locale,
          `非法 --demo-lang 取值 "${val}": 仅支持 system / zh / en`,
          `Invalid --demo-lang value "${val}": expected system, zh, or en`,
        );
      }
      state.demoLocale = val;
      return;
    }
    case '--no-overwrite':
      state.overwrite = false;
      return;
    case '--dry-run':
      state.dryRun = true;
      return;
    case '--keep-temp':
      state.keepTemp = true;
      return;
    default:
      failArg(
        locale,
        `未知选项: ${raw} (运行 reel --help 查看全部选项)`,
        `Unknown option: ${raw} (run 'reel --help' for available options)`,
      );
  }
}

export function parseReelArgs(
  argv: readonly string[],
  locale: Locale,
): ParsedReelCli {
  if (argv[0] === 'doctor' || argv[0] === 'themes') {
    return parseSubcommandNoArgs(argv[0], argv.slice(1), locale);
  }

  const state: MutableParseState = {
    commands: [],
    setup: [],
    teardown: [],
    outputs: [],
    shadow: true,
    env: {},
    overwrite: true,
    dryRun: false,
    keepTemp: false,
    wantVersion: false,
    wantHelp: false,
  };

  let afterDash = false;
  for (let i = 0; i < argv.length; i += 1) {
    const raw = argv[i]!;
    if (!afterDash && raw === '--') {
      afterDash = true;
      continue;
    }
    if (afterDash || !raw.startsWith('-')) {
      if (state.tapeFile !== undefined) {
        failArg(
          locale,
          `仅支持指定一个 .tape 输入文件 (重复参数: "${raw}")`,
          `Only one .tape input file may be specified (extra argument: "${raw}")`,
        );
      }
      state.tapeFile = raw;
      continue;
    }

    let flag = raw;
    let inlineVal: string | undefined;
    const eqIdx = raw.indexOf('=');
    if (eqIdx > 0 && raw.startsWith('--')) {
      flag = raw.slice(0, eqIdx);
      inlineVal = raw.slice(eqIdx + 1);
      if (inlineVal.trim() === '') {
        failArg(
          locale,
          `选项 ${flag} 缺少取值`,
          `Option ${flag} requires a value`,
        );
      }
    }

    const readVal = (allowDashValue = false): string => {
      if (inlineVal !== undefined) return inlineVal;
      const taken = takeValue(argv, i, flag, locale, allowDashValue);
      i = taken.nextIndex;
      return taken.value;
    };

    applyFlagToken(flag, raw, readVal, state, locale);
  }

  let kind: ReelCommandKind = 'render';
  if (state.wantVersion) {
    kind = 'version';
  } else if (
    state.wantHelp ||
    (state.tapeFile === undefined && state.commands.length === 0)
  ) {
    kind = 'help';
  }

  const { wantVersion: _v, wantHelp: _h, ...rest } = state;
  return { kind, ...rest };
}

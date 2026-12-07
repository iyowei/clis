/**
 * `@iyowei/rim-cli` 参数解析辅助函数 (值解析、共享子命令剥离与 `--json` 预探测)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import type {
  AuditPreset,
  DeviceMode,
  ProbeId,
  SiteProfile,
} from '@iyowei/rim';

export type RimSubcommand =
  'audit' | 'doctor' | 'init' | 'baseline' | 'lang' | 'update' | 'uninstall';

export type BaselineAction = 'list' | 'diff' | 'prune';

export interface ParsedRimArgs {
  readonly command: RimSubcommand;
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
  readonly siteProfile?: SiteProfile;
  readonly devices?: readonly DeviceMode[];
  readonly only?: readonly ProbeId[];
  readonly skip?: readonly ProbeId[];
  readonly rules?: readonly string[];
  readonly strict?: boolean;
  readonly minPerf?: number;
  readonly minA11y?: number;
  readonly minBp?: number;
  readonly minSeo?: number;
  readonly maxLongTasks?: number;
  readonly mobileMinPerf?: number;
  readonly desktopMinPerf?: number;
  readonly mobileMaxLongTasks?: number;
  readonly desktopMaxLongTasks?: number;
  readonly cpuSlowdown?: number;
  readonly coldGpu?: boolean;
  readonly noiseRetries?: number;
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
  | { readonly ok: true; readonly options: ParsedRimArgs }
  | { readonly ok: false; readonly message: string };

export type StringFlagField =
  | 'configPath'
  | 'url'
  | 'serveDir'
  | 'bridgeModule'
  | 'startCommand'
  | 'outDir'
  | 'htmlReportPath'
  | 'chromePath';

export type NumericFlagField =
  | 'minPerf'
  | 'minA11y'
  | 'minBp'
  | 'minSeo'
  | 'maxLongTasks'
  | 'mobileMinPerf'
  | 'desktopMinPerf'
  | 'mobileMaxLongTasks'
  | 'desktopMaxLongTasks'
  | 'cpuSlowdown'
  | 'noiseRetries'
  | 'timeoutMs'
  | 'keep';

export const STRING_FLAG_MAP: Readonly<Record<string, StringFlagField>> = {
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

export const NUM_FLAG_SPECS: Readonly<
  Record<
    string,
    {
      readonly field: NumericFlagField;
      readonly min: number;
      readonly max: number;
      readonly transform?: (n: number) => number;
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
  '--mobile-min-perf': { field: 'mobileMinPerf', min: 0, max: 100 },
  '--desktop-min-perf': { field: 'desktopMinPerf', min: 0, max: 100 },
  '--mobile-max-long-tasks': {
    field: 'mobileMaxLongTasks',
    min: 0,
    max: 1000,
    transform: (n) => Math.round(n),
  },
  '--desktop-max-long-tasks': {
    field: 'desktopMaxLongTasks',
    min: 0,
    max: 1000,
    transform: (n) => Math.round(n),
  },
  '--cpu-slowdown': { field: 'cpuSlowdown', min: 0.5, max: 20 },
  '--noise-retries': {
    field: 'noiseRetries',
    min: 0,
    max: 5,
    transform: (n) => Math.round(n),
  },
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

export const MAIN_VALUE_FLAGS: readonly string[] = [
  '--lang',
  '-c',
  '--config',
  '--url',
  '--path',
  '--serve-dir',
  '--bridge',
  '--start',
  '--preset',
  '--site-profile',
  '--device',
  '--only',
  '--skip',
  '--rule',
  '--min-perf',
  '--min-a11y',
  '--min-bp',
  '--min-seo',
  '--max-long-tasks',
  '--mobile-min-perf',
  '--desktop-min-perf',
  '--mobile-max-long-tasks',
  '--desktop-max-long-tasks',
  '--cpu-slowdown',
  '--noise-retries',
  '--out-dir',
  '--html',
  '--chrome-path',
  '--timeout',
  '--keep',
];

const SHARED_SUBCOMMANDS: ReadonlySet<string> = new Set([
  'lang',
  'update',
  'uninstall',
]);

const VALID_PROBES: ReadonlySet<ProbeId> = new Set([
  'proto',
  'sec',
  'perf',
  'quality',
  'load',
]);

/** 根据首子命令作用域返回当前命令的带值旗标集合 (供 stripLangArgs 与 JSON 预探测共用) */
export function resolveRimValueFlags(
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
  return new Set(MAIN_VALUE_FLAGS);
}

/** 在 `--` 之前精确探测是否传入 `--json` (跳过带值旗标的值位) */
export function detectPreDashJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string>,
): boolean {
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') return true;
      if (tok === '--' || !tok.startsWith('-')) continue;
    }
    if (tok === '--') return false;
    if (tok === '--json') return true;
    if (valueFlags.has(tok)) expectValue = true;
  }
  return false;
}

export function splitFlagEquals(tok: string): {
  flag: string;
  inlineVal?: string;
} {
  const eq = tok.indexOf('=');
  if (eq <= 0 || !tok.startsWith('--')) return { flag: tok };
  return { flag: tok.slice(0, eq), inlineVal: tok.slice(eq + 1) };
}

export function parseProbeList(
  raw: string,
  flag: string,
  locale: Locale,
): readonly ProbeId[] | string {
  const parts = raw
    .split(',')
    .map((p) => p.trim().toLowerCase())
    .filter((p) => p !== '');
  if (parts.length === 0) {
    return t(
      locale,
      `${flag} 不能为空 (可选: proto, sec, perf, quality, load)`,
      `${flag} cannot be empty (choices: proto, sec, perf, quality, load)`,
    );
  }
  const out: ProbeId[] = [];
  const seen = new Set<string>();
  for (const part of parts) {
    if (!VALID_PROBES.has(part as ProbeId)) {
      return t(
        locale,
        `${flag} 包含非法探针名: ${part} (可选: proto, sec, perf, quality, load)`,
        `${flag} contains invalid probe: ${part} (choices: proto, sec, perf, quality, load)`,
      );
    }
    if (!seen.has(part)) {
      seen.add(part);
      out.push(part as ProbeId);
    }
  }
  return out;
}

export function parseRuleList(
  raw: string,
  locale: Locale,
): readonly string[] | string {
  const parts = raw
    .split(',')
    .map((p) => p.trim())
    .filter((p) => p !== '');
  if (parts.length === 0) {
    return t(
      locale,
      '--rule 不能为空 (示例: --rule sec:hsts 或 --rule perf:mobile:long-tasks)',
      '--rule cannot be empty (e.g. --rule sec:hsts or --rule perf:mobile:long-tasks)',
    );
  }
  for (const part of parts) {
    if (/[\0\r\n]/.test(part)) {
      return t(
        locale,
        '--rule 包含非法控制字符',
        '--rule contains forbidden control characters',
      );
    }
  }
  return parts;
}

export function parseBoundedNum(
  raw: string,
  flag: string,
  min: number,
  max: number,
  locale: Locale,
): number | string {
  const trimmed = raw.trim();
  const num = Number(trimmed);
  if (trimmed === '' || !Number.isFinite(num) || num < min || num > max) {
    return t(
      locale,
      `${flag} 需要 [${min}, ${max}] 范围内的数值, 收到: ${raw}`,
      `${flag} requires a number in [${min}, ${max}], received: ${raw}`,
    );
  }
  return num;
}

export function parsePresetValue(
  raw: string,
  locale: Locale,
): AuditPreset | string {
  const norm = raw.trim().toLowerCase();
  if (norm === 'quick' || norm === 'ci' || norm === 'full') return norm;
  return t(
    locale,
    `--preset 非法值: ${raw} (仅支持 quick | ci | full; 设备档位请用 --device mobile|desktop|both)`,
    `Invalid --preset value: ${raw} (expected quick | ci | full; use --device for mobile|desktop|both)`,
  );
}

export function parseSiteProfileValue(
  raw: string,
  locale: Locale,
): SiteProfile | string {
  const norm = raw.trim().toLowerCase();
  if (norm === 'landing' || norm === 'app' || norm === 'docs-spa') return norm;
  return t(
    locale,
    `--site-profile 非法值: ${raw} (仅支持 landing | app | docs-spa)`,
    `Invalid --site-profile value: ${raw} (expected landing | app | docs-spa)`,
  );
}

export function parseDeviceValue(
  raw: string,
  locale: Locale,
): readonly DeviceMode[] | string {
  const norm = raw.trim().toLowerCase();
  if (norm === 'mobile') return ['mobile'];
  if (norm === 'desktop') return ['desktop'];
  if (norm === 'both') return ['mobile', 'desktop'];
  return t(
    locale,
    `--device 非法值: ${raw} (仅支持 mobile | desktop | both)`,
    `Invalid --device value: ${raw} (expected mobile | desktop | both)`,
  );
}

/** 提取首共享子命令 (lang / update / uninstall), 允许其前出现 --json */
export function extractSharedSubcommand(argv: readonly string[]): {
  command: 'lang' | 'update' | 'uninstall';
  json: boolean;
  rest: string[];
} | null {
  let json = false;
  let i = 0;
  while (i < argv.length && argv[i] === '--json') {
    json = true;
    i += 1;
  }
  const head = argv[i];
  if (head === undefined || !SHARED_SUBCOMMANDS.has(head)) return null;
  const sub = head as 'lang' | 'update' | 'uninstall';
  let valueFlags: ReadonlySet<string> = new Set();
  if (sub === 'update') valueFlags = new Set(UPDATE_VALUE_FLAGS);
  else if (sub === 'uninstall') valueFlags = new Set(UNINSTALL_VALUE_FLAGS);

  const rest: string[] = [];
  let afterDash = false;
  let expectValue = false;
  for (const tok of argv.slice(i + 1)) {
    if (afterDash) {
      rest.push(tok);
      continue;
    }
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') {
        json = true;
        rest.push(tok);
        continue;
      }
      if (tok === '--' || !tok.startsWith('-')) {
        rest.push(tok);
        continue;
      }
    }
    if (tok === '--') {
      afterDash = true;
      rest.push(tok);
      continue;
    }
    if (tok === '--json') {
      json = true;
      continue;
    }
    if (valueFlags.has(tok)) expectValue = true;
    rest.push(tok);
  }
  return { command: sub, json, rest };
}

/**
 * `@iyowei/site-gate-cli` 参数解析辅助函数 (值解析、共享子命令剥离与 `--json` 预探测)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import type { GateKind, LighthousePreset } from '@iyowei/site-gate';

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
  '--only',
  '--skip',
  '--min-perf',
  '--min-a11y',
  '--min-bp',
  '--min-seo',
  '--max-long-tasks',
  '--cpu-slowdown',
  '--out-dir',
  '--chrome-path',
  '--timeout',
];

const SHARED_SUBCOMMANDS: ReadonlySet<string> = new Set([
  'lang',
  'update',
  'uninstall',
]);

/** 根据首子命令作用域返回当前命令的带值旗标集合 (供 stripLangArgs 与 JSON 预探测共用) */
export function resolveSiteGateValueFlags(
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

export function parseGateList(
  raw: string,
  flag: string,
  locale: Locale,
): readonly GateKind[] | string {
  const parts = raw
    .split(',')
    .map((p) => p.trim().toLowerCase())
    .filter((p) => p !== '');
  if (parts.length === 0) {
    return t(
      locale,
      `${flag} 不能为空 (可选: http, lighthouse, smoke)`,
      `${flag} cannot be empty (choices: http, lighthouse, smoke)`,
    );
  }
  const out: GateKind[] = [];
  const seen = new Set<string>();
  for (const part of parts) {
    if (part !== 'http' && part !== 'lighthouse' && part !== 'smoke') {
      return t(
        locale,
        `${flag} 包含非法闸门名: ${part} (可选: http, lighthouse, smoke)`,
        `${flag} contains invalid gate: ${part} (choices: http, lighthouse, smoke)`,
      );
    }
    if (!seen.has(part)) {
      seen.add(part);
      out.push(part);
    }
  }
  return out;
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
): readonly LighthousePreset[] | string {
  const norm = raw.trim().toLowerCase();
  if (norm === 'mobile') return ['mobile'];
  if (norm === 'desktop') return ['desktop'];
  if (norm === 'both') return ['mobile', 'desktop'];
  return t(
    locale,
    `--preset 非法值: ${raw} (仅支持 mobile | desktop | both)`,
    `Invalid --preset value: ${raw} (expected mobile | desktop | both)`,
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

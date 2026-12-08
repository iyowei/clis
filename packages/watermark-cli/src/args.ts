/**
 * `@iyowei/watermark-cli` 命令行参数解析 (零依赖, 原生双语报错)。
 * 语法层只负责「取值与类型」; 取值范围等语义校验统一交给 `@iyowei/watermark` (单一事实源)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { type WatermarkPosition } from '@iyowei/watermark';

export interface CliOptions {
  help: boolean;
  version: boolean;
  positional: string[];
  out?: string;
  scale?: number;
  opacity?: number;
  gap?: number;
  quality?: number;
  position?: WatermarkPosition;
}

export type ParseResult =
  { ok: true; options: CliOptions } | { ok: false; message: string };

type ValueKey = 'out' | 'scale' | 'opacity' | 'position' | 'gap' | 'quality';

const LONG_VALUE: Readonly<Record<string, ValueKey>> = {
  '--out': 'out',
  '--scale': 'scale',
  '--opacity': 'opacity',
  '--position': 'position',
  '--gap': 'gap',
  '--quality': 'quality',
};

const SHORT_VALUE: Readonly<Record<string, ValueKey>> = {
  '-o': 'out',
  '-s': 'scale',
  '-O': 'opacity',
  '-p': 'position',
  '-g': 'gap',
  '-q': 'quality',
};

const RESERVED_FLAGS: ReadonlySet<string> = new Set([
  '--json',
  '--lang',
  '--help',
  '--version',
  '-h',
  '-V',
]);

/** 取值位置上出现的已知旗标视为漏写取值 (避免静默把 `--json` / `--lang` 等当文件名或位置) */
function looksLikeFlag(raw: string): boolean {
  return (
    RESERVED_FLAGS.has(raw) ||
    raw.startsWith('--lang=') ||
    LONG_VALUE[raw.split('=')[0]!] !== undefined ||
    SHORT_VALUE[raw] !== undefined
  );
}

/** 带值旗标集合 (供 `--json` / `--lang` 剥离阶段识别「旗标取值」边界) */
export const WATERMARK_VALUE_FLAGS: ReadonlySet<string> = new Set([
  ...Object.keys(LONG_VALUE),
  ...Object.keys(SHORT_VALUE),
]);

/** 严格数值解析: 拒绝空串 / 空白 / 十六进制 / NaN / Infinity */
export function parseStrictNumber(raw: string): number | undefined {
  const text = raw.trim();
  if (text === '' || /^[+-]?0[xob]/i.test(text)) return undefined;
  const n = Number(text);
  return Number.isFinite(n) ? n : undefined;
}

/** `x,y` 坐标优先, 否则按命名位置原样交给 API 校验 */
export function parsePositionText(raw: string): WatermarkPosition {
  const parts = raw.split(',');
  if (parts.length === 2) {
    const x = parseStrictNumber(parts[0]!);
    const y = parseStrictNumber(parts[1]!);
    if (x !== undefined && y !== undefined) return { x, y };
  }
  return raw as WatermarkPosition;
}

function assign(
  opts: CliOptions,
  key: ValueKey,
  flag: string,
  raw: string,
  locale: Locale,
): string | undefined {
  if (key === 'out') {
    if (raw === '') {
      return t(locale, '--out 不能为空', '--out must not be empty');
    }
    opts.out = raw;
    return undefined;
  }
  if (key === 'position') {
    opts.position = parsePositionText(raw);
    return undefined;
  }
  const n = parseStrictNumber(raw);
  if (n === undefined) {
    return t(
      locale,
      `${flag} 需要数值, 收到 "${raw}"`,
      `${flag} expects a number, got "${raw}"`,
    );
  }
  opts[key] = n;
  return undefined;
}

/** 解析 `peelJson` / `stripLangArgs` 之后的参数 (不含 `lang` / `update` / `uninstall` 子命令) */
export function parseArgs(
  argv: readonly string[],
  locale: Locale,
): ParseResult {
  const opts: CliOptions = { help: false, version: false, positional: [] };
  let afterDash = false;
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (afterDash || tok === '-' || !tok.startsWith('-')) {
      opts.positional.push(tok);
      continue;
    }
    if (tok === '--') {
      afterDash = true;
      continue;
    }
    if (tok === '-h' || tok === '--help') {
      opts.help = true;
      continue;
    }
    if (tok === '-V' || tok === '--version') {
      opts.version = true;
      continue;
    }
    let flag = tok;
    let key: ValueKey | undefined;
    let inline: string | undefined;
    if (tok.startsWith('--')) {
      const eq = tok.indexOf('=');
      if (eq !== -1) {
        flag = tok.slice(0, eq);
        inline = tok.slice(eq + 1);
      }
      key = LONG_VALUE[flag];
    } else if (tok.length > 2) {
      flag = tok.slice(0, 2);
      inline = tok.slice(2).replace(/^=/, '');
      key = SHORT_VALUE[flag];
    } else {
      key = SHORT_VALUE[tok];
    }
    if (key === undefined) {
      return {
        ok: false,
        message: t(locale, `未知参数: ${tok}`, `Unknown argument: ${tok}`),
      };
    }
    let raw = inline;
    if (raw === undefined) {
      raw = argv[i + 1];
      if (raw === undefined || looksLikeFlag(raw)) {
        return {
          ok: false,
          message: t(locale, `${flag} 缺少取值`, `${flag} requires a value`),
        };
      }
      i += 1;
    }
    const err = assign(opts, key, flag, raw, locale);
    if (err !== undefined) return { ok: false, message: err };
  }
  return { ok: true, options: opts };
}

/**
 * `@iyowei/slim-cli` 命令行参数解析（零依赖、原生双语报错）。
 * 语法层只负责「旗标解析与数值形态」；语义与取值范围校验统一由 `@iyowei/slim` 把守。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import type { JpegMode, PngMode, VariantMode } from '@iyowei/slim';

export interface CliOptions {
  help: boolean;
  version: boolean;
  positional: string[];
  out?: string;
  lossy: boolean;
  pngMode?: PngMode;
  jpegMode?: JpegMode;
  variants: boolean;
  variantMode?: VariantMode;
  verify: boolean;
  jpegQuality?: number;
  webpQuality?: number;
  avifQuality?: number;
  recursive: boolean;
  concurrency?: number;
  dryRun: boolean;
}

export type ParseResult =
  { ok: true; options: CliOptions } | { ok: false; message: string };

type ValueKey =
  | 'out'
  | 'pngMode'
  | 'jpegMode'
  | 'variantMode'
  | 'jpegQuality'
  | 'webpQuality'
  | 'avifQuality'
  | 'concurrency';

const LONG_VALUE: Readonly<Record<string, ValueKey>> = {
  '--out': 'out',
  '--png-mode': 'pngMode',
  '--jpeg-mode': 'jpegMode',
  '--variant-mode': 'variantMode',
  '--jpeg-quality': 'jpegQuality',
  '--webp-quality': 'webpQuality',
  '--avif-quality': 'avifQuality',
  '--concurrency': 'concurrency',
};

const SHORT_VALUE: Readonly<Record<string, ValueKey>> = {
  '-o': 'out',
};

const BOOL_FLAGS: ReadonlySet<string> = new Set([
  '--lossy',
  '--variants',
  '--verify',
  '--no-recursive',
  '--dry-run',
  '-n',
]);

const RESERVED_FLAGS: ReadonlySet<string> = new Set([
  '--json',
  '--lang',
  '--help',
  '--version',
  '-h',
  '-V',
  ...BOOL_FLAGS,
]);

function looksLikeFlag(raw: string): boolean {
  return (
    RESERVED_FLAGS.has(raw) ||
    raw.startsWith('--lang=') ||
    LONG_VALUE[raw.split('=')[0]!] !== undefined ||
    SHORT_VALUE[raw] !== undefined
  );
}

/** 带值旗标集合（供 `--json` / `--lang` 剥离阶段识别取值边界） */
export const SLIM_VALUE_FLAGS: ReadonlySet<string> = new Set([
  ...Object.keys(LONG_VALUE),
  ...Object.keys(SHORT_VALUE),
]);

/** 严格整数解析：拒绝空串 / 空白 / 浮点 / 十六进制 / NaN */
export function parseStrictInt(raw: string): number | undefined {
  const text = raw.trim();
  if (!/^[+-]?\d+$/.test(text)) return undefined;
  const n = Number(text);
  return Number.isSafeInteger(n) ? n : undefined;
}

function assign(
  opts: CliOptions,
  key: ValueKey,
  flag: string,
  raw: string,
  locale: Locale,
): string | undefined {
  if (key === 'out') {
    if (raw.trim() === '') {
      return t(locale, '--out 不能为空', '--out must not be empty');
    }
    opts.out = raw;
    return undefined;
  }
  if (key === 'pngMode') {
    opts.pngMode = raw as PngMode;
    return undefined;
  }
  if (key === 'jpegMode') {
    opts.jpegMode = raw as JpegMode;
    return undefined;
  }
  if (key === 'variantMode') {
    opts.variantMode = raw as VariantMode;
    return undefined;
  }
  const n = parseStrictInt(raw);
  if (n === undefined) {
    return t(
      locale,
      `${flag} 需要整数, 收到 "${raw}"`,
      `${flag} expects an integer, got "${raw}"`,
    );
  }
  opts[key] = n;
  return undefined;
}

/** 解析剥离 `--lang` / `--json` 之后的参数（不含 `lang` / `update` / `uninstall` 子命令） */
export function parseArgs(
  argv: readonly string[],
  locale: Locale,
): ParseResult {
  const opts: CliOptions = {
    help: false,
    version: false,
    positional: [],
    lossy: false,
    variants: false,
    verify: false,
    recursive: true,
    dryRun: false,
  };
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
    if (tok === '--lossy') {
      opts.lossy = true;
      continue;
    }
    if (tok === '--variants') {
      opts.variants = true;
      continue;
    }
    if (tok === '--verify') {
      opts.verify = true;
      continue;
    }
    if (tok === '--no-recursive') {
      opts.recursive = false;
      continue;
    }
    if (tok === '-n' || tok === '--dry-run') {
      opts.dryRun = true;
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

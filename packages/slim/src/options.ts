import { SlimError } from './errors.ts';
import type {
  NormalizedSlimOptions,
  SlimBufferOptions,
  SlimLocale,
} from './types.ts';

function msg(locale: SlimLocale, zh: string, en: string): string {
  return locale === 'zh' ? zh : en;
}

function clampInt(
  value: number | undefined,
  fallback: number,
  min: number,
  max: number,
  name: string,
  locale: SlimLocale,
): number {
  if (value === undefined) return fallback;
  if (!Number.isFinite(value) || !Number.isInteger(value)) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        locale,
        `参数 ${name} 必须为整数 (${min}..${max})，收到: ${String(value)}`,
        `Option ${name} must be an integer in ${min}..${max}, got: ${String(value)}`,
      ),
    );
  }
  if (value < min || value > max) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        locale,
        `参数 ${name} 超出范围 (${min}..${max})，收到: ${String(value)}`,
        `Option ${name} out of range (${min}..${max}), got: ${String(value)}`,
      ),
    );
  }
  return value;
}

export type NormalizedBufferOptions = Omit<
  NormalizedSlimOptions,
  'out' | 'recursive' | 'dryRun' | 'concurrency'
>;

export function normalizeBufferOptions(
  options: SlimBufferOptions = {},
): NormalizedBufferOptions {
  const locale: SlimLocale = options.locale === 'zh' ? 'zh' : 'en';
  const mode = options.mode ?? 'lossless';
  if (mode !== 'lossless' && mode !== 'lossy') {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        locale,
        `不支持的压缩模式: ${String(mode)}（允许值: lossless | lossy）`,
        `Unsupported mode: ${String(mode)} (expected lossless | lossy)`,
      ),
    );
  }
  const pngMode =
    options.pngMode ?? (mode === 'lossless' ? 'lossless' : 'palette');
  if (pngMode !== 'lossless' && pngMode !== 'palette') {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        locale,
        `不支持的 PNG 模式: ${String(pngMode)}（允许值: lossless | palette）`,
        `Unsupported pngMode: ${String(pngMode)} (expected lossless | palette)`,
      ),
    );
  }
  const jpegMode =
    options.jpegMode ?? (mode === 'lossless' ? 'lossless' : 'mozjpeg');
  if (jpegMode !== 'lossless' && jpegMode !== 'mozjpeg') {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        locale,
        `不支持的 JPEG 模式: ${String(jpegMode)}（允许值: lossless | mozjpeg）`,
        `Unsupported jpegMode: ${String(jpegMode)} (expected lossless | mozjpeg)`,
      ),
    );
  }
  const variantMode = options.variantMode ?? 'auto';
  if (
    variantMode !== 'auto' &&
    variantMode !== 'lossless' &&
    variantMode !== 'visual'
  ) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        locale,
        `不支持的衍生格式模式: ${String(variantMode)}（允许值: auto | lossless | visual）`,
        `Unsupported variantMode: ${String(variantMode)} (expected auto | lossless | visual)`,
      ),
    );
  }

  return {
    mode,
    pngMode,
    jpegMode,
    stripMetadata: options.stripMetadata,
    preserveIcc: options.preserveIcc ?? true,
    preserveOrientation: options.preserveOrientation ?? true,
    jpegQuality: clampInt(
      options.jpegQuality,
      82,
      1,
      100,
      'jpegQuality',
      locale,
    ),
    webpQuality: clampInt(
      options.webpQuality,
      80,
      1,
      100,
      'webpQuality',
      locale,
    ),
    webpEffort: clampInt(options.webpEffort, 6, 0, 6, 'webpEffort', locale),
    avifQuality: clampInt(
      options.avifQuality,
      52,
      1,
      100,
      'avifQuality',
      locale,
    ),
    avifEffort: clampInt(options.avifEffort, 6, 0, 9, 'avifEffort', locale),
    variants: options.variants === true,
    variantMode,
    verify: options.verify === true,
    locale,
  };
}

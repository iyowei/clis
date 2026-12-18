import { performance } from 'node:perf_hooks';

import type { Metadata } from 'sharp';

import {
  loadNapiImage,
  loadSharp,
  pngRowFilters,
  withEncoderSlot,
} from './engines.ts';
import { SlimError } from './errors.ts';
import {
  extractJpegAppSegments,
  spliceJpegSegmentsAfterApp0,
} from './jpeg-segments.ts';
import {
  type NormalizedBufferOptions,
  normalizeBufferOptions,
} from './options.ts';
import type {
  ImageFormat,
  OptimizeLosslessJpegOptions,
  OptimizeLosslessPngOptions,
  SlimBufferOptions,
  SlimBufferResult,
  SlimLocale,
  SlimVariantBuffer,
} from './types.ts';

export { normalizeBufferOptions } from './options.ts';

/** 单张图片像素上限 (约 256 MiB 解码后 RGBA 峰值, 覆盖 8K 画布同时防像素炸弹 OOM) */
export const MAX_INPUT_PIXELS = 64_000_000;

function msg(locale: SlimLocale, zh: string, en: string): string {
  return locale === 'zh' ? zh : en;
}

function detectImageFormat(
  sharpFormat: string | undefined,
  buf: Buffer,
): ImageFormat | null {
  if (sharpFormat === 'png') return 'png';
  if (sharpFormat === 'jpeg') return 'jpeg';
  if (sharpFormat === 'webp') return 'webp';
  if (sharpFormat === 'heif') {
    const head = buf.subarray(0, Math.min(64, buf.length)).toString('ascii');
    if (head.includes('avif') || head.includes('avis')) return 'avif';
  }
  return null;
}

/**
 * 校验两张图片解压后像素是否 100% 逐比特一致：
 * - JPEG 校验原始解码 RGB/灰度通道（无 Alpha 通道）；
 * - PNG / WebP / AVIF 统一按 RGBA 4 通道逐比特比对。
 */
export async function verifyPixelBitExact(
  before: Buffer,
  after: Buffer,
  channelMode: 'rgba' | 'raw' = 'rgba',
): Promise<boolean> {
  const sharp = await loadSharp();
  const decode = async (buf: Buffer): Promise<Buffer> => {
    const pipe = sharp(buf);
    return channelMode === 'rgba'
      ? pipe.ensureAlpha().raw().toBuffer()
      : pipe.raw().toBuffer();
  };
  // 顺序解码: 避免两路整帧原生解码 + 原始缓冲同时驻留造成的瞬时峰值翻倍
  const a = await decode(before);
  const b = await decode(after);
  return a.equals(b);
}

/**
 * 100% 数学像素级无损 PNG 极限压缩：
 * `sharp`（`libpng` 逐行自适应滤波 + `zlib-ng` L9）与原生 Rust `oxipng`（全 5 种行滤波器搜索 + 位深/色彩/灰度/调色板无损归约 + `libdeflater` 重压）双引擎竞速取体积最小者。
 */
export async function optimizeLosslessPng(
  input: Buffer,
  options?: OptimizeLosslessPngOptions,
): Promise<Buffer> {
  const sharp = await loadSharp();
  const napi = await loadNapiImage();
  const meta = await sharp(input).metadata();
  const needsRotate = Boolean(meta.orientation && meta.orientation !== 1);
  const hasIcc = Boolean(meta.icc && meta.icc.length > 0);
  const strip = options?.stripMetadata ?? !hasIcc;

  let sharpPipe = sharp(input);
  if (needsRotate) sharpPipe = sharpPipe.rotate();
  if (hasIcc && !strip) sharpPipe = sharpPipe.keepIccProfile();

  const sharpLossless = await withEncoderSlot(() =>
    sharpPipe
      .png({
        compressionLevel: 9,
        adaptiveFiltering: true,
        palette: false,
      })
      .toBuffer(),
  );

  const candidates: Buffer[] = needsRotate
    ? [sharpLossless]
    : [input, sharpLossless];

  const oxiOpts = {
    filter: pngRowFilters(napi),
    bitDepthReduction: true,
    colorTypeReduction: true,
    paletteReduction: true,
    grayscaleReduction: true,
    idatRecoding: true,
    strip,
  };

  const oxiTasks: Promise<Buffer | null>[] = [
    withEncoderSlot(() =>
      napi.losslessCompressPng(sharpLossless, oxiOpts).catch(() => null),
    ),
  ];
  if (!needsRotate) {
    oxiTasks.push(
      withEncoderSlot(() =>
        napi.losslessCompressPng(input, oxiOpts).catch(() => null),
      ),
    );
  }

  for (const buf of await Promise.all(oxiTasks)) {
    if (buf && buf.length > 0) candidates.push(buf);
  }

  let best = candidates[0]!;
  for (let i = 1; i < candidates.length; i += 1) {
    const candidate = candidates[i]!;
    if (candidate.length < best.length) best = candidate;
  }
  return best;
}

/**
 * 100% 数学像素级无损 JPEG 优化（零二次有损重编码）：
 * 基于 `@napi-rs/image` 内置 `mozjpeg` 无损 DCT 系数转码，转为 Progressive 渐进扫描并重算最优霍夫曼表、剥离冗余 EXIF/IPTC，
 * 同时按 JFIF 规范完整回插原始 `APP2` ICC 色域（如 Adobe RGB 1998 / Display P3）与非正立 `APP1` EXIF 方向。
 */
export async function optimizeLosslessJpeg(
  input: Buffer,
  options?: OptimizeLosslessJpegOptions,
): Promise<Buffer> {
  const sharp = await loadSharp();
  const napi = await loadNapiImage();
  const preserveIcc = options?.preserveIcc ?? true;
  const preserveOrientation = options?.preserveOrientation ?? true;
  const meta = await sharp(input).metadata();
  const hasNonDefaultOrientation = Boolean(
    meta.orientation && meta.orientation !== 1,
  );

  const preservedSegments = extractJpegAppSegments(input, {
    icc: preserveIcc && Boolean(meta.icc && meta.icc.length > 0),
    exif: preserveOrientation && hasNonDefaultOrientation,
  });

  const transcoded = await withEncoderSlot(() =>
    napi.compressJpeg(input, {
      quality: 100,
      optimizeScans: true,
    }),
  );
  if (
    transcoded.length < 2 ||
    transcoded[0] !== 0xff ||
    transcoded[1] !== 0xd8
  ) {
    return input;
  }

  const candidate = spliceJpegSegmentsAfterApp0(transcoded, preservedSegments);
  const maxAllowed =
    meta.isProgressive === true
      ? input.length - 1
      : Math.ceil(input.length * 1.02);
  return candidate.length <= maxAllowed ? candidate : input;
}

interface PrimaryOutcome {
  output: Buffer;
  lossless: boolean;
  progressive: boolean;
}

async function encodePrimary(
  input: Buffer,
  format: ImageFormat,
  meta: Metadata,
  hasIcc: boolean,
  opts: NormalizedBufferOptions,
): Promise<PrimaryOutcome> {
  const sharp = await loadSharp();
  let output: Buffer = input;
  let lossless = true;
  let progressive = meta.isProgressive === true;

  if (format === 'png') {
    progressive = false;
    if (opts.pngMode === 'lossless') {
      const opt = await optimizeLosslessPng(input, {
        stripMetadata: opts.stripMetadata,
      });
      if (opt.length < input.length) output = opt;
    } else {
      let pipe = sharp(input).rotate();
      if (hasIcc && opts.preserveIcc) pipe = pipe.keepIccProfile();
      const paletteBuf = await withEncoderSlot(() =>
        pipe.png({ compressionLevel: 9, palette: true, effort: 8 }).toBuffer(),
      );
      if (paletteBuf.length < input.length) output = paletteBuf;
      lossless = false;
    }
    return { output, lossless, progressive };
  }

  if (format === 'jpeg') {
    if (opts.jpegMode === 'lossless') {
      const losslessJpg = await optimizeLosslessJpeg(input, {
        preserveIcc: opts.preserveIcc,
        preserveOrientation: opts.preserveOrientation,
      });
      if (losslessJpg !== input) {
        output = losslessJpg;
        progressive = true;
      }
    } else {
      let pipe = sharp(input).rotate();
      if (hasIcc && opts.preserveIcc) pipe = pipe.keepIccProfile();
      const mozBuf = await withEncoderSlot(() =>
        pipe
          .jpeg({ quality: opts.jpegQuality, progressive: true, mozjpeg: true })
          .toBuffer(),
      );
      if (mozBuf.length <= Math.ceil(input.length * 1.02)) {
        output = mozBuf;
        progressive = true;
      }
      lossless = false;
    }
    return { output, lossless, progressive };
  }

  let pipe = sharp(input).rotate();
  if (hasIcc && opts.preserveIcc) pipe = pipe.keepIccProfile();
  const isLossless = opts.mode === 'lossless';
  const encodePipe = (): Promise<Buffer> =>
    withEncoderSlot(() =>
      format === 'webp'
        ? pipe
            .webp(
              isLossless
                ? { lossless: true, effort: opts.webpEffort }
                : { quality: opts.webpQuality, effort: opts.webpEffort },
            )
            .toBuffer()
        : pipe
            .avif(
              isLossless
                ? { lossless: true, effort: opts.avifEffort }
                : { quality: opts.avifQuality, effort: opts.avifEffort },
            )
            .toBuffer(),
    );
  const encoded = await encodePipe();
  if (encoded.length < input.length) output = encoded;
  return { output, lossless: isLossless, progressive };
}

async function encodeModernVariants(
  input: Buffer,
  primary: Buffer,
  format: 'png' | 'jpeg',
  hasIcc: boolean,
  opts: NormalizedBufferOptions,
): Promise<{ avif?: SlimVariantBuffer; webp?: SlimVariantBuffer }> {
  const sharp = await loadSharp();
  const variantLossless =
    opts.variantMode === 'lossless' ||
    (opts.variantMode === 'auto' &&
      format === 'png' &&
      opts.pngMode === 'lossless');

  const source = variantLossless ? primary : input;
  let avifPipe = sharp(source);
  let webpPipe = sharp(source);
  if (!variantLossless) {
    avifPipe = avifPipe.rotate();
    webpPipe = webpPipe.rotate();
  }
  if (hasIcc && opts.preserveIcc) {
    avifPipe = avifPipe.keepIccProfile();
    webpPipe = webpPipe.keepIccProfile();
  }

  const [avifBuf, webpBuf] = await Promise.all([
    withEncoderSlot(() =>
      avifPipe
        .avif(
          variantLossless
            ? { lossless: true, effort: opts.avifEffort }
            : { quality: opts.avifQuality, effort: opts.avifEffort },
        )
        .toBuffer(),
    ),
    withEncoderSlot(() =>
      webpPipe
        .webp(
          variantLossless
            ? { lossless: true, effort: opts.webpEffort }
            : { quality: opts.webpQuality, effort: opts.webpEffort },
        )
        .toBuffer(),
    ),
  ]);

  const variants: { avif?: SlimVariantBuffer; webp?: SlimVariantBuffer } = {};
  if (webpBuf.length < primary.length) {
    let verified: boolean | undefined;
    if (opts.verify && variantLossless) {
      if (!(await verifyPixelBitExact(source, webpBuf, 'rgba'))) {
        throw new SlimError(
          'VERIFY_FAILED',
          msg(
            opts.locale,
            '无损 WebP 变体像素校验失败',
            'Lossless WebP variant pixel verification failed',
          ),
        );
      }
      verified = true;
    }
    variants.webp = {
      format: 'webp',
      data: webpBuf,
      bytes: webpBuf.length,
      lossless: variantLossless,
      ...(verified !== undefined ? { verified } : {}),
    };
  }

  const avifMaxBytes = variants.webp
    ? Math.min(primary.length, variants.webp.bytes)
    : primary.length;
  if (avifBuf.length < avifMaxBytes) {
    let verified: boolean | undefined;
    if (opts.verify && variantLossless) {
      if (!(await verifyPixelBitExact(source, avifBuf, 'rgba'))) {
        throw new SlimError(
          'VERIFY_FAILED',
          msg(
            opts.locale,
            '无损 AVIF 变体像素校验失败',
            'Lossless AVIF variant pixel verification failed',
          ),
        );
      }
      verified = true;
    }
    variants.avif = {
      format: 'avif',
      data: avifBuf,
      bytes: avifBuf.length,
      lossless: variantLossless,
      ...(verified !== undefined ? { verified } : {}),
    };
  }
  return variants;
}

/**
 * 对单张图片 Buffer 执行压缩（默认 100% 数学像素级无损），可选生成三阶渐进式 `.avif` / `.webp` 变体与逐比特核验。
 */
export async function slimBuffer(
  input: Buffer,
  options: SlimBufferOptions = {},
): Promise<SlimBufferResult> {
  const startedAt = performance.now();
  const opts = normalizeBufferOptions(options);
  if (!Buffer.isBuffer(input) || input.length === 0) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        opts.locale,
        '输入图片 Buffer 不能为空',
        'Input image buffer must be non-empty',
      ),
    );
  }

  const sharp = await loadSharp();
  let meta: Metadata;
  try {
    meta = await sharp(input).metadata();
  } catch (error) {
    throw new SlimError(
      'UNSUPPORTED_FORMAT',
      msg(
        opts.locale,
        `无法解码输入图片: ${error instanceof Error ? error.message : String(error)}`,
        `Unable to decode input image: ${error instanceof Error ? error.message : String(error)}`,
      ),
      { cause: error },
    );
  }

  const width = meta.width ?? 0;
  const height = meta.height ?? 0;
  if (width * height > MAX_INPUT_PIXELS) {
    throw new SlimError(
      'INVALID_ARGUMENT',
      msg(
        opts.locale,
        `输入图片像素数超过上限 (${width}×${height} > ${MAX_INPUT_PIXELS} 像素)`,
        `Input image exceeds pixel limit (${width}×${height} > ${MAX_INPUT_PIXELS} pixels)`,
      ),
    );
  }

  const format = detectImageFormat(meta.format, input);
  if (format === null) {
    throw new SlimError(
      'UNSUPPORTED_FORMAT',
      msg(
        opts.locale,
        `不支持的图片格式: ${meta.format ?? 'unknown'}（仅支持 PNG / JPEG / WebP / AVIF）`,
        `Unsupported image format: ${meta.format ?? 'unknown'} (supported: PNG, JPEG, WebP, AVIF)`,
      ),
    );
  }

  const hasIcc = Boolean(meta.icc && meta.icc.length > 0);
  const { output, lossless, progressive } = await encodePrimary(
    input,
    format,
    meta,
    hasIcc,
    opts,
  );

  let verified: boolean | undefined;
  if (opts.verify && lossless) {
    const channelMode = format === 'jpeg' ? 'raw' : 'rgba';
    if (!(await verifyPixelBitExact(input, output, channelMode))) {
      throw new SlimError(
        'VERIFY_FAILED',
        msg(
          opts.locale,
          `无损像素校验失败 (${format}): 压缩后解码像素与原图不一致`,
          `Lossless pixel verification failed (${format}): decoded pixels differ from original`,
        ),
      );
    }
    verified = true;
  }

  const variants =
    opts.variants && (format === 'png' || format === 'jpeg')
      ? await encodeModernVariants(input, output, format, hasIcc, opts)
      : {};

  const savedBytes = input.length - output.length;
  return {
    format,
    data: output,
    rawBytes: input.length,
    outputBytes: output.length,
    savedBytes,
    savedRatio: input.length > 0 ? savedBytes / input.length : 0,
    optimized: output !== input,
    lossless,
    progressive,
    ...(verified !== undefined ? { verified } : {}),
    variants,
    elapsedMs: performance.now() - startedAt,
  };
}

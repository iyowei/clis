/**
 * `@iyowei/slim`: 默认 100% 数学像素级无损的图片压缩核心库（PNG / JPEG / WebP / AVIF）。
 * - PNG：默认 `sharp(libpng+zlib-ng)` 与原生 Rust `oxipng(@napi-rs/image)` 双引擎竞速取最小，自动保留广色域 ICC；
 * - JPEG：默认 `@napi-rs/image` `mozjpeg` 零二次量化渐进式转码，自动回插保留 `APP2` ICC 与非正立 `APP1` EXIF 方向；
 * - 三阶衍生（`variants: true`）：PNG 源图全链路 100% 数学无损（`.webp` / `.avif` 强制 `lossless: true`），严格体积门控。
 */
export {
  MAX_INPUT_PIXELS,
  normalizeBufferOptions,
  optimizeLosslessJpeg,
  optimizeLosslessPng,
  slimBuffer,
  verifyPixelBitExact,
} from './codecs.ts';
export { SlimError, isSlimError, type SlimErrorCode } from './errors.ts';
export {
  DEFAULT_IMAGE_EXTENSIONS,
  MAX_INPUT_BYTES,
  normalizeSlimOptions,
  slim,
  slimFile,
} from './files.ts';
export {
  extractJpegAppSegments,
  spliceJpegSegmentsAfterApp0,
} from './jpeg-segments.ts';
export type {
  ImageFormat,
  JpegMode,
  NormalizedSlimOptions,
  OptimizeLosslessJpegOptions,
  OptimizeLosslessPngOptions,
  PngMode,
  SlimBufferOptions,
  SlimBufferResult,
  SlimFileResult,
  SlimLocale,
  SlimMode,
  SlimOptions,
  SlimResult,
  SlimSummary,
  SlimVariantBuffer,
  SlimVariantFileResult,
  VariantMode,
} from './types.ts';

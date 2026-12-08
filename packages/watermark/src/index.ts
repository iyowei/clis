/**
 * `@iyowei/watermark` 可编程 API 入口: 给图片贴图片水印 (libvips / sharp 引擎, Bun 优先, Node 兼容)。
 */
export { watermark, watermarkToBuffer } from './watermark.ts';
export {
  WatermarkError,
  isWatermarkError,
  type WatermarkErrorCode,
  type WatermarkLocale,
} from './errors.ts';
export {
  DEFAULT_GAP,
  DEFAULT_POSITION,
  DEFAULT_QUALITY,
  NAMED_POSITIONS,
  clipToPaper,
  normalizeOptions,
  normalizePosition,
  planPlacement,
  resolveOrigin,
  scaledSize,
  type ClipRegion,
  type NormalizedOptions,
} from './layout.ts';
export { OUTPUT_EXTENSIONS, formatFromExt } from './encode.ts';
export { decodeBmp, encodeBmp, isBmp, type RawImage } from './bmp.ts';
export type {
  ImageSource,
  MarkPlacement,
  NamedPosition,
  OutputFormat,
  PixelPosition,
  WatermarkBufferResult,
  WatermarkInfo,
  WatermarkOptions,
  WatermarkPosition,
  WatermarkResult,
} from './types.ts';

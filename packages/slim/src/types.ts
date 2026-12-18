export type SlimLocale = 'zh' | 'en';

export type ImageFormat = 'png' | 'jpeg' | 'webp' | 'avif';

/**
 * 顶层压缩模式预设：
 * - `'lossless'`（默认）：100% 数学像素级无损（PNG 双引擎无损竞速、JPEG 零二次量化渐进式保 ICC、WebP/AVIF 原图无损重压）；
 * - `'lossy'`：高压缩率视觉无损（JPEG 走 `mozjpeg`、PNG 走 `libimagequant` 8-bit 调色板量化、WebP/AVIF 走画质编码）。
 */
export type SlimMode = 'lossless' | 'lossy';

export type PngMode = 'lossless' | 'palette';
export type JpegMode = 'lossless' | 'mozjpeg';

/**
 * 衍生格式（`.avif` / `.webp`）编码策略：
 * - `'auto'`（默认）：PNG 源图强制全链路 100% 数学无损（`lossless: true`），JPEG 源图走视觉无损高压缩；
 * - `'lossless'`：所有源图的衍生 `.avif` / `.webp` 均强制 100% 数学无损；
 * - `'visual'`：所有源图的衍生 `.avif` / `.webp` 均走视觉无损画质编码。
 */
export type VariantMode = 'auto' | 'lossless' | 'visual';

export interface OptimizeLosslessPngOptions {
  /** 是否剥离非关键元数据块（默认自动：无 ICC 剥离，有 ICC 保留广色域） */
  stripMetadata?: boolean;
}

export interface OptimizeLosslessJpegOptions {
  /** 是否保留 `APP2` ICC 色彩配置（如 Adobe RGB / Display P3），默认 true */
  preserveIcc?: boolean;
  /** 当图片存在非正立 EXIF 方向（orientation !== 1）时是否保留 `APP1` EXIF，默认 true */
  preserveOrientation?: boolean;
}

export interface SlimBufferOptions {
  /** 顶层模式预设，默认 `'lossless'` */
  mode?: SlimMode;
  /** 单独覆写 PNG 模式（默认跟随 `mode`：`'lossless'` / `'palette'`） */
  pngMode?: PngMode;
  /** 单独覆写 JPEG 模式（默认跟随 `mode`：`'lossless'` / `'mozjpeg'`） */
  jpegMode?: JpegMode;
  /** 是否剥离 PNG 非关键元数据（默认自动按是否含 ICC 决定） */
  stripMetadata?: boolean;
  /** 是否保留 JPEG `APP2` ICC 色彩配置，默认 true */
  preserveIcc?: boolean;
  /** 是否在 JPEG 含非正立 EXIF 方向时保留 `APP1`，默认 true */
  preserveOrientation?: boolean;
  /** 有损 JPEG 画质（1-100），默认 82 */
  jpegQuality?: number;
  /** 有损 WebP 画质（1-100），默认 80 */
  webpQuality?: number;
  /** WebP 编码努力度（0-6），默认 6 */
  webpEffort?: number;
  /** 有损 AVIF 画质（1-100），默认 52 */
  avifQuality?: number;
  /** AVIF 编码努力度（0-9），默认 6 */
  avifEffort?: number;
  /** 是否生成 `.avif` / `.webp` 三阶渐进式衍生变体，默认 false */
  variants?: boolean;
  /** 衍生变体编码策略，默认 `'auto'` */
  variantMode?: VariantMode;
  /** 是否对无损产物执行解码后像素逐比特一致性核验，默认 false */
  verify?: boolean;
  /** 错误消息语言，默认 `'en'` */
  locale?: SlimLocale;
}

export interface SlimVariantBuffer {
  format: 'avif' | 'webp';
  data: Buffer;
  bytes: number;
  lossless: boolean;
  verified?: boolean;
}

export interface SlimBufferResult {
  format: ImageFormat;
  data: Buffer;
  rawBytes: number;
  outputBytes: number;
  savedBytes: number;
  savedRatio: number;
  optimized: boolean;
  lossless: boolean;
  progressive: boolean;
  verified?: boolean;
  variants: {
    avif?: SlimVariantBuffer;
    webp?: SlimVariantBuffer;
  };
  elapsedMs: number;
}

export interface SlimOptions extends SlimBufferOptions {
  /** 输出文件或目录（省略则就地原子写回） */
  out?: string;
  /** 递归扫描子目录，默认 true */
  recursive?: boolean;
  /** 仅计算压缩结果与节省统计，不写磁盘，默认 false */
  dryRun?: boolean;
  /** 并发处理数，默认 min(4, CPU 核数) */
  concurrency?: number;
}

export interface SlimVariantFileResult {
  format: 'avif' | 'webp';
  output: string;
  bytes: number;
  lossless: boolean;
  written: boolean;
  verified?: boolean;
}

export interface SlimFileResult {
  input: string;
  output: string;
  format: ImageFormat;
  rawBytes: number;
  outputBytes: number;
  savedBytes: number;
  savedRatio: number;
  optimized: boolean;
  written: boolean;
  lossless: boolean;
  progressive: boolean;
  verified?: boolean;
  variants: {
    avif?: SlimVariantFileResult;
    webp?: SlimVariantFileResult;
  };
  elapsedMs: number;
}

export interface SlimSummary {
  scanned: number;
  optimized: number;
  unchanged: number;
  written: number;
  avifWritten: number;
  webpWritten: number;
  rawBytes: number;
  outputBytes: number;
  savedBytes: number;
  savedRatio: number;
  avifBytes: number;
  webpBytes: number;
  verified: boolean;
  dryRun: boolean;
  elapsedMs: number;
}

export interface SlimResult {
  ok: true;
  mode: SlimMode;
  summary: SlimSummary;
  files: SlimFileResult[];
}

export interface NormalizedSlimOptions {
  mode: SlimMode;
  pngMode: PngMode;
  jpegMode: JpegMode;
  stripMetadata: boolean | undefined;
  preserveIcc: boolean;
  preserveOrientation: boolean;
  jpegQuality: number;
  webpQuality: number;
  webpEffort: number;
  avifQuality: number;
  avifEffort: number;
  variants: boolean;
  variantMode: VariantMode;
  verify: boolean;
  out: string | undefined;
  recursive: boolean;
  dryRun: boolean;
  concurrency: number;
  locale: SlimLocale;
}

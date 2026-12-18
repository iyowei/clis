/**
 * 水印合成主流程: 读取 → 解码尺寸 → 布局 → 单管线合成 → 原子落盘 / 输出字节。
 *
 * 性能要点 (libvips 惰性流水线):
 * - 水印只在可见区域物化 (缩放 → 裁切 → 透明度 → 原始像素), 内存上限随画布而非缩放后水印;
 * - 画布走流式 decode → composite → encode 单管线, 无中间格式往返;
 * - sharp 惰性动态导入, `--help` 等非合成路径零原生模块加载成本。
 */
import { resolve } from 'node:path';

import type { Sharp, SharpOptions } from 'sharp';

import { decodeBmp, encodeBmp, isBmp } from './bmp.ts';
import {
  applyEncoder,
  outputFormatFromInput,
  resolveOutputName,
} from './encode.ts';
import {
  WatermarkError,
  type WatermarkLocale,
  errorMessage,
  loc,
  throwIfAborted,
} from './errors.ts';
import { type ClipRegion, normalizeOptions, planPlacement } from './layout.ts';
import { type LoadedImage, MAX_INPUT_PIXELS, loadImage } from './source.ts';
import type {
  ImageSource,
  MarkPlacement,
  OutputFormat,
  WatermarkBufferResult,
  WatermarkOptions,
  WatermarkResult,
} from './types.ts';
import { writeAtomically } from './write.ts';

type SharpFactory = Awaited<typeof import('sharp')>['default'];

let sharpPromise: Promise<SharpFactory> | undefined;

async function loadSharp(
  locale: WatermarkLocale | undefined,
): Promise<SharpFactory> {
  sharpPromise ??= import('sharp').then((m) => m.default);
  try {
    return await sharpPromise;
  } catch (error) {
    sharpPromise = undefined;
    throw new WatermarkError(
      'DECODE_FAILED',
      loc(
        locale,
        `无法加载图像引擎 sharp (${errorMessage(error)}); 请确认已为当前平台完整安装依赖`,
        `Cannot load the sharp image engine (${errorMessage(error)}); make sure dependencies are fully installed for this platform`,
      ),
      { cause: error },
    );
  }
}

interface Opened {
  pipeline: Sharp;
  /** 自动旋正后的像素宽高 */
  width: number;
  height: number;
  hasAlpha: boolean;
  /** 输入格式 (小写, sharp 命名; BMP 为 `bmp`) */
  detected: string;
}

function sharpInputOf(
  image: LoadedImage,
  locale: WatermarkLocale | undefined,
): { input: Uint8Array; options: SharpOptions; bmp: boolean } {
  const base: SharpOptions = {
    failOn: 'error',
    limitInputPixels: MAX_INPUT_PIXELS,
  };
  if (!isBmp(image.bytes))
    return { input: image.bytes, options: base, bmp: false };
  const raw = decodeBmp(image.bytes, locale, { compact: true });
  return {
    input: raw.data,
    options: {
      ...base,
      raw: { width: raw.width, height: raw.height, channels: raw.channels },
    },
    bmp: true,
  };
}

async function open(
  sharp: SharpFactory,
  image: LoadedImage,
  locale: WatermarkLocale | undefined,
): Promise<Opened> {
  try {
    const { input, options, bmp } = sharpInputOf(image, locale);
    const base = sharp(input, options);
    const meta = await base.metadata();
    const oriented = meta.autoOrient;
    const width = oriented?.width ?? meta.width ?? 0;
    const height = oriented?.height ?? meta.height ?? 0;
    if (width < 1 || height < 1) throw new Error('empty dimensions');
    return {
      pipeline: sharp(input, options).autoOrient(),
      width,
      height,
      hasAlpha: meta.hasAlpha === true,
      detected: bmp ? 'bmp' : (meta.format ?? ''),
    };
  } catch (error) {
    if (error instanceof WatermarkError) throw error;
    if (/pixel limit|exceeds .*limit/i.test(errorMessage(error))) {
      throw new WatermarkError(
        'INPUT_TOO_LARGE',
        loc(
          locale,
          `图片像素数超过上限: ${image.label}`,
          `Image exceeds the pixel limit: ${image.label}`,
        ),
        { cause: error },
      );
    }
    throw new WatermarkError(
      'UNSUPPORTED_FORMAT',
      loc(
        locale,
        `无法识别或解码图片: ${image.label} (${errorMessage(error)})`,
        `Cannot recognize or decode image: ${image.label} (${errorMessage(error)})`,
      ),
      { cause: error },
    );
  }
}

interface MarkRaster {
  data: Buffer;
  width: number;
  height: number;
  channels: 4;
}

async function renderMark(
  mark: Opened,
  size: { width: number; height: number },
  clip: ClipRegion,
  opacity: number,
  scale: number,
): Promise<MarkRaster> {
  let pipeline = mark.pipeline;
  if (scale !== 1) {
    pipeline = pipeline.resize({
      width: size.width,
      height: size.height,
      fit: 'fill',
      kernel: 'lanczos3',
    });
  }
  pipeline = pipeline.toColourspace('srgb').ensureAlpha();
  if (clip.width !== size.width || clip.height !== size.height) {
    pipeline = pipeline.extract(clip);
  }
  // 注意: `info.premultiplied` 只表示管线内部曾预乘, `raw()` 输出已是直通 alpha;
  // 若误把它透传给 composite 的 raw 输入会按预乘处理, 导致半透明水印整体偏亮并出现色边
  const { data, info } = await pipeline
    .raw()
    .toBuffer({ resolveWithObject: true });
  if (info.channels !== 4) {
    throw new Error(`unexpected channel count ${info.channels}`);
  }
  if (opacity !== 1) fadeAlpha(data, opacity);
  return {
    data,
    width: info.width,
    height: info.height,
    channels: info.channels,
  };
}

/**
 * 原地把 RGBA 缓冲的 alpha 通道乘以 `opacity` (查表, 四舍五入)。
 * 不用 sharp 的 `linear`: 其执行顺序先于 `ensureAlpha`, 对无 alpha / 灰度 / 调色板水印会因通道数不符而失败。
 */
function fadeAlpha(data: Uint8Array, opacity: number): void {
  const lut = new Uint8Array(256);
  for (let a = 0; a < 256; a += 1) lut[a] = Math.round(a * opacity);
  for (let i = 3; i < data.length; i += 4) data[i] = lut[data[i]!]!;
}

interface Prepared {
  pipeline: Sharp;
  format: OutputFormat;
  filename: string;
  width: number;
  height: number;
  placement: MarkPlacement;
  quality: number;
}

async function prepare(
  markSource: ImageSource,
  paperSource: ImageSource,
  options: WatermarkOptions,
): Promise<Prepared> {
  const { locale, signal } = options;
  const opts = normalizeOptions(options);
  throwIfAborted(signal, locale);
  const ctx = {
    locale,
    signal,
    fetchTimeoutMs: options.fetchTimeoutMs ?? 30_000,
    allowRemote: options.allowRemote ?? true,
  };
  const [markImg, paperImg, sharp] = await Promise.all([
    loadImage(markSource, ctx),
    loadImage(paperSource, ctx),
    loadSharp(locale),
  ]);
  throwIfAborted(signal, locale);
  const [mark, paper] = await Promise.all([
    open(sharp, markImg, locale),
    open(sharp, paperImg, locale),
  ]);
  const named = resolveOutputName(
    options.output?.filename,
    paperImg.ext,
    outputFormatFromInput(paper.detected),
    locale,
  );
  const { placement, clip } = planPlacement(opts, paper, mark, locale);
  let pipeline = paper.pipeline;
  if (clip !== null && opts.opacity > 0) {
    try {
      const raster = await renderMark(
        mark,
        placement,
        clip,
        opts.opacity,
        opts.scale,
      );
      throwIfAborted(signal, locale);
      pipeline = pipeline.composite([
        {
          input: raster.data,
          raw: {
            width: raster.width,
            height: raster.height,
            channels: raster.channels,
          },
          left: Math.max(0, placement.x),
          top: Math.max(0, placement.y),
          blend: 'over',
        },
      ]);
    } catch (error) {
      throw wrapEncodeError(error, locale);
    }
  }
  if (!paper.hasAlpha) pipeline = pipeline.removeAlpha();
  else if (named.format === 'jpeg')
    pipeline = pipeline.flatten({ background: '#ffffff' });
  return {
    pipeline,
    format: named.format,
    filename: named.filename,
    width: paper.width,
    height: paper.height,
    placement,
    quality: opts.quality,
  };
}

const DECODE_ERROR_RE =
  /read error|premature end|corrupt|truncated|unexpected end|bad (?:header|signature)|invalid (?:jpeg|png|tiff|header)|vips(?:png|jpeg|tiff|gif|webp|heif)load/i;

function wrapEncodeError(
  error: unknown,
  locale: WatermarkLocale | undefined,
): WatermarkError {
  if (error instanceof WatermarkError) return error;
  if (DECODE_ERROR_RE.test(errorMessage(error))) {
    // sharp 惰性解码: 输入损坏 / 截断要到编码阶段才暴露, 归类为解码失败而非编码失败
    return new WatermarkError(
      'DECODE_FAILED',
      loc(
        locale,
        `输入图片已损坏或被截断: ${errorMessage(error)}`,
        `Input image is corrupt or truncated: ${errorMessage(error)}`,
      ),
      { cause: error },
    );
  }
  return new WatermarkError(
    'ENCODE_FAILED',
    loc(
      locale,
      `合成或编码失败: ${errorMessage(error)}`,
      `Compositing or encoding failed: ${errorMessage(error)}`,
    ),
    { cause: error },
  );
}

async function renderBmp(pipeline: Sharp): Promise<Uint8Array> {
  const { data, info } = await pipeline
    .toColourspace('srgb')
    .raw()
    .toBuffer({ resolveWithObject: true });
  const channels = info.channels === 4 ? 4 : 3;
  return encodeBmp({ data, width: info.width, height: info.height, channels });
}

async function encodeBytes(
  prep: Prepared,
  locale: WatermarkLocale | undefined,
): Promise<Uint8Array> {
  try {
    return prep.format === 'bmp'
      ? await renderBmp(prep.pipeline)
      : await applyEncoder(prep.pipeline, prep.format, prep.quality).toBuffer();
  } catch (error) {
    throw wrapEncodeError(error, locale);
  }
}

/** 合成水印并返回编码后的字节 (不落盘) */
export async function watermarkToBuffer(
  mark: ImageSource,
  paper: ImageSource,
  options: WatermarkOptions = {},
): Promise<WatermarkBufferResult> {
  const started = performance.now();
  const prep = await prepare(mark, paper, options);
  const data = await encodeBytes(prep, options.locale);
  return {
    ok: true,
    format: prep.format,
    width: prep.width,
    height: prep.height,
    bytes: data.byteLength,
    placement: prep.placement,
    data,
    elapsedMs: performance.now() - started,
  };
}

/**
 * 合成水印并原子写入目标文件 (先写同目录临时文件再 rename, 失败不留半成品;
 * 输出路径可与画布 / 水印同名, 即原地覆盖; 目标为符号链接时写穿)。
 */
export async function watermark(
  mark: ImageSource,
  paper: ImageSource,
  options: WatermarkOptions = {},
): Promise<WatermarkResult> {
  const started = performance.now();
  const { locale, signal } = options;
  const prep = await prepare(mark, paper, options);
  const output = resolve(options.output?.path ?? process.cwd(), prep.filename);
  const data = await encodeBytes(prep, locale);
  await writeAtomically(output, data, locale, signal);
  return {
    ok: true,
    output,
    format: prep.format,
    width: prep.width,
    height: prep.height,
    bytes: data.byteLength,
    placement: prep.placement,
    elapsedMs: performance.now() - started,
  };
}

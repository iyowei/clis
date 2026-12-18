/**
 * 无依赖 BMP 编解码 (libvips / sharp 不支持 BMP, 此处补齐这一常见格式)。
 * 解码: 1 / 4 / 8 位调色板、16 / 24 / 32 位真彩, BI_RGB 与 BI_BITFIELDS, 自底向上与自顶向下;
 * 不支持 RLE 与内嵌 JPEG / PNG 压缩。编码: 不透明 24 位 BI_RGB, 带透明 32 位 BITMAPV4 (含 alpha 掩码)。
 */
/* oxlint-disable no-bitwise -- 位掩码与字节拆装是 BMP 位域格式本身的语义 */
import { WatermarkError, type WatermarkLocale, loc } from './errors.ts';
import { MAX_INPUT_PIXELS } from './source.ts';

export interface RawImage {
  data: Uint8Array;
  width: number;
  height: number;
  /** 通道数: 3 (RGB) 或 4 (RGBA) */
  channels: 3 | 4;
}

/** 单图像素上限 (与 watermark 主输入像素预算对齐, 约 256 MB RGBA 峰值; 1 位色深文件可放大约 32 倍, 故按像素而非文件字节限额) */
const MAX_PIXELS = MAX_INPUT_PIXELS;

/** 判断字节流是否带 BMP 魔数 */
export function isBmp(bytes: Uint8Array): boolean {
  return bytes.length >= 26 && bytes[0] === 0x42 && bytes[1] === 0x4d;
}

function fail(
  locale: WatermarkLocale | undefined,
  zh: string,
  en: string,
): never {
  throw new WatermarkError(
    'DECODE_FAILED',
    loc(locale, `BMP 解码失败: ${zh}`, `BMP decode failed: ${en}`),
  );
}

interface BitfieldMask {
  mask: number;
  shift: number;
  max: number;
}

function toMask(mask: number): BitfieldMask {
  if (mask === 0) return { mask: 0, shift: 0, max: 0 };
  let shift = 0;
  while (((mask >>> shift) & 1) === 0) shift += 1;
  return { mask, shift, max: mask >>> shift };
}

function extract(value: number, field: BitfieldMask): number {
  if (field.max === 0) return 255;
  return Math.round((((value & field.mask) >>> field.shift) * 255) / field.max);
}

interface BmpHeader {
  dataOffset: number;
  width: number;
  height: number;
  topDown: boolean;
  bpp: number;
  compression: number;
  colorsUsed: number;
  headerSize: number;
}

function readHeader(view: DataView, locale?: WatermarkLocale): BmpHeader {
  const headerSize = view.getUint32(14, true);
  if (headerSize === 12) {
    return {
      dataOffset: view.getUint32(10, true),
      width: view.getUint16(18, true),
      height: view.getUint16(20, true),
      topDown: false,
      bpp: view.getUint16(24, true),
      compression: 0,
      colorsUsed: 0,
      headerSize,
    };
  }
  if (headerSize < 40 || view.byteLength < 14 + headerSize)
    fail(locale, '文件头损坏', 'corrupt header');
  const rawHeight = view.getInt32(22, true);
  return {
    dataOffset: view.getUint32(10, true),
    width: view.getInt32(18, true),
    height: Math.abs(rawHeight),
    topDown: rawHeight < 0,
    bpp: view.getUint16(28, true),
    compression: view.getUint32(30, true),
    colorsUsed: view.getUint32(46, true),
    headerSize,
  };
}

function readPalette(view: DataView, hdr: BmpHeader): Uint8Array {
  const entrySize = hdr.headerSize === 12 ? 3 : 4;
  const maxEntries = 2 ** hdr.bpp;
  const count =
    hdr.colorsUsed > 0 ? Math.min(hdr.colorsUsed, maxEntries) : maxEntries;
  const start = 14 + hdr.headerSize;
  const palette = new Uint8Array(count * 3);
  for (let i = 0; i < count; i += 1) {
    const at = start + i * entrySize;
    if (at + 2 >= view.byteLength) break;
    palette[i * 3] = view.getUint8(at + 2);
    palette[i * 3 + 1] = view.getUint8(at + 1);
    palette[i * 3 + 2] = view.getUint8(at);
  }
  return palette;
}

function readMasks(
  view: DataView,
  hdr: BmpHeader,
  locale?: WatermarkLocale,
): { r: BitfieldMask; g: BitfieldMask; b: BitfieldMask; a: BitfieldMask } {
  if (hdr.compression === 3) {
    const at = 54;
    const hasAlphaInV3 = hdr.headerSize >= 56;
    const needed = at + (hdr.headerSize >= 108 || hasAlphaInV3 ? 16 : 12);
    if (view.byteLength < needed || hdr.dataOffset < needed) {
      fail(locale, '位域掩码被截断', 'truncated bitfield masks');
    }
    return {
      r: toMask(view.getUint32(at, true)),
      g: toMask(view.getUint32(at + 4, true)),
      b: toMask(view.getUint32(at + 8, true)),
      a:
        hdr.headerSize >= 108 || hasAlphaInV3
          ? toMask(view.getUint32(at + 12, true))
          : toMask(0),
    };
  }
  if (hdr.bpp === 16)
    return {
      r: toMask(0x7c00),
      g: toMask(0x03e0),
      b: toMask(0x001f),
      a: toMask(0),
    };
  return {
    r: toMask(0x00ff0000),
    g: toMask(0x0000ff00),
    b: toMask(0x000000ff),
    a: toMask(0),
  };
}

/** 解码 BMP 为 RGBA 原始像素 */
export interface DecodeBmpOptions {
  /** 无有效 alpha 时返回 3 通道 RGB (默认总是 4 通道 RGBA) */
  compact?: boolean;
}

export function decodeBmp(
  bytes: Uint8Array,
  locale?: WatermarkLocale,
  options: DecodeBmpOptions = {},
): RawImage {
  try {
    const rgba = decodeBmpUnchecked(bytes, locale);
    return options.compact === true ? compactOpaque(rgba) : rgba;
  } catch (error) {
    if (error instanceof WatermarkError) throw error;
    // DataView 越界 / 分配失败等裸异常统一映射, 保证对外只抛 WatermarkError
    return fail(
      locale,
      `文件损坏 (${(error as Error).message})`,
      `corrupt file (${(error as Error).message})`,
    );
  }
}

/** RGBA 全不透明时原地压缩为 RGB (无额外分配) */
function compactOpaque(img: RawImage): RawImage {
  const { data } = img;
  for (let i = 3; i < data.length; i += 4) {
    if (data[i] !== 255) return img;
  }
  const pixels = img.width * img.height;
  for (let i = 0; i < pixels; i += 1) {
    data[i * 3] = data[i * 4]!;
    data[i * 3 + 1] = data[i * 4 + 1]!;
    data[i * 3 + 2] = data[i * 4 + 2]!;
  }
  return { ...img, data: data.subarray(0, pixels * 3), channels: 3 };
}

function decodeBmpUnchecked(
  bytes: Uint8Array,
  locale?: WatermarkLocale,
): RawImage {
  if (!isBmp(bytes)) fail(locale, '缺少 BM 魔数', 'missing BM signature');
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const hdr = readHeader(view, locale);
  const { width, height, bpp } = hdr;
  if (width <= 0 || height <= 0 || width * height > MAX_PIXELS)
    fail(
      locale,
      `尺寸无效 ${width}x${height}`,
      `invalid size ${width}x${height}`,
    );
  if (![1, 4, 8, 16, 24, 32].includes(bpp))
    fail(locale, `不支持 ${bpp} 位色深`, `unsupported ${bpp}-bit depth`);
  if (hdr.compression !== 0 && hdr.compression !== 3)
    fail(
      locale,
      `不支持压缩方式 ${hdr.compression} (仅支持未压缩 BMP)`,
      `unsupported compression ${hdr.compression} (uncompressed BMP only)`,
    );
  const stride = Math.floor((bpp * width + 31) / 32) * 4;
  if (hdr.dataOffset + stride * height > bytes.length)
    fail(locale, '像素数据被截断', 'truncated pixel data');

  const palette = bpp <= 8 ? readPalette(view, hdr) : new Uint8Array(0);
  const masks = bpp >= 16 ? readMasks(view, hdr, locale) : null;
  const out = new Uint8Array(width * height * 4);
  let anyAlpha = false;
  for (let y = 0; y < height; y += 1) {
    const row = hdr.dataOffset + (hdr.topDown ? y : height - 1 - y) * stride;
    for (let x = 0; x < width; x += 1) {
      const o = (y * width + x) * 4;
      if (bpp <= 8) {
        const perByte = 8 / bpp;
        const byte = bytes[row + Math.floor(x / perByte)] ?? 0;
        const idx = (byte >>> (8 - bpp - (x % perByte) * bpp)) & (2 ** bpp - 1);
        out[o] = palette[idx * 3] ?? 0;
        out[o + 1] = palette[idx * 3 + 1] ?? 0;
        out[o + 2] = palette[idx * 3 + 2] ?? 0;
        out[o + 3] = 255;
      } else if (bpp === 24) {
        const at = row + x * 3;
        out[o] = bytes[at + 2] ?? 0;
        out[o + 1] = bytes[at + 1] ?? 0;
        out[o + 2] = bytes[at] ?? 0;
        out[o + 3] = 255;
      } else if (masks !== null) {
        const px =
          bpp === 16
            ? view.getUint16(row + x * 2, true)
            : view.getUint32(row + x * 4, true);
        out[o] = extract(px, masks.r);
        out[o + 1] = extract(px, masks.g);
        out[o + 2] = extract(px, masks.b);
        const a = masks.a.max === 0 ? 255 : extract(px, masks.a);
        out[o + 3] = a;
        if (masks.a.max !== 0 && a !== 0) anyAlpha = true;
      }
    }
  }
  // 32 位且声明了 alpha 掩码却全零 (常见于把第四字节当填充的写入器): 视作不透明
  if (bpp === 32 && masks !== null && masks.a.max !== 0 && !anyAlpha) {
    for (let i = 3; i < out.length; i += 4) out[i] = 255;
  }
  return { data: out, width, height, channels: 4 };
}

function writeAscii(view: DataView, at: number, text: string): void {
  for (let i = 0; i < text.length; i += 1)
    view.setUint8(at + i, text.charCodeAt(i));
}

/** 编码 RGB / RGBA 原始像素为 BMP (3 通道输出 24 位, 4 通道输出带 alpha 的 32 位 V4) */
export function encodeBmp(image: RawImage): Uint8Array {
  const { data, width, height, channels } = image;
  const withAlpha = channels === 4;
  const bpp = withAlpha ? 32 : 24;
  const headerSize = withAlpha ? 108 : 40;
  const stride = Math.floor((bpp * width + 31) / 32) * 4;
  const dataOffset = 14 + headerSize;
  const size = dataOffset + stride * height;
  const out = new Uint8Array(size);
  const view = new DataView(out.buffer);
  writeAscii(view, 0, 'BM');
  view.setUint32(2, size, true);
  view.setUint32(10, dataOffset, true);
  view.setUint32(14, headerSize, true);
  view.setInt32(18, width, true);
  view.setInt32(22, height, true);
  view.setUint16(26, 1, true);
  view.setUint16(28, bpp, true);
  view.setUint32(30, withAlpha ? 3 : 0, true);
  view.setUint32(34, stride * height, true);
  view.setInt32(38, 2835, true);
  view.setInt32(42, 2835, true);
  if (withAlpha) {
    view.setUint32(54, 0x00ff0000, true);
    view.setUint32(58, 0x0000ff00, true);
    view.setUint32(62, 0x000000ff, true);
    view.setUint32(66, 0xff000000, true);
    writeAscii(view, 70, ' niW');
  }
  for (let y = 0; y < height; y += 1) {
    let at = dataOffset + (height - 1 - y) * stride;
    let src = y * width * channels;
    for (let x = 0; x < width; x += 1) {
      out[at] = data[src + 2] ?? 0;
      out[at + 1] = data[src + 1] ?? 0;
      out[at + 2] = data[src] ?? 0;
      if (withAlpha) out[at + 3] = data[src + 3] ?? 255;
      at += bpp / 8;
      src += channels;
    }
  }
  return out;
}

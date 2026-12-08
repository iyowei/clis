/**
 * 测试辅助: 程序化合成确定性像素夹具并读回像素, 避免依赖二进制样本 (仅供单测使用, 不入发行包)。
 */
import sharp from 'sharp';

export interface Rgba {
  r: number;
  g: number;
  b: number;
  a: number;
}

/** 纯色 PNG (RGBA 8 位) */
export async function solidPng(
  width: number,
  height: number,
  color: Rgba,
): Promise<Uint8Array> {
  return sharp({
    create: {
      width,
      height,
      channels: 4,
      background: { r: color.r, g: color.g, b: color.b, alpha: color.a / 255 },
    },
  })
    .png()
    .toBuffer();
}

/** 纯色不透明 RGB PNG */
export async function solidRgbPng(
  width: number,
  height: number,
  color: Omit<Rgba, 'a'>,
): Promise<Uint8Array> {
  return sharp({
    create: { width, height, channels: 3, background: color },
  })
    .png()
    .toBuffer();
}

export interface Decoded {
  data: Uint8Array;
  width: number;
  height: number;
  channels: number;
}

/** 任意格式字节读回为 8 位 RGBA 原始像素 */
export async function decodeRgba(bytes: Uint8Array): Promise<Decoded> {
  const { data, info } = await sharp(bytes)
    .ensureAlpha()
    .toColourspace('srgb')
    .raw()
    .toBuffer({ resolveWithObject: true });
  return { data, width: info.width, height: info.height, channels: 4 };
}

/** 读取 (x, y) 处像素 */
export function pixelAt(img: Decoded, x: number, y: number): Rgba {
  const i = (y * img.width + x) * img.channels;
  return {
    r: img.data[i] ?? -1,
    g: img.data[i + 1] ?? -1,
    b: img.data[i + 2] ?? -1,
    a: img.data[i + 3] ?? -1,
  };
}

/** 逐通道容差比较 */
export function near(actual: Rgba, expected: Rgba, tol = 2): boolean {
  return (
    Math.abs(actual.r - expected.r) <= tol &&
    Math.abs(actual.g - expected.g) <= tol &&
    Math.abs(actual.b - expected.b) <= tol &&
    Math.abs(actual.a - expected.a) <= tol
  );
}

export const WHITE: Rgba = { r: 255, g: 255, b: 255, a: 255 };
export const RED: Rgba = { r: 255, g: 0, b: 0, a: 255 };

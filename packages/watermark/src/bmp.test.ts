/**
 * 无依赖 BMP 编解码单测 (往返、调色板、位域、自顶向下、异常输入)。
 */
import { describe, expect, test } from 'bun:test';

import sharp from 'sharp';

import { decodeBmp, encodeBmp, isBmp } from './bmp.ts';

function rgbaGradient(
  width: number,
  height: number,
  channels: 3 | 4,
): Uint8Array {
  const data = new Uint8Array(width * height * channels);
  for (let i = 0; i < width * height; i += 1) {
    data[i * channels] = (i * 7) % 256;
    data[i * channels + 1] = (i * 13) % 256;
    data[i * channels + 2] = (i * 29) % 256;
    if (channels === 4) data[i * channels + 3] = (i * 3) % 256;
  }
  return data;
}

describe('BMP 往返', () => {
  test('24 位 (奇数宽度验证行对齐填充)', () => {
    const src = rgbaGradient(5, 4, 3);
    const bytes = encodeBmp({ data: src, width: 5, height: 4, channels: 3 });
    expect(isBmp(bytes)).toBe(true);
    const out = decodeBmp(bytes);
    expect([out.width, out.height]).toEqual([5, 4]);
    for (let i = 0; i < 20; i += 1) {
      expect(out.data[i * 4]).toBe(src[i * 3]!);
      expect(out.data[i * 4 + 1]).toBe(src[i * 3 + 1]!);
      expect(out.data[i * 4 + 2]).toBe(src[i * 3 + 2]!);
      expect(out.data[i * 4 + 3]).toBe(255);
    }
  });

  test('32 位带 alpha 往返无损', () => {
    const src = rgbaGradient(7, 3, 4);
    const out = decodeBmp(
      encodeBmp({ data: src, width: 7, height: 3, channels: 4 }),
    );
    expect(Array.from(out.data)).toEqual(Array.from(src));
  });

  test('sharp 不识别 BMP, 编码结果经自家解码闭环; 单像素边界', () => {
    const one = encodeBmp({
      data: new Uint8Array([1, 2, 3]),
      width: 1,
      height: 1,
      channels: 3,
    });
    expect(Array.from(decodeBmp(one).data)).toEqual([1, 2, 3, 255]);
    expect(sharp(one).metadata()).rejects.toThrow();
  });
});

function buildBmp(opts: {
  width: number;
  height: number;
  bpp: number;
  compression?: number;
  palette?: number[][];
  pixelBytes: number[];
  masks?: [number, number, number];
  topDown?: boolean;
}): Uint8Array {
  const hasMasks = opts.compression === 3;
  const headerSize = 40;
  const paletteBytes = (opts.palette?.length ?? 0) * 4;
  const maskBytes = hasMasks ? 12 : 0;
  const dataOffset = 14 + headerSize + maskBytes + paletteBytes;
  const total = dataOffset + opts.pixelBytes.length;
  const out = new Uint8Array(total);
  const v = new DataView(out.buffer);
  out[0] = 0x42;
  out[1] = 0x4d;
  v.setUint32(2, total, true);
  v.setUint32(10, dataOffset, true);
  v.setUint32(14, headerSize, true);
  v.setInt32(18, opts.width, true);
  v.setInt32(22, opts.topDown === true ? -opts.height : opts.height, true);
  v.setUint16(26, 1, true);
  v.setUint16(28, opts.bpp, true);
  v.setUint32(30, opts.compression ?? 0, true);
  v.setUint32(46, opts.palette?.length ?? 0, true);
  if (opts.masks !== undefined) {
    for (const [i, m] of opts.masks.entries()) v.setUint32(54 + i * 4, m, true);
  }
  for (const [i, [r, g, b]] of (opts.palette ?? []).entries()) {
    const at = 14 + headerSize + maskBytes + i * 4;
    out[at] = b!;
    out[at + 1] = g!;
    out[at + 2] = r!;
  }
  out.set(opts.pixelBytes, dataOffset);
  return out;
}

describe('BMP 解码特性', () => {
  test('8 位调色板', () => {
    const bmp = buildBmp({
      width: 2,
      height: 1,
      bpp: 8,
      palette: [
        [255, 0, 0],
        [0, 255, 0],
      ],
      pixelBytes: [0, 1, 0, 0],
    });
    const out = decodeBmp(bmp);
    expect(Array.from(out.data)).toEqual([255, 0, 0, 255, 0, 255, 0, 255]);
  });

  test('1 位调色板 (高位在左) 与 4 位调色板', () => {
    const one = decodeBmp(
      buildBmp({
        width: 3,
        height: 1,
        bpp: 1,
        palette: [
          [0, 0, 0],
          [255, 255, 255],
        ],
        pixelBytes: [0b1010_0000, 0, 0, 0],
      }),
    );
    expect(Array.from(one.data).filter((_, i) => i % 4 === 0)).toEqual([
      255, 0, 255,
    ]);
    const four = decodeBmp(
      buildBmp({
        width: 3,
        height: 1,
        bpp: 4,
        palette: [
          [10, 0, 0],
          [0, 20, 0],
          [0, 0, 30],
        ],
        pixelBytes: [0x01, 0x20, 0, 0],
      }),
    );
    expect(Array.from(four.data).filter((_, i) => i % 4 === 0)).toEqual([
      10, 0, 0,
    ]);
    expect(Array.from(four.data).filter((_, i) => i % 4 === 1)).toEqual([
      0, 20, 0,
    ]);
    expect(Array.from(four.data).filter((_, i) => i % 4 === 2)).toEqual([
      0, 0, 30,
    ]);
  });

  test('自顶向下行序', () => {
    const bmp = buildBmp({
      width: 1,
      height: 2,
      bpp: 24,
      topDown: true,
      pixelBytes: [0, 0, 255, 0, 0, 255, 0, 0],
    });
    const out = decodeBmp(bmp);
    expect(Array.from(out.data.slice(0, 4))).toEqual([255, 0, 0, 255]);
    expect(Array.from(out.data.slice(4, 8))).toEqual([0, 255, 0, 255]);
  });

  test('16 位 565 位域', () => {
    const px = 0xf800;
    const bmp = buildBmp({
      width: 1,
      height: 1,
      bpp: 16,
      compression: 3,
      masks: [0xf800, 0x07e0, 0x001f],
      pixelBytes: [px % 256, Math.floor(px / 256), 0, 0],
    });
    expect(Array.from(decodeBmp(bmp).data)).toEqual([255, 0, 0, 255]);
  });

  test('32 位 BI_RGB 第四字节全零视作不透明', () => {
    const bmp = buildBmp({
      width: 1,
      height: 1,
      bpp: 32,
      compression: 3,
      masks: [0xff0000, 0xff00, 0xff],
      pixelBytes: [10, 20, 30, 0],
    });
    expect(Array.from(decodeBmp(bmp).data)).toEqual([30, 20, 10, 255]);
  });
});

describe('BMP 异常输入', () => {
  test('魔数缺失 / 截断 / RLE / 非法尺寸 / 不支持色深', () => {
    expect(() => decodeBmp(new Uint8Array(40))).toThrow(/BM/);
    const ok = buildBmp({
      width: 2,
      height: 2,
      bpp: 24,
      pixelBytes: Array.from({ length: 16 }, () => 0),
    });
    expect(() => decodeBmp(ok.slice(0, ok.length - 4))).toThrow(/截断/);
    const rle = buildBmp({
      width: 2,
      height: 2,
      bpp: 8,
      compression: 1,
      palette: [[0, 0, 0]],
      pixelBytes: [0, 0, 0, 0],
    });
    expect(() => decodeBmp(rle, 'en')).toThrow(/unsupported compression/);
    const zero = buildBmp({ width: 0, height: 2, bpp: 24, pixelBytes: [] });
    expect(() => decodeBmp(zero)).toThrow();
    const weird = buildBmp({
      width: 1,
      height: 1,
      bpp: 2,
      pixelBytes: [0, 0, 0, 0],
    });
    expect(() => decodeBmp(weird)).toThrow();
    const huge = buildBmp({
      width: 100000,
      height: 100000,
      bpp: 24,
      pixelBytes: [],
    });
    expect(() => decodeBmp(huge)).toThrow();
  });
});

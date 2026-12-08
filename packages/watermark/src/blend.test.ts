/**
 * 合成数学回归: 与独立的 JS 参考实现 (非预乘 source-over) 逐像素对拍。
 * 专门覆盖「缩放 + 透明度 + 非轴向颜色 + 透明区带彩色 RGB」组合 (曾因误把预乘标志透传给 composite
 * 而整体偏亮并出现色边, 单色 / 纯红夹具无法暴露)。
 */
import { describe, expect, test } from 'bun:test';

import sharp from 'sharp';

import { WHITE, decodeRgba, near, pixelAt } from '../test/helpers.ts';
import { encodeBmp } from './bmp.ts';
import { watermarkToBuffer } from './watermark.ts';

/** 确定性伪随机 (LCG), 保证夹具稳定 */
function lcg(seed: number): () => number {
  let s = seed;
  return () => {
    s = (s * 1664525 + 1013904223) % 4294967296;
    return s / 4294967296;
  };
}

function randomMark(w: number, h: number, seed: number): Uint8Array {
  const rnd = lcg(seed);
  const data = new Uint8Array(w * h * 4);
  for (let i = 0; i < w * h; i += 1) {
    const transparent = rnd() < 0.3;
    // 透明像素携带彩色 RGB (真实 logo 常见: 白底 alpha=0), 缩放时若不预乘会渗色
    data[i * 4] = Math.floor(rnd() * 256);
    data[i * 4 + 1] = Math.floor(rnd() * 256);
    data[i * 4 + 2] = Math.floor(rnd() * 256);
    data[i * 4 + 3] = transparent ? 0 : Math.floor(rnd() * 256);
  }
  return data;
}

interface BlendCase {
  paper: Uint8Array;
  paperW: number;
  mark: Uint8Array;
  markW: number;
  markH: number;
  ox: number;
  oy: number;
  opacity: number;
}

function referenceOver(c: BlendCase): Uint8Array {
  const out = Uint8Array.from(c.paper);
  for (let y = 0; y < c.markH; y += 1) {
    for (let x = 0; x < c.markW; x += 1) {
      const m = (y * c.markW + x) * 4;
      const p = ((y + c.oy) * c.paperW + (x + c.ox)) * 4;
      const a = ((c.mark[m + 3] ?? 0) / 255) * c.opacity;
      for (let ch = 0; ch < 3; ch += 1) {
        out[p + ch] = Math.round(
          (c.mark[m + ch] ?? 0) * a + (out[p + ch] ?? 0) * (1 - a),
        );
      }
    }
  }
  return out;
}

describe('与参考实现逐像素对拍 (scale = 1)', () => {
  for (const opacity of [1, 0.75, 0.3]) {
    test(`opacity=${opacity}: 最大通道误差 <= 2 (8 位 alpha 量化上限)`, async () => {
      const w = 24;
      const h = 16;
      const mark = randomMark(w, h, 7);
      const paperRaw = Uint8Array.from({ length: 64 * 48 * 4 }, (_, i) =>
        i % 4 === 3 ? 255 : (i * 37) % 251,
      );
      const markPng = await sharp(mark, {
        raw: { width: w, height: h, channels: 4 },
      })
        .png()
        .toBuffer();
      const paperPng = await sharp(paperRaw, {
        raw: { width: 64, height: 48, channels: 4 },
      })
        .png()
        .toBuffer();
      const res = await watermarkToBuffer(markPng, paperPng, {
        mark: { position: { x: 10, y: 20 }, opacity },
        output: { filename: 'x.png' },
      });
      const got = await decodeRgba(res.data);
      const want = referenceOver({
        paper: paperRaw,
        paperW: 64,
        mark,
        markW: w,
        markH: h,
        ox: 10,
        oy: 20,
        opacity,
      });
      let max = 0;
      for (let i = 0; i < want.length; i += 1) {
        if (i % 4 === 3) continue;
        max = Math.max(max, Math.abs((got.data[i] ?? 0) - (want[i] ?? 0)));
      }
      expect(max).toBeLessThanOrEqual(2);
    });
  }
});

describe('缩放 + 透明度 (均匀彩色半透明水印, 解析解)', () => {
  const cases: Array<{ scale: number; opacity: number }> = [
    { scale: 0.5, opacity: 1 },
    { scale: 0.5, opacity: 0.5 },
    { scale: 0.3, opacity: 0.8 },
    { scale: 2, opacity: 0.5 },
  ];
  for (const { scale, opacity } of cases) {
    test(`scale=${scale} opacity=${opacity}: 白底 / 黑底均符合 c·a + bg·(1-a)`, async () => {
      const c = [200, 100, 50];
      const alpha = 100 / 255;
      const mark = await sharp({
        create: {
          width: 40,
          height: 40,
          channels: 4,
          background: { r: c[0]!, g: c[1]!, b: c[2]!, alpha },
        },
      })
        .png()
        .toBuffer();
      const a = alpha * opacity;
      for (const bg of [255, 0]) {
        const paper = await sharp({
          create: {
            width: 120,
            height: 120,
            channels: 3,
            background: { r: bg, g: bg, b: bg },
          },
        })
          .png()
          .toBuffer();
        const res = await watermarkToBuffer(mark, paper, {
          mark: { scale, opacity, position: 'center' },
          output: { filename: 'x.png' },
        });
        const img = await decodeRgba(res.data);
        const i = (60 * 120 + 60) * 4;
        for (let ch = 0; ch < 3; ch += 1) {
          const want = c[ch]! * a + bg * (1 - a);
          expect(Math.abs((img.data[i + ch] ?? 0) - want)).toBeLessThanOrEqual(
            2.5,
          );
        }
      }
    });
  }

  test('缩放不渗色: 彩色 RGB + alpha=0 的背景区域缩放后仍完全透明, 贴到白底无色边', async () => {
    const w = 60;
    const data = new Uint8Array(w * w * 4);
    for (let y = 0; y < w; y += 1) {
      for (let x = 0; x < w; x += 1) {
        const i = (y * w + x) * 4;
        if (x >= 20 && x < 40 && y >= 20 && y < 40)
          data.set([0, 0, 255, 255], i);
        else data.set([255, 0, 0, 0], i); // 透明区携带红色
      }
    }
    const mark = await sharp(data, {
      raw: { width: w, height: w, channels: 4 },
    })
      .png()
      .toBuffer();
    const paper = await sharp({
      create: { width: 60, height: 60, channels: 3, background: '#ffffff' },
    })
      .png()
      .toBuffer();
    const res = await watermarkToBuffer(mark, paper, {
      mark: { scale: 0.37, position: 'top-left' },
      gap: 0,
      output: { filename: 'x.png' },
    });
    const img = await decodeRgba(res.data);
    // 蓝色方块边缘混合像素: 只可能在 白 <-> 蓝 之间, 红通道不得低于蓝通道对应的混合下限 (无红色渗入)
    for (let i = 0; i < img.data.length; i += 4) {
      const r = img.data[i] ?? 0;
      const g = img.data[i + 1] ?? 0;
      const b = img.data[i + 2] ?? 0;
      expect(Math.abs(r - g)).toBeLessThanOrEqual(2);
      expect(b).toBeGreaterThanOrEqual(r - 2);
    }
  });
});

describe('各种水印类型 × 透明度 (无 alpha / 灰度 / 调色板 / 16 位 / BMP 都不得失败)', () => {
  async function markVariants(): Promise<Array<[string, Uint8Array]>> {
    const red = { r: 255, g: 0, b: 0 };
    const solid = (channels: 3 | 4) =>
      sharp({
        create: {
          width: 8,
          height: 8,
          channels,
          background: channels === 4 ? { ...red, alpha: 1 } : red,
        },
      });
    return [
      [
        'jpeg 无 alpha',
        await solid(3)
          .jpeg({ quality: 100, chromaSubsampling: '4:4:4' })
          .toBuffer(),
      ],
      ['png 无 alpha', await solid(3).png().toBuffer()],
      ['png 带 alpha', await solid(4).png().toBuffer()],
      ['调色板 png', await solid(3).png({ palette: true }).toBuffer()],
      ['灰度 png', await solid(3).grayscale().png().toBuffer()],
      [
        '灰度+alpha png',
        await sharp(
          Uint8Array.from({ length: 128 }, (_, i) => (i % 2 === 0 ? 128 : 255)),
          { raw: { width: 8, height: 8, channels: 2 } },
        )
          .png()
          .toBuffer(),
      ],
      ['16 位 rgb png', await solid(3).toColourspace('rgb16').png().toBuffer()],
      ['webp', await solid(3).webp({ lossless: true }).toBuffer()],
      [
        'bmp 24',
        encodeBmp({
          data: Uint8Array.from({ length: 192 }, (_, i) =>
            i % 3 === 0 ? 255 : 0,
          ),
          width: 8,
          height: 8,
          channels: 3,
        }),
      ],
    ];
  }

  test('逐一贴到白底: opacity 1 / 0.5 / 0 均成功, 半透明时落在 0.5 混合附近', async () => {
    const paper = await sharp({
      create: { width: 20, height: 20, channels: 3, background: '#ffffff' },
    })
      .png()
      .toBuffer();
    for (const [name, mark] of await markVariants()) {
      for (const opacity of [1, 0.5, 0]) {
        for (const scale of [1, 0.5]) {
          const res = await watermarkToBuffer(mark, paper, {
            gap: 0,
            mark: { position: 'top-left', opacity, scale },
            output: { filename: 'x.png' },
          }).catch((e: Error) => {
            throw new Error(
              `${name} opacity=${opacity} scale=${scale}: ${e.message}`,
            );
          });
          const img = await decodeRgba(res.data);
          const px = pixelAt(img, 1, 1);
          if (opacity === 0) expect(near(px, WHITE, 0)).toBe(true);
          if (
            opacity === 1 &&
            name.startsWith('png') &&
            !name.includes('灰度') &&
            !name.includes('调色板') &&
            name !== 'png 带 alpha'
          )
            expect(px.r).toBe(255);
        }
      }
    }
    // 无 alpha 的红色水印 @0.5 over 白 -> (255, ~128, ~128)
    const jpegRed = (await markVariants())[1]![1];
    const out = await watermarkToBuffer(jpegRed, paper, {
      gap: 0,
      mark: { position: 'top-left', opacity: 0.5 },
      output: { filename: 'x.png' },
    });
    const px = pixelAt(await decodeRgba(out.data), 2, 2);
    expect(near(px, { r: 255, g: 128, b: 128, a: 255 }, 2)).toBe(true);
  });
});

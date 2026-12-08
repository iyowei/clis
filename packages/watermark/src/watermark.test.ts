/**
 * `@iyowei/watermark` 端到端像素级回归: 合成数学、位置、裁切、色彩模型、EXIF、格式与来源。
 */
import { describe, expect, test } from 'bun:test';

import sharp from 'sharp';

import {
  RED,
  WHITE,
  decodeRgba,
  near,
  pixelAt,
  solidPng,
  solidRgbPng,
} from '../test/helpers.ts';
import { decodeBmp, isBmp } from './bmp.ts';
import type { NamedPosition, WatermarkOptions } from './types.ts';
import { watermarkToBuffer } from './watermark.ts';

async function run(
  markSize: [number, number],
  paperSize: [number, number],
  options: WatermarkOptions,
  markColor = RED,
) {
  const mark = await solidPng(markSize[0], markSize[1], markColor);
  const paper = await solidRgbPng(paperSize[0], paperSize[1], {
    r: 255,
    g: 255,
    b: 255,
  });
  const res = await watermarkToBuffer(mark, paper, {
    output: { filename: 'x.png' },
    ...options,
  });
  return { res, img: await decodeRgba(res.data) };
}

describe('合成数学', () => {
  test('不透明水印完全覆盖, 其余像素保持画布原色', async () => {
    const { res, img } = await run([10, 10], [40, 30], {
      gap: 4,
      mark: { position: 'top-left' },
    });
    expect(res.placement).toEqual({
      x: 4,
      y: 4,
      width: 10,
      height: 10,
      visible: true,
    });
    expect(near(pixelAt(img, 4, 4), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 13, 13), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 3, 4), WHITE, 0)).toBe(true);
    expect(near(pixelAt(img, 14, 13), WHITE, 0)).toBe(true);
    expect(near(pixelAt(img, 39, 29), WHITE, 0)).toBe(true);
  });

  test('opacity 0.5 红 over 白 ≈ (255,128,128)', async () => {
    const { img } = await run([10, 10], [20, 20], {
      mark: { position: { x: 5, y: 5 }, opacity: 0.5 },
    });
    expect(
      near(pixelAt(img, 8, 8), { r: 255, g: 128, b: 128, a: 255 }, 2),
    ).toBe(true);
  });

  test('opacity 0 等价于不贴 (画布原样)', async () => {
    const { img } = await run([10, 10], [20, 20], {
      mark: { position: { x: 5, y: 5 }, opacity: 0 },
    });
    expect(near(pixelAt(img, 8, 8), WHITE, 0)).toBe(true);
  });

  test('半透明水印 alpha 与 opacity 相乘 (128/255 * 0.5)', async () => {
    const { img } = await run(
      [10, 10],
      [20, 20],
      { mark: { position: { x: 5, y: 5 }, opacity: 0.5 } },
      { r: 255, g: 0, b: 0, a: 128 },
    );
    // 有效 alpha ≈ 0.251 -> G/B ≈ 255 * (1 - 0.251) ≈ 191
    expect(
      near(pixelAt(img, 8, 8), { r: 255, g: 191, b: 191, a: 255 }, 2),
    ).toBe(true);
  });

  test('缩放后半透明水印不发生预乘色偏 (颜色保持纯红, 仅 alpha 参与)', async () => {
    const { res, img } = await run(
      [40, 40],
      [60, 60],
      { mark: { scale: 0.5, position: { x: 10, y: 10 } } },
      { r: 255, g: 0, b: 0, a: 128 },
    );
    expect(res.placement.width).toBe(20);
    expect(
      near(pixelAt(img, 20, 20), { r: 255, g: 127, b: 127, a: 255 }, 3),
    ).toBe(true);
  });

  test('放大 scale > 1', async () => {
    const { res, img } = await run([4, 4], [30, 30], {
      mark: { scale: 3, position: 'top-left' },
      gap: 0,
    });
    expect(res.placement).toMatchObject({ width: 12, height: 12 });
    expect(near(pixelAt(img, 11, 11), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 12, 12), WHITE, 0)).toBe(true);
  });
});

describe('位置与裁切', () => {
  const cases: Array<[NamedPosition, [number, number]]> = [
    ['top-left', [3, 3]],
    ['top-right', [21, 3]],
    ['bottom-left', [3, 31]],
    ['bottom-right', [21, 31]],
    ['center', [12, 17]],
  ];
  for (const [position, [x, y]] of cases) {
    test(`position=${String(position)} 命中预期像素`, async () => {
      const { img } = await run([6, 6], [30, 40], {
        gap: 3,
        mark: { position },
      });
      expect(near(pixelAt(img, x, y), RED, 0)).toBe(true);
      expect(near(pixelAt(img, x - 1, y), WHITE, 0)).toBe(true);
      expect(near(pixelAt(img, x + 5, y + 5), RED, 0)).toBe(true);
      expect(near(pixelAt(img, x + 6, y + 5), WHITE, 0)).toBe(true);
    });
  }

  test('部分越界: 只合成可见部分, 尺寸不变', async () => {
    const { res, img } = await run([10, 10], [20, 20], {
      mark: { position: { x: -4, y: 15 } },
    });
    expect(res.placement.visible).toBe(true);
    expect([img.width, img.height]).toEqual([20, 20]);
    expect(near(pixelAt(img, 0, 15), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 5, 19), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 6, 19), WHITE, 0)).toBe(true);
    expect(near(pixelAt(img, 0, 14), WHITE, 0)).toBe(true);
  });

  test('完全在画布外: visible=false, 画布原样输出, 不报错', async () => {
    const { res, img } = await run([10, 10], [20, 20], {
      mark: { position: { x: 100, y: 100 } },
    });
    expect(res.placement.visible).toBe(false);
    expect(near(pixelAt(img, 10, 10), WHITE, 0)).toBe(true);
  });

  test('水印大于画布: 居中裁切后铺满', async () => {
    const { res, img } = await run([100, 100], [20, 20], {
      mark: { position: 'center' },
    });
    expect(res.placement).toMatchObject({ x: -40, y: -40, visible: true });
    expect(near(pixelAt(img, 0, 0), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 19, 19), RED, 0)).toBe(true);
  });

  test('1x1 水印与 1x1 画布', async () => {
    const { img } = await run([1, 1], [1, 1], {
      gap: 0,
      mark: { position: 'center' },
    });
    expect(near(pixelAt(img, 0, 0), RED, 0)).toBe(true);
  });
});

describe('色彩模型', () => {
  test('灰度画布 + 彩色水印输出彩色', async () => {
    const paper = await sharp({
      create: { width: 20, height: 20, channels: 3, background: '#808080' },
    })
      .grayscale()
      .png()
      .toBuffer();
    const mark = await solidPng(6, 6, RED);
    const out = await watermarkToBuffer(mark, paper, {
      gap: 0,
      mark: { position: 'top-left' },
      output: { filename: 'x.png' },
    });
    const img = await decodeRgba(out.data);
    expect(near(pixelAt(img, 2, 2), RED, 0)).toBe(true);
    expect(
      near(pixelAt(img, 15, 15), { r: 128, g: 128, b: 128, a: 255 }, 1),
    ).toBe(true);
  });

  test('1 位灰度画布', async () => {
    const paper = await sharp(Uint8Array.from([255, 0, 255, 0]), {
      raw: { width: 2, height: 2, channels: 1 },
    })
      .png({ palette: true, colours: 2 })
      .toBuffer();
    const out = await watermarkToBuffer(await solidPng(1, 1, RED), paper, {
      gap: 0,
      mark: { position: 'top-left' },
      output: { filename: 'x.png' },
    });
    const img = await decodeRgba(out.data);
    expect(near(pixelAt(img, 0, 0), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 1, 0), { r: 0, g: 0, b: 0, a: 255 }, 0)).toBe(
      true,
    );
  });

  test('灰度+alpha 水印 / 调色板 PNG 水印 / 16 位 PNG 水印', async () => {
    const paper = await solidRgbPng(20, 20, { r: 255, g: 255, b: 255 });
    const grayAlpha = await sharp(
      Uint8Array.from([0, 255, 0, 255, 0, 255, 0, 255]),
      { raw: { width: 2, height: 2, channels: 2 } },
    )
      .png()
      .toBuffer();
    const palette = await sharp({
      create: { width: 4, height: 4, channels: 3, background: '#ff0000' },
    })
      .png({ palette: true })
      .toBuffer();
    const deep = await sharp({
      create: { width: 4, height: 4, channels: 4, background: '#ff0000' },
    })
      .toColourspace('rgb16')
      .png()
      .toBuffer();
    for (const mark of [grayAlpha, palette, deep]) {
      const out = await watermarkToBuffer(mark, paper, {
        gap: 0,
        mark: { position: 'top-left' },
        output: { filename: 'x.png' },
      });
      const img = await decodeRgba(out.data);
      expect(img.width).toBe(20);
      expect(pixelAt(img, 0, 0).a).toBe(255);
    }
  });

  test('带透明画布输出 PNG 保留 alpha, 输出 JPEG 铺白底', async () => {
    const paper = await solidPng(10, 10, { r: 0, g: 0, b: 0, a: 0 });
    const mark = await solidPng(2, 2, RED);
    const png = await decodeRgba(
      (
        await watermarkToBuffer(mark, paper, {
          gap: 0,
          mark: { position: 'top-left' },
          output: { filename: 'x.png' },
        })
      ).data,
    );
    expect(pixelAt(png, 9, 9).a).toBe(0);
    expect(pixelAt(png, 0, 0).a).toBe(255);
    const jpg = await decodeRgba(
      (
        await watermarkToBuffer(mark, paper, {
          gap: 0,
          mark: { position: 'top-left' },
          output: { filename: 'x.jpg', quality: 100 },
        })
      ).data,
    );
    expect(near(pixelAt(jpg, 9, 9), WHITE, 3)).toBe(true);
  });
});

describe('EXIF 方向', () => {
  test('画布 EXIF 方向 6: 按旋正后的视觉坐标贴图, 输出宽高对调', async () => {
    const paper = await sharp({
      create: { width: 40, height: 20, channels: 3, background: '#ffffff' },
    })
      .jpeg()
      .withMetadata({ orientation: 6 })
      .toBuffer();
    const out = await watermarkToBuffer(await solidPng(4, 4, RED), paper, {
      gap: 0,
      mark: { position: 'top-left' },
      output: { filename: 'x.png' },
    });
    expect([out.width, out.height]).toEqual([20, 40]);
    const img = await decodeRgba(out.data);
    expect([img.width, img.height]).toEqual([20, 40]);
    expect(near(pixelAt(img, 1, 1), RED, 0)).toBe(true);
  });
});

describe('输出格式', () => {
  const formats = [
    'png',
    'jpg',
    'jpeg',
    'webp',
    'avif',
    'tiff',
    'tif',
    'gif',
    'bmp',
  ] as const;
  for (const ext of formats) {
    test(`.${ext} 输出可被解码且尺寸正确`, async () => {
      const mark = await solidPng(8, 8, RED);
      const paper = await solidRgbPng(24, 16, { r: 255, g: 255, b: 255 });
      const out = await watermarkToBuffer(mark, paper, {
        gap: 0,
        mark: { position: 'top-left' },
        output: { filename: `x.${ext}`, quality: 100 },
      });
      if (ext === 'bmp') {
        expect(isBmp(out.data)).toBe(true);
        const bmp = decodeBmp(out.data);
        expect([bmp.width, bmp.height]).toEqual([24, 16]);
        expect(Array.from(bmp.data.slice(0, 4))).toEqual([255, 0, 0, 255]);
        return;
      }
      const img = await decodeRgba(out.data);
      expect([img.width, img.height]).toEqual([24, 16]);
      expect(near(pixelAt(img, 2, 2), RED, 12)).toBe(true);
      expect(near(pixelAt(img, 20, 12), WHITE, 3)).toBe(true);
    });
  }

  test('BMP 作为输入 (画布与水印)', async () => {
    const { encodeBmp } = await import('./bmp.ts');
    const markData = new Uint8Array(4 * 4 * 3);
    for (let i = 0; i < 16; i += 1) markData.set([255, 0, 0], i * 3);
    const paperData = new Uint8Array(10 * 10 * 3).fill(255);
    const mark = encodeBmp({
      data: markData,
      width: 4,
      height: 4,
      channels: 3,
    });
    const paper = encodeBmp({
      data: paperData,
      width: 10,
      height: 10,
      channels: 3,
    });
    const out = await watermarkToBuffer(mark, paper, {
      gap: 0,
      mark: { position: 'top-left' },
    });
    expect(out.format).toBe('bmp');
    const bmp = decodeBmp(out.data);
    expect(Array.from(bmp.data.slice(0, 4))).toEqual([255, 0, 0, 255]);
    expect(
      Array.from(bmp.data.slice((9 * 10 + 9) * 4, (9 * 10 + 9) * 4 + 4)),
    ).toEqual([255, 255, 255, 255]);
  });

  test('缺省文件名沿用画布格式; 无后缀文件名沿用画布格式', async () => {
    const mark = await solidPng(2, 2, RED);
    const jpg = await sharp({
      create: { width: 8, height: 8, channels: 3, background: '#fff' },
    })
      .jpeg()
      .toBuffer();
    const noName = await watermarkToBuffer(mark, jpg, {});
    expect(noName.format).toBe('jpeg');
    const noExt = await watermarkToBuffer(mark, jpg, {
      output: { filename: 'result' },
    });
    expect(noExt.format).toBe('jpeg');
  });

  test('未知输出后缀报错并列出可选后缀', async () => {
    const mark = await solidPng(2, 2, RED);
    const paper = await solidRgbPng(8, 8, { r: 1, g: 1, b: 1 });
    expect(
      watermarkToBuffer(mark, paper, {
        output: { filename: 'x.txt' },
        locale: 'en',
      }),
    ).rejects.toThrow(/Unsupported output format "\.txt"/);
  });

  test('jpeg quality 越低体积越小', async () => {
    const noise = Uint8Array.from(
      { length: 200 * 200 * 3 },
      (_, i) => (i * 2654435761) % 251,
    );
    const paper = await sharp(noise, {
      raw: { width: 200, height: 200, channels: 3 },
    })
      .png()
      .toBuffer();
    const mark = await solidPng(4, 4, RED);
    const hi = await watermarkToBuffer(mark, paper, {
      output: { filename: 'x.jpg', quality: 95 },
    });
    const lo = await watermarkToBuffer(mark, paper, {
      output: { filename: 'x.jpg', quality: 20 },
    });
    expect(lo.bytes).toBeLessThan(hi.bytes);
  });
});

describe('动图输入', () => {
  test('GIF 多帧取首帧, 尺寸为单帧尺寸', async () => {
    const frame = (c: number) => Buffer.alloc(8 * 8 * 3, c);
    const raw = Buffer.concat([frame(10), frame(200), frame(50)]);
    const gif = await sharp(raw, {
      raw: { width: 8, height: 24, channels: 3, pageHeight: 8 },
    })
      .gif()
      .toBuffer();
    const out = await watermarkToBuffer(await solidPng(2, 2, RED), gif, {
      output: { filename: 'x.png' },
    });
    expect([out.width, out.height]).toEqual([8, 8]);
  });
});

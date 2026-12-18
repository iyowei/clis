/**
 * 零外部依赖纯 TypeScript 无损 PNG 编解码器与居中 macOS 浮窗舞台底图生成器。
 * 仅依赖 Node 内置 `node:zlib`:
 * - `samplePngTopLeftRgb`: 从 VHS 产出的首帧 PNG 读取精确窗口底色, 保证窗口内框零色差无缝衔接;
 * - `renderBackdropPng`: 使用圆角矩形 SDF 距离场 + 柔和投影 + 1px 玻璃高光描边 + 抗锯齿红黄绿交通灯渲染底图。
 */
import { readFileSync } from 'node:fs';
import { crc32, deflateSync, inflateSync } from 'node:zlib';

import type { ResolvedLayout, RgbColor } from './types.ts';

const PNG_SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

function makePngChunk(type: string, data: Buffer): Buffer {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, 'ascii');
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

/** 将 `width * height * 3` RGB 像素缓冲无损编码为标准 PNG */
export function encodeRgbPng(
  width: number,
  height: number,
  rgb: Uint8Array,
): Buffer {
  const stride = width * 3;
  // 每行前置 1 字节过滤类型 (0 = None)
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y += 1) {
    const rowOff = y * (stride + 1);
    raw[rowOff] = 0;
    raw.set(rgb.subarray(y * stride, (y + 1) * stride), rowOff + 1);
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // color type: Truecolor RGB
  ihdr[10] = 0; // compression
  ihdr[11] = 0; // filter
  ihdr[12] = 0; // interlace

  const compressed = deflateSync(raw, { level: 3 });

  return Buffer.concat([
    PNG_SIGNATURE,
    makePngChunk('IHDR', ihdr),
    makePngChunk('IDAT', compressed),
    makePngChunk('IEND', Buffer.alloc(0)),
  ]);
}

/** 从 PNG 文件读取左上角 (0, 0) 像素的精确 RGB (支持 8-bit RGB / RGBA / Indexed PLTE) */
export function samplePngTopLeftRgb(pngPath: string): RgbColor | null {
  try {
    const buf = readFileSync(pngPath);
    if (buf.length < 33 || !buf.subarray(0, 8).equals(PNG_SIGNATURE)) {
      return null;
    }
    let offset = 8;
    let bitDepth = 0;
    let colorType = -1;
    let plte: Buffer | null = null;
    const idatChunks: Buffer[] = [];

    while (offset + 12 <= buf.length) {
      const length = buf.readUInt32BE(offset);
      const type = buf.subarray(offset + 4, offset + 8).toString('ascii');
      const dataStart = offset + 8;
      const dataEnd = dataStart + length;
      if (dataEnd + 4 > buf.length) break;
      const data = buf.subarray(dataStart, dataEnd);
      if (type === 'IHDR' && length >= 13) {
        bitDepth = data[8]!;
        colorType = data[9]!;
      } else if (type === 'PLTE') {
        plte = data;
      } else if (type === 'IDAT') {
        idatChunks.push(data);
      } else if (type === 'IEND') {
        break;
      }
      offset = dataEnd + 4;
    }

    if (bitDepth !== 8 || idatChunks.length === 0) return null;
    const inflated = inflateSync(Buffer.concat(idatChunks));
    // 第 0 行 (0, 0) 像素左侧与上方均为 0, 5 种 PNG filter 在首像素处均恒等于未滤波原值
    if (colorType === 2 || colorType === 6) {
      if (inflated.length < 4) return null;
      return { r: inflated[1]!, g: inflated[2]!, b: inflated[3]! };
    }
    if (colorType === 3 && plte && inflated.length >= 2) {
      const idx = inflated[1]! * 3;
      if (idx + 2 < plte.length) {
        return { r: plte[idx]!, g: plte[idx + 1]!, b: plte[idx + 2]! };
      }
    }
    return null;
  } catch {
    return null;
  }
}

/** 圆角矩形有符号距离场 (内部 <= 0, 外部 > 0) */
function sdRoundedBox(
  px: number,
  py: number,
  halfW: number,
  halfH: number,
  radius: number,
): number {
  const qx = Math.abs(px) - (halfW - radius);
  const qy = Math.abs(py) - (halfH - radius);
  const outX = Math.max(qx, 0);
  const outY = Math.max(qy, 0);
  const outDist = Math.hypot(outX, outY);
  const inDist = Math.min(Math.max(qx, qy), 0);
  return outDist + inDist - radius;
}

function clampByte(n: number): number {
  if (n <= 0) return 0;
  if (n >= 255) return 255;
  return Math.round(n);
}

function blendPixel(
  buf: Uint8Array,
  idx: number,
  sr: number,
  sg: number,
  sb: number,
  alpha: number,
): void {
  if (alpha <= 0) return;
  if (alpha >= 1) {
    buf[idx] = sr;
    buf[idx + 1] = sg;
    buf[idx + 2] = sb;
    return;
  }
  const inv = 1 - alpha;
  buf[idx] = clampByte(buf[idx]! * inv + sr * alpha);
  buf[idx + 1] = clampByte(buf[idx + 1]! * inv + sg * alpha);
  buf[idx + 2] = clampByte(buf[idx + 2]! * inv + sb * alpha);
}

function drawAntialiasedCircle(opts: {
  readonly buf: Uint8Array;
  readonly canvasW: number;
  readonly canvasH: number;
  readonly cx: number;
  readonly cy: number;
  readonly radius: number;
  readonly color: RgbColor;
}): void {
  const { buf, canvasW, canvasH, cx, cy, radius, color } = opts;
  const minX = Math.max(0, Math.floor(cx - radius - 2));
  const maxX = Math.min(canvasW - 1, Math.ceil(cx + radius + 2));
  const minY = Math.max(0, Math.floor(cy - radius - 2));
  const maxY = Math.min(canvasH - 1, Math.ceil(cy + radius + 2));

  for (let y = minY; y <= maxY; y += 1) {
    const dy = y + 0.5 - cy;
    for (let x = minX; x <= maxX; x += 1) {
      const dx = x + 0.5 - cx;
      const dist = Math.hypot(dx, dy) - radius;
      if (dist >= 0.75) continue;
      const cov = dist <= -0.75 ? 1 : (0.75 - dist) / 1.5;
      const idx = (y * canvasW + x) * 3;
      blendPixel(buf, idx, color.r, color.g, color.b, cov);
    }
  }
}

const TRAFFIC_LIGHTS: readonly RgbColor[] = [
  { r: 0xff, g: 0x5f, b: 0x56 },
  { r: 0xff, g: 0xbd, b: 0x2e },
  { r: 0x27, g: 0xc9, b: 0x3f },
];

/** 渲染整张舞台底图 PNG (含居中圆角 macOS 浮窗、柔和投影、1px 玻璃高光描边与红黄绿交通灯) */
export function renderBackdropPng(opts: {
  readonly layout: ResolvedLayout;
  readonly backdropRgb: RgbColor;
  readonly windowRgb: RgbColor;
}): Buffer {
  const { layout, backdropRgb, windowRgb } = opts;
  const { canvasWidth: cw, canvasHeight: ch } = layout;
  const rgb = new Uint8Array(cw * ch * 3);

  const fillColor = layout.chrome === 'none' ? windowRgb : backdropRgb;
  for (let i = 0; i < rgb.length; i += 3) {
    rgb[i] = fillColor.r;
    rgb[i + 1] = fillColor.g;
    rgb[i + 2] = fillColor.b;
  }

  if (layout.chrome === 'none') {
    return encodeRgbPng(cw, ch, rgb);
  }

  const scale = Math.min(cw / 1920, ch / 1080);
  const { winLeft, winTop, winWidth, winHeight, borderRadius, barHeight } =
    layout;
  const cx = winLeft + winWidth / 2;
  const cy = winTop + winHeight / 2;
  const halfW = winWidth / 2;
  const halfH = winHeight / 2;

  // 1. 柔和窗口投影 (高斯近似距离衰减, 零 banding)
  if (layout.shadow) {
    const shadowDy = Math.round(14 * scale);
    const sigma = Math.max(8, 22 * scale);
    const pad = Math.ceil(sigma * 3.1);
    const sMinX = Math.max(0, Math.floor(winLeft - pad));
    const sMaxX = Math.min(cw - 1, Math.ceil(winLeft + winWidth + pad));
    const sMinY = Math.max(0, Math.floor(winTop + shadowDy - pad));
    const sMaxY = Math.min(
      ch - 1,
      Math.ceil(winTop + shadowDy + winHeight + pad),
    );
    const twoSigmaSq = 2 * sigma * sigma;

    for (let y = sMinY; y <= sMaxY; y += 1) {
      const py = y + 0.5 - (cy + shadowDy);
      for (let x = sMinX; x <= sMaxX; x += 1) {
        const px = x + 0.5 - cx;
        // 内部区域会被窗口完整覆盖, 跳过以省算力
        if (
          Math.abs(px) < halfW - borderRadius &&
          Math.abs(py) < halfH - borderRadius
        ) {
          continue;
        }
        const d = sdRoundedBox(px, py, halfW, halfH, borderRadius);
        const clamped = Math.max(0, d);
        const alpha = 0.54 * Math.exp(-(clamped * clamped) / twoSigmaSq);
        if (alpha < 0.002) continue;
        const idx = (y * cw + x) * 3;
        blendPixel(rgb, idx, 0, 0, 0, alpha);
      }
    }
  }

  // 2. 抗锯齿圆角窗口主体 + 1px 微弱玻璃高光描边
  const wMinX = Math.max(0, Math.floor(winLeft - 2));
  const wMaxX = Math.min(cw - 1, Math.ceil(winLeft + winWidth + 2));
  const wMinY = Math.max(0, Math.floor(winTop - 2));
  const wMaxY = Math.min(ch - 1, Math.ceil(winTop + winHeight + 2));
  const innerSafeX = halfW - borderRadius - 2;
  const innerSafeY = halfH - borderRadius - 2;

  for (let y = wMinY; y <= wMaxY; y += 1) {
    const py = y + 0.5 - cy;
    const rowBase = y * cw * 3;
    const inSafeY = Math.abs(py) < innerSafeY;

    for (let x = wMinX; x <= wMaxX; x += 1) {
      const px = x + 0.5 - cx;
      const idx = rowBase + x * 3;
      if (inSafeY && Math.abs(px) < innerSafeX) {
        rgb[idx] = windowRgb.r;
        rgb[idx + 1] = windowRgb.g;
        rgb[idx + 2] = windowRgb.b;
        continue;
      }

      const d = sdRoundedBox(px, py, halfW, halfH, borderRadius);
      if (d >= 0.75) continue;

      const cov = d <= -0.75 ? 1 : (0.75 - d) / 1.5;
      blendPixel(rgb, idx, windowRgb.r, windowRgb.g, windowRgb.b, cov);

      // 1px 微弱高光玻璃描边
      if (layout.shadow && d > -1.35 && d < 0.35) {
        const ringAlpha = 0.085 * (1 - Math.abs(d + 0.5) / 0.85);
        if (ringAlpha > 0) {
          blendPixel(rgb, idx, 255, 255, 255, ringAlpha);
        }
      }
    }
  }

  // 3. macOS 顶部栏红黄绿三颗交通灯按钮
  const dotY = winTop + barHeight / 2 + 4 * scale;
  const dotX0 = winLeft + 30 * scale;
  const dotGap = 26 * scale;
  const dotR = Math.max(4, 8 * scale);

  for (let i = 0; i < TRAFFIC_LIGHTS.length; i += 1) {
    drawAntialiasedCircle({
      buf: rgb,
      canvasW: cw,
      canvasH: ch,
      cx: dotX0 + dotGap * i,
      cy: dotY,
      radius: dotR,
      color: TRAFFIC_LIGHTS[i]!,
    });
  }

  return encodeRgbPng(cw, ch, rgb);
}

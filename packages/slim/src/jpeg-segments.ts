/**
 * 零依赖 JPEG 标记段解析与回插辅助：
 * 用于在 `mozjpeg` 零二次量化无损渐进式转码后，按 JFIF 规范完整回插原始
 * `APP2` (`ICC_PROFILE\0`) 色彩配置文件与非正立 `APP1` (`Exif\0\0`) 方向段。
 */

export interface ExtractJpegSegmentsOptions {
  icc: boolean;
  exif: boolean;
}

/** 从 JPEG 头部标记段中提取需要保留的 `APP2` (ICC) 与 `APP1` (Exif) 原始段字节 */
export function extractJpegAppSegments(
  buf: Buffer,
  options: ExtractJpegSegmentsOptions,
): Buffer[] {
  if ((!options.icc && !options.exif) || buf.length < 4) {
    return [];
  }
  const segments: Buffer[] = [];
  let offset = 0;
  while (offset < buf.length - 1) {
    if (buf[offset] !== 0xff) {
      offset += 1;
      continue;
    }
    while (offset < buf.length - 1 && buf[offset + 1] === 0xff) {
      offset += 1;
    }
    if (offset >= buf.length - 1) {
      break;
    }
    const marker = buf[offset + 1]!;
    if (
      marker === 0x00 ||
      marker === 0x01 ||
      (marker >= 0xd0 && marker <= 0xd7) ||
      marker === 0xd8
    ) {
      offset += 2;
      continue;
    }
    if (marker === 0xd9 || marker === 0xda) {
      break;
    }
    if (offset + 3 >= buf.length) {
      break;
    }
    const segLen = buf.readUInt16BE(offset + 2);
    if (segLen < 2 || offset + 2 + segLen > buf.length) {
      break;
    }
    const segEnd = offset + 2 + segLen;
    if (
      options.icc &&
      marker === 0xe2 &&
      segLen >= 14 &&
      buf.subarray(offset + 4, offset + 16).toString('ascii') ===
        'ICC_PROFILE\0'
    ) {
      segments.push(buf.subarray(offset, segEnd));
    } else if (
      options.exif &&
      marker === 0xe1 &&
      segLen >= 8 &&
      buf.subarray(offset + 4, offset + 10).toString('ascii') === 'Exif\0\0'
    ) {
      segments.push(buf.subarray(offset, segEnd));
    }
    offset = segEnd;
  }
  return segments;
}

/**
 * 将保留的 `APPn` 段回插到转码后 JPEG 中：
 * 遵循 JFIF 规范，若存在 `APP0` (`0xFFE0`) 则紧随其后插入，否则紧随 `SOI` (`0xFFD8`) 插入。
 */
export function spliceJpegSegmentsAfterApp0(
  jpegBuf: Buffer,
  segments: readonly Buffer[],
): Buffer {
  if (
    segments.length === 0 ||
    jpegBuf.length < 2 ||
    jpegBuf[0] !== 0xff ||
    jpegBuf[1] !== 0xd8
  ) {
    return jpegBuf;
  }
  let insertPos = 2;
  if (
    insertPos + 3 < jpegBuf.length &&
    jpegBuf[insertPos] === 0xff &&
    jpegBuf[insertPos + 1] === 0xe0
  ) {
    const app0Len = jpegBuf.readUInt16BE(insertPos + 2);
    if (app0Len >= 2 && insertPos + 2 + app0Len <= jpegBuf.length) {
      insertPos += 2 + app0Len;
    }
  }
  return Buffer.concat([
    jpegBuf.subarray(0, insertPos),
    ...segments,
    jpegBuf.subarray(insertPos),
  ]);
}

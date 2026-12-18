/**
 * 输出格式解析与 sharp 编码器配置 (扩展名 → 格式、默认文件名、有损质量策略)。
 */
import { extname } from 'node:path';

import type { Sharp } from 'sharp';

import { WatermarkError, type WatermarkLocale, loc } from './errors.ts';
import type { OutputFormat } from './types.ts';

const EXT_FORMAT: Readonly<Record<string, OutputFormat>> = {
  '.png': 'png',
  '.jpg': 'jpeg',
  '.jpeg': 'jpeg',
  '.jpe': 'jpeg',
  '.webp': 'webp',
  '.avif': 'avif',
  '.tif': 'tiff',
  '.tiff': 'tiff',
  '.gif': 'gif',
  '.bmp': 'bmp',
};

const FORMAT_EXT: Readonly<Record<OutputFormat, string>> = {
  png: '.png',
  jpeg: '.jpg',
  webp: '.webp',
  avif: '.avif',
  tiff: '.tiff',
  gif: '.gif',
  bmp: '.bmp',
};

/** 受支持的输出后缀 (小写, 含点) */
export const OUTPUT_EXTENSIONS: readonly string[] = Object.keys(EXT_FORMAT);

/** 由后缀推断输出格式, 未知后缀返回 `undefined` */
export function formatFromExt(ext: string): OutputFormat | undefined {
  return EXT_FORMAT[ext.toLowerCase()];
}

/** 将解码器报告的输入格式名映射为可输出格式 (无对应编码器时回退 `png`) */
export function outputFormatFromInput(detected: string): OutputFormat {
  if (detected === 'jpg') return 'jpeg';
  return (
    (Object.keys(FORMAT_EXT) as OutputFormat[]).find((f) => f === detected) ??
    'png'
  );
}

export interface ResolvedOutputName {
  filename: string;
  format: OutputFormat;
}

/**
 * 解析输出文件名与格式:
 * - 显式文件名: 后缀决定格式 (未知后缀报错, 无后缀沿用画布格式且不改名);
 * - 缺省: `output` + 画布来源后缀 (来源后缀不可输出时由画布实际格式推导)。
 */
export function resolveOutputName(
  filename: string | undefined,
  paperExt: string,
  paperFormat: OutputFormat,
  locale: WatermarkLocale | undefined,
): ResolvedOutputName {
  if (filename === undefined || filename === '') {
    const fromExt = formatFromExt(paperExt);
    if (fromExt !== undefined) {
      return { filename: `output${paperExt}`, format: fromExt };
    }
    return {
      filename: `output${FORMAT_EXT[paperFormat]}`,
      format: paperFormat,
    };
  }
  if (/[\\/:]/.test(filename) || filename === '.' || filename === '..') {
    throw new WatermarkError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `输出文件名不能包含路径分隔符或冒号, 也不能是 . / ..: "${filename}" (请改用 output.path 指定目录)`,
        `Output filename must not contain path separators or colons, nor be . / ..: "${filename}" (use output.path for the directory)`,
      ),
    );
  }
  const ext = extname(filename);
  if (ext === '') return { filename, format: paperFormat };
  const format = formatFromExt(ext);
  if (format === undefined) {
    throw new WatermarkError(
      'UNSUPPORTED_FORMAT',
      loc(
        locale,
        `不支持的输出格式 "${ext}" (可选 ${OUTPUT_EXTENSIONS.join(' ')})`,
        `Unsupported output format "${ext}" (use ${OUTPUT_EXTENSIONS.join(' ')})`,
      ),
    );
  }
  return { filename, format };
}

/** 为管线挂载对应格式的编码器 (BMP 由调用方走原始像素自编码, 此处不处理) */
export function applyEncoder(
  pipeline: Sharp,
  format: Exclude<OutputFormat, 'bmp'>,
  quality: number,
): Sharp {
  switch (format) {
    case 'png':
      return pipeline.png();
    case 'jpeg':
      return pipeline.jpeg({
        quality,
        // >= 95 的高质量档保留全色度 (避免彩色水印边缘色度毛边); 默认档走 4:2:0,
        // 实测 24 MP 画布编码耗时 -28% / 体积 -14%
        chromaSubsampling: quality >= 95 ? '4:4:4' : '4:2:0',
      });
    case 'webp':
      return pipeline.webp({ quality });
    case 'avif':
      return pipeline.avif({ quality });
    case 'tiff':
      return pipeline.tiff({ quality });
    case 'gif':
      return pipeline.gif();
  }
}

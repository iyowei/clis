/**
 * `@iyowei/watermark` 公开类型。
 */
import type { WatermarkLocale } from './errors.ts';

/** 命名摆放位置 (均为 `gap` 内边距参照, `center` 例外) */
export type NamedPosition =
  | 'center'
  | 'top-left'
  | 'left-top'
  | 'top-right'
  | 'right-top'
  | 'bottom-right'
  | 'right-bottom'
  | 'bottom-left'
  | 'left-bottom';

/** 完全手动指定水印左上角在画布上的坐标 (像素, 允许负值, 越界部分自动裁切) */
export interface PixelPosition {
  x: number;
  y: number;
}

export type WatermarkPosition = NamedPosition | PixelPosition;

/** 图片来源: 本地路径、`http(s)` URL、`URL` 对象或内存字节 */
export type ImageSource = string | URL | Uint8Array;

export type OutputFormat =
  'png' | 'jpeg' | 'webp' | 'avif' | 'tiff' | 'gif' | 'bmp';

export interface WatermarkOptions {
  /** 水印与画布边界的距离 (整数像素, 对 `center` 与坐标位置无效), 默认 8 */
  gap?: number;
  mark?: {
    /** 水印透明度 0~1, 默认 1 */
    opacity?: number;
    /** 水印缩放比例 (> 0), 默认 1 */
    scale?: number;
    /** 水印位置, 默认 `bottom-right` */
    position?: WatermarkPosition;
  };
  output?: {
    /** 输出文件名 (含后缀, 后缀决定格式), 默认 `output` + 画布后缀 */
    filename?: string;
    /** 输出目录, 默认 `process.cwd()`, 不存在时自动创建 */
    path?: string;
    /** 有损格式 (jpeg / webp / avif / tiff) 质量 1~100, 默认 92 */
    quality?: number;
  };
  /** 错误文案语言, 默认 `zh` */
  locale?: WatermarkLocale;
  /** 取消信号 (影响远程取数与各异步阶段衔接) */
  signal?: AbortSignal;
  /** 远程图片取数超时毫秒数, 默认 30000 */
  fetchTimeoutMs?: number;
  /**
   * 是否允许 `http(s)` 来源, 默认 `true`。服务端处理不可信输入时应设为 `false` (并自行取数后传字节),
   * 远程取数会跟随重定向且不做内网地址过滤。
   */
  allowRemote?: boolean;
}

/** 水印在画布上的落点 (均为整数像素, 位置可为负) */
export interface MarkPlacement {
  x: number;
  y: number;
  /** 缩放后的水印宽 */
  width: number;
  /** 缩放后的水印高 */
  height: number;
  /** 与画布存在可见重叠 (完全落在画布外时为 false, 画布原样输出) */
  visible: boolean;
}

export interface WatermarkInfo {
  format: OutputFormat;
  /** 输出宽 (等于画布自动旋正后的宽) */
  width: number;
  /** 输出高 */
  height: number;
  /** 输出字节数 */
  bytes: number;
  placement: MarkPlacement;
}

export interface WatermarkResult extends WatermarkInfo {
  ok: true;
  /** 输出文件绝对路径 */
  output: string;
  elapsedMs: number;
}

export interface WatermarkBufferResult extends WatermarkInfo {
  ok: true;
  data: Uint8Array;
  elapsedMs: number;
}

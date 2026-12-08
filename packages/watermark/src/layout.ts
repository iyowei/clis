/**
 * 水印布局纯函数: 选项归一化校验、缩放尺寸、落点解析与画布可见区裁切。
 * 零 IO 零依赖, 便于确定性单测。
 */
import { WatermarkError, type WatermarkLocale, loc } from './errors.ts';
import type {
  MarkPlacement,
  NamedPosition,
  WatermarkOptions,
  WatermarkPosition,
} from './types.ts';

/** 缩放后水印单边像素上限 (libvips 坐标上限 1e7) */
export const MAX_SCALED_SIDE = 10_000_000;
export const DEFAULT_GAP = 8;
export const DEFAULT_QUALITY = 92;
export const DEFAULT_POSITION: NamedPosition = 'bottom-right';

export const NAMED_POSITIONS: readonly NamedPosition[] = [
  'center',
  'top-left',
  'left-top',
  'top-right',
  'right-top',
  'bottom-right',
  'right-bottom',
  'bottom-left',
  'left-bottom',
];

export interface NormalizedOptions {
  gap: number;
  opacity: number;
  scale: number;
  position: NamedPosition | { x: number; y: number };
  quality: number;
}

function bad(
  locale: WatermarkLocale | undefined,
  zh: string,
  en: string,
): never {
  throw new WatermarkError('INVALID_ARGUMENT', loc(locale, zh, en));
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

/** 校验并解析位置: 大小写不敏感的命名位置, 或有限数值坐标 (四舍五入为整数) */
export function normalizePosition(
  position: WatermarkPosition | undefined,
  locale?: WatermarkLocale,
): NamedPosition | { x: number; y: number } {
  if (position === undefined) return DEFAULT_POSITION;
  if (typeof position === 'string') {
    const key = position.trim().toLowerCase();
    const hit = NAMED_POSITIONS.find((name) => name === key);
    if (hit !== undefined) return hit;
    return bad(
      locale,
      `水印位置无效: "${position}" (可选 ${NAMED_POSITIONS.join(' | ')} 或 x,y 坐标)`,
      `Invalid watermark position: "${position}" (use ${NAMED_POSITIONS.join(' | ')} or x,y coordinates)`,
    );
  }
  if (
    typeof position === 'object' &&
    position !== null &&
    isFiniteNumber(position.x) &&
    isFiniteNumber(position.y)
  ) {
    return { x: Math.round(position.x), y: Math.round(position.y) };
  }
  return bad(
    locale,
    '水印位置无效: 坐标 x / y 必须是有限数值',
    'Invalid watermark position: x and y must be finite numbers',
  );
}

/** 归一化全部数值选项并补默认值, 非法值抛 `INVALID_ARGUMENT` */
export function normalizeOptions(options: WatermarkOptions): NormalizedOptions {
  const { locale } = options;
  const gap = options.gap ?? DEFAULT_GAP;
  if (!isFiniteNumber(gap) || gap < 0) {
    bad(
      locale,
      `gap 必须是 >= 0 的有限数值, 收到 ${String(gap)}`,
      `gap must be a finite number >= 0, got ${String(gap)}`,
    );
  }
  const opacity = options.mark?.opacity ?? 1;
  if (!isFiniteNumber(opacity) || opacity < 0 || opacity > 1) {
    bad(
      locale,
      `opacity 必须在 0~1 之间, 收到 ${String(opacity)}`,
      `opacity must be within 0~1, got ${String(opacity)}`,
    );
  }
  const scale = options.mark?.scale ?? 1;
  if (!isFiniteNumber(scale) || scale <= 0) {
    bad(
      locale,
      `scale 必须是 > 0 的有限数值, 收到 ${String(scale)}`,
      `scale must be a finite number > 0, got ${String(scale)}`,
    );
  }
  const quality = options.output?.quality ?? DEFAULT_QUALITY;
  if (!isFiniteNumber(quality) || quality < 1 || quality > 100) {
    bad(
      locale,
      `quality 必须在 1~100 之间, 收到 ${String(quality)}`,
      `quality must be within 1~100, got ${String(quality)}`,
    );
  }
  return {
    gap: Math.round(gap),
    opacity,
    scale,
    position: normalizePosition(options.mark?.position, locale),
    quality: Math.round(quality),
  };
}

/** 按缩放比例得到水印目标尺寸 (四舍五入, 至少 1 像素) */
export function scaledSize(
  width: number,
  height: number,
  scale: number,
): { width: number; height: number } {
  return {
    width: Math.max(1, Math.round(width * scale)),
    height: Math.max(1, Math.round(height * scale)),
  };
}

/** 解析水印左上角落点 (整数像素, 可为负) */
export function resolveOrigin(
  position: NamedPosition | { x: number; y: number },
  gap: number,
  paper: { width: number; height: number },
  mark: { width: number; height: number },
): { x: number; y: number } {
  if (typeof position === 'object') return { x: position.x, y: position.y };
  const right = paper.width - mark.width - gap;
  const bottom = paper.height - mark.height - gap;
  switch (position) {
    case 'top-left':
    case 'left-top':
      return { x: gap, y: gap };
    case 'top-right':
    case 'right-top':
      return { x: right, y: gap };
    case 'bottom-right':
    case 'right-bottom':
      return { x: right, y: bottom };
    case 'bottom-left':
    case 'left-bottom':
      return { x: gap, y: bottom };
    case 'center':
      return {
        x: Math.round((paper.width - mark.width) / 2),
        y: Math.round((paper.height - mark.height) / 2),
      };
  }
}

export interface ClipRegion {
  /** 水印内部需保留区域的左上角 */
  left: number;
  top: number;
  width: number;
  height: number;
}

/** 水印与画布的重叠区: 无重叠返回 `null`, 否则返回水印自身坐标系下需保留的矩形 */
export function clipToPaper(
  origin: { x: number; y: number },
  mark: { width: number; height: number },
  paper: { width: number; height: number },
): ClipRegion | null {
  const x0 = Math.max(0, origin.x);
  const y0 = Math.max(0, origin.y);
  const x1 = Math.min(paper.width, origin.x + mark.width);
  const y1 = Math.min(paper.height, origin.y + mark.height);
  if (x1 <= x0 || y1 <= y0) return null;
  return {
    left: x0 - origin.x,
    top: y0 - origin.y,
    width: x1 - x0,
    height: y1 - y0,
  };
}

/** 汇总落点信息 (含是否可见) */
export function planPlacement(
  opts: Pick<NormalizedOptions, 'gap' | 'position' | 'scale'>,
  paper: { width: number; height: number },
  markNatural: { width: number; height: number },
  locale?: WatermarkLocale,
): { placement: MarkPlacement; clip: ClipRegion | null } {
  const size = scaledSize(markNatural.width, markNatural.height, opts.scale);
  if (size.width > MAX_SCALED_SIDE || size.height > MAX_SCALED_SIDE) {
    bad(
      locale,
      `scale 过大: 缩放后水印 ${size.width}x${size.height} 超过单边上限 ${MAX_SCALED_SIDE} 像素`,
      `scale too large: scaled watermark ${size.width}x${size.height} exceeds the ${MAX_SCALED_SIDE}px side limit`,
    );
  }
  const origin = resolveOrigin(opts.position, opts.gap, paper, size);
  const clip = clipToPaper(origin, size, paper);
  return {
    placement: { ...origin, ...size, visible: clip !== null },
    clip,
  };
}

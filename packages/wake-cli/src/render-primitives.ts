/**
 * `@iyowei/wake-cli` 终端渲染基础设施: 标准 ANSI SGR 着色、中英文混排显示宽度计算与状态徽章。
 */
import { paintSgr as paint } from '@iyowei/tty-color';
import { displayWidth, padEndDisplay } from '@iyowei/tty-width';
import { sanitizeLine } from '@iyowei/wake';

export const BAR_BLOCK = '▍';

export { displayWidth, paint };

/** 渲染反色顶栏徽章 + 副标题 */
export function renderHeader(
  subtitle: string,
  color: boolean,
  badgeLabel = 'WAKE',
): string {
  const badge = paint(`${BAR_BLOCK} ${badgeLabel} `, '1;7', color);
  return `${badge}  ${paint(subtitle, '1', color)}`;
}

/** 右侧填充空格以对齐混合中英文列宽 */
export function padDisplay(text: string, width: number): string {
  return padEndDisplay(text, width);
}

/** 对外部数据执行行级安全净化 (OF-14) */
export function sanitizeOutputLine(raw: string): string {
  return sanitizeLine(raw);
}

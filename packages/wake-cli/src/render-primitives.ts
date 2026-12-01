/**
 * `@iyowei/wake-cli` 终端渲染基础设施: 标准 ANSI SGR 着色、中英文混排显示宽度计算与状态徽章。
 */
import { paintSgr as paint } from '@iyowei/tty-color';
import { displayWidth, padEndDisplay } from '@iyowei/tty-width';
import { sanitizeLine } from '@iyowei/wake';

export const BAR_BLOCK = '▍';
export const NEUTRAL_BLOCK = '░';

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

/** 中性状态行: 2 空格缩进 + 中性块 + 整行压暗 */
export function neutralLine(text: string, color: boolean): string {
  return `  ${paint(`${NEUTRAL_BLOCK} ${text}`, '2', color)}`;
}

/** 警示/取消状态行: 2 空格缩进 + 粗黄 `!` + 黄色正文 */
export function statusWarnLine(text: string, color: boolean): string {
  return `  ${paint('!', '1;33', color)} ${paint(text, '33', color)}`;
}

/** 错误状态行 (区块内): 2 空格缩进 + 粗红 `✗` + 正文 */
export function statusErrorLine(text: string, color: boolean): string {
  return `  ${paint('✗', '1;31', color)} ${text}`;
}

/** 构造统一交互提问前缀 (`  ? <问题> [<提示>]: `) */
export function formatAskPrompt(
  question: string,
  hint: string | undefined,
  color: boolean,
): string {
  const glyph = paint('?', '36', color);
  const q = paint(question, '1', color);
  const hintSuffix =
    hint === undefined ? '' : ` ${paint(`[${hint}]`, '2', color)}`;
  const colon = paint(':', '2', color);
  return `  ${glyph} ${q}${hintSuffix}${colon} `;
}

/** 构造统一交互确认前缀 (`  ? <问题> (Y/n)/(y/N) `) */
export function formatConfirmPrompt(
  question: string,
  defaultYes: boolean,
  color: boolean,
): string {
  const glyph = paint('?', '36', color);
  const q = paint(question, '1', color);
  const mark = paint(defaultYes ? '(Y/n)' : '(y/N)', '2', color);
  return `  ${glyph} ${q} ${mark} `;
}

/** 右侧填充空格以对齐混合中英文列宽 */
export function padDisplay(text: string, width: number): string {
  return padEndDisplay(text, width);
}

/** 对外部数据执行行级安全净化 (OF-14) */
export function sanitizeOutputLine(raw: string): string {
  return sanitizeLine(raw);
}

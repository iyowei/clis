/**
 * `@iyowei/wake-cli` 错误、告警与中继失败原因的终端消毒与兜底格式化层。
 * `@iyowei/wake` 核心库已按 `locale` 原生输出双语消息, 此处仅做单行控制字符净化与非 `WakeError` 异常兜底。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { type WakeWarning, isWakeError } from '@iyowei/wake';

import { sanitizeOutputLine } from './render-primitives.ts';

/** 净化已由 `@iyowei/wake` 按目标语言生成的 `WakeWarning` 展示文本 */
export function localizeWakeWarning(warning: WakeWarning): string {
  return sanitizeOutputLine(warning.message);
}

/** 净化中继失败原因 (空原因按当前语言兜底) */
export function localizeRelayReason(
  reason: string | undefined,
  locale: Locale,
): string {
  if (reason === undefined || reason.trim() === '') {
    return t(locale, '未响应', 'failed');
  }
  return sanitizeOutputLine(reason);
}

/** 净化已本地化的 `WakeError` 文本, 并为通用非 `WakeError` 异常提供兜底文案 */
export function localizeWakeError(error: unknown, locale: Locale): string {
  if (isWakeError(error)) {
    const clean = sanitizeOutputLine(error.message);
    return clean !== ''
      ? clean
      : t(locale, '唤醒操作失败', 'Wake operation failed');
  }
  const raw = error instanceof Error ? error.message : String(error);
  const clean = sanitizeOutputLine(raw);
  return clean !== '' ? clean : t(locale, '未知错误', 'Unknown error');
}

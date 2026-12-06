/**
 * `@iyowei/doze-cli` 错误与告警展示适配:
 * 领域错误与告警文案由 `@iyowei/doze` 源头原生双语生成 (ADR 0031), 此处负责单行安全净化并为未知异常提供双语兜底文案。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { type DozeWarning, isDozeError } from '@iyowei/doze';

import { sanitizeOutputLine } from './render-primitives.ts';

/** 提取并净化 `DozeError` 或未知异常的展示文本 */
export function localizeDozeError(error: unknown, locale: Locale): string {
  if (isDozeError(error)) return sanitizeOutputLine(error.message);
  if (error instanceof Error && error.message.trim() !== '') {
    return sanitizeOutputLine(error.message);
  }
  return t(locale, '发生未知错误', 'An unexpected error occurred');
}

/** 净化领域告警文案 */
export function localizeDozeWarning(warning: DozeWarning): string {
  return sanitizeOutputLine(warning.message);
}

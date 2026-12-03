/**
 * `@iyowei/sweep-cli` 错误上下文补充原语:
 * `@iyowei/sweep` 已原生支持中英双语 (`locale`), 本模块仅在 CLI 层为 `INVALID_ARGUMENT` 附加生效配置路径。
 */
import type { Locale } from '@iyowei/cli-i18n';
import { isSweepError } from '@iyowei/sweep';

export function formatSweepError(
  error: unknown,
  activeConfigPath: string | undefined,
  locale: Locale,
): string {
  const baseMessage = error instanceof Error ? error.message : String(error);
  if (
    isSweepError(error) &&
    error.code === 'INVALID_ARGUMENT' &&
    activeConfigPath !== undefined
  ) {
    return locale === 'en'
      ? `${baseMessage} (config: ${activeConfigPath})`
      : `${baseMessage} (配置: ${activeConfigPath})`;
  }
  return baseMessage;
}

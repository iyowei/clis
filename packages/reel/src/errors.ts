/**
 * `@iyowei/reel` 结构化领域错误与原生双语文本辅助。
 */
import type { ReelErrorCode, ReelLocale } from './types.ts';

export function loc(
  locale: ReelLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

export class ReelError extends Error {
  readonly code: ReelErrorCode;

  constructor(code: ReelErrorCode, message: string) {
    super(message);
    this.name = 'ReelError';
    this.code = code;
  }
}

export function isReelError(err: unknown): err is ReelError {
  return err instanceof ReelError;
}

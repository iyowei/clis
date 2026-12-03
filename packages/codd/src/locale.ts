/**
 * `@iyowei/codd` 零依赖双语原语 (`zh` 默认以保持既有 API 调用方 100% 向后兼容)。
 */
export type CoddLocale = 'zh' | 'en';

export function loc(
  locale: CoddLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

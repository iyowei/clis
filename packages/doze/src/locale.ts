/**
 * `@iyowei/doze` 原生双语文案选择原语 (缺省中文, 零外部依赖)。
 */
export type DozeLocale = 'zh' | 'en';

export function loc(
  locale: DozeLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

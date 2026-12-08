/**
 * `@iyowei/redd` 原生双语辅助: 默认中文 (`'zh'`), 显式传 `'en'` 时直接输出英文,
 * 避免 CLI 层对错误文案或模板推导步骤进行事后回译。
 */
export type ReddLocale = 'zh' | 'en';

export const loc = (
  locale: ReddLocale | undefined,
  zh: string,
  en: string,
): string => (locale === 'en' ? en : zh);

/**
 * `@iyowei/wake` 零依赖双语消息原语 (`'zh' | 'en'`, 缺省 `'zh'` 保持向后兼容)。
 */
export type WakeLocale = 'zh' | 'en';

/** 按目标语言返回对应文案 (未指定或非 `'en'` 时默认返回中文) */
export function loc(
  locale: WakeLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

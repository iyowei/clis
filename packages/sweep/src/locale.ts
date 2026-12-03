/**
 * 轻量双语选择原语 (零依赖): 供 `@iyowei/sweep` 全模块原生输出中文或英文文案。
 * 上下游: 零内部依赖; `SweepLocale` 经 `index.ts` 公开导出, 供调用方与 `@iyowei/sweep-cli` 透传。
 */

/** `@iyowei/sweep` 支持的文案语言 (缺省 `'zh'`, 保持既有 API 100% 向后兼容) */
export type SweepLocale = 'zh' | 'en';

/** 按语言二选一返回中文或英文文案 (未传或非 `'en'` 一律取中文) */
export function loc(
  locale: SweepLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

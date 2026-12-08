/**
 * `@iyowei/db-state` 公共类型与统一异常 (`DbStateError`)。
 */

export type DbStateLocale = 'zh' | 'en';
export type DbToolId = 'codd' | 'redd';

export class DbStateError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DbStateError';
  }
}

export const dbLoc = (
  locale: DbStateLocale | undefined,
  zh: string,
  en: string,
): string => (locale === 'en' ? en : zh);

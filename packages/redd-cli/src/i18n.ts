/**
 * `@iyowei/redd-cli` 语言上下文原语: 管理当前 CLI 会话语言 (`zh` / `en`)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

let currentLocale: Locale = 'zh';

export function getReddLocale(): Locale {
  return currentLocale;
}

export function setReddLocale(locale: Locale): void {
  currentLocale = locale;
}

export function rt<T>(zh: T, en: T): T {
  return t(currentLocale, zh, en);
}

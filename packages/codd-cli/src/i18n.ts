/**
 * `@iyowei/codd-cli` 语言上下文原语:
 * 管理当前 CLI 会话语言 (`zh` / `en`), 供 CLI 视图与向导直接按 `locale` 输出双语文本;
 * 核心引擎 `@iyowei/codd` 已原生接受 `locale` 参数, 无需在 CLI 侧做正则回译。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

let currentLocale: Locale = 'zh';

export function getCoddLocale(): Locale {
  return currentLocale;
}

export function setCoddLocale(locale: Locale): void {
  currentLocale = locale;
}

export function ct<T>(zh: T, en: T): T {
  return t(currentLocale, zh, en);
}

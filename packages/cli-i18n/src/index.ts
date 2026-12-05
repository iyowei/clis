/**
 * `@iyowei/cli-i18n` 公共导出面: 系统语言探测、按工具独立偏好持久化、`--lang` 剥离与 `lang` 子命令。
 */
export {
  parseLangPreference,
  type DetectSystemLocaleOptions,
} from './detect.ts';
export {
  HELP_BAR_BLOCK,
  HELP_RULE,
  type HelpStyles,
  createHelpStyles,
  formatExitAndDocsSection,
  sanitizeCliText,
  scopeValueFlagsForSubcommand,
} from './help-primitives.ts';
export { formatLangHelp, runLangCommand } from './lang-command.ts';
export { isCliEntry } from './safe-fs.ts';
export {
  alignHelpRow,
  computeHelpDescColumn,
  displayWidth,
  padEndDisplay,
  padStartDisplay,
  resolveCliLocale,
  resolveLangConfigPath,
  resolveSafeHomeDir,
  type StripLangResult,
  stripLangArgs,
  t,
  writePersistedLang,
} from './resolve.ts';
export type {
  DetectedSystemLocale,
  LangCommandOptions,
  LangPreference,
  LangSource,
  Locale,
  ResolveLocaleOptions,
  ResolvedLocale,
} from './types.ts';

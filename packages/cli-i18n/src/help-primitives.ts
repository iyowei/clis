/**
 * `@iyowei/cli-i18n` 帮助页视觉原语:
 * 全仓 CLI 及共享子命令 (`lang` / `update` / 产品子命令) 共用同一套 SGR 样式、分隔线与收尾区块 (`退出码` + `文档与源码`),
 * 彻底消除各包与各子命令间的帮助结构漂移。
 */
import { alignHelpRow, t } from './resolve.ts';
import type { Locale } from './types.ts';

const ESC = String.fromCharCode(0x1b);

export const HELP_BAR_BLOCK = '▍';
export const HELP_RULE_WIDTH = 76;
export const HELP_RULE = '─'.repeat(HELP_RULE_WIDTH);

export interface HelpStyles {
  badge: (text: string) => string;
  section: (text: string) => string;
  bold: (text: string) => string;
  dim: (text: string) => string;
  token: (text: string) => string;
  green: (text: string) => string;
  red: (text: string) => string;
}

/** 施加受控标准 ANSI SGR 样式 (`enabled=false` 时零 ANSI 透出) */
export function paintHelp(text: string, sgr: string, enabled: boolean): string {
  if (!enabled || text === '') return text;
  return `${ESC}[${sgr}m${text}${ESC}[0m`;
}

/** 生成统一 HELP 页字体与色彩调色板 (`section` 统一为 `1;34` 蓝标题) */
export function createHelpStyles(color: boolean): HelpStyles {
  return {
    badge: (text: string) => paintHelp(text, '1;7', color),
    section: (text: string) => paintHelp(text, '1;34', color),
    bold: (text: string) => paintHelp(text, '1', color),
    dim: (text: string) => paintHelp(text, '2', color),
    token: (text: string) => paintHelp(text, '36', color),
    green: (text: string) => paintHelp(text, '1;32', color),
    red: (text: string) => paintHelp(text, '1;31', color),
  };
}

/** 统一渲染帮助页尾部的 `退出码` 与可选 `文档与源码` 区块 */
export function formatExitAndDocsSection(options: {
  locale: Locale;
  color: boolean;
  descCol: number;
  exitZeroDesc: string;
  exitOneDesc: string;
  docsUrl?: string;
  exitSectionTitle?: string;
  docsSectionTitle?: string;
}): string[] {
  const { locale, color, descCol } = options;
  const s = createHelpStyles(color);
  const exitTitle =
    options.exitSectionTitle ?? t(locale, '退出码', 'Exit Codes');
  const docsTitle =
    options.docsSectionTitle ?? t(locale, '文档与源码', 'Docs & Source');
  const lines = [
    `  ${s.section(exitTitle)}`,
    alignHelpRow(s.green('0'), '0', s.dim(options.exitZeroDesc), descCol),
    alignHelpRow(s.red('1'), '1', s.dim(options.exitOneDesc), descCol),
  ];
  const rawDocs = options.docsUrl?.trim();
  if (rawDocs !== undefined && rawDocs !== '') {
    lines.push('', `  ${s.section(docsTitle)}`, `    ${s.token(rawDocs)}`);
  }
  lines.push('');
  return lines;
}

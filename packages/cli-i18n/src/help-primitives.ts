/**
 * `@iyowei/cli-i18n` 帮助页视觉原语:
 * 全仓 CLI 及共享子命令 (`lang` / `update` / 产品子命令) 共用同一套 SGR 样式、分隔线与收尾区块 (`退出码` + `文档与源码`),
 * 彻底消除各包与各子命令间的帮助结构漂移。
 */
import { paintSgr, stripAnsi } from '@iyowei/cli-tty';

import { alignHelpRow, t } from './resolve.ts';
import type { Locale } from './types.ts';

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
  return paintSgr(text, sgr, enabled);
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

const BIDI_ZERO_WIDTH_RE = /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g;

/** 净化单行外部 CLI 文本 (剥除 7/8-bit ANSI/OSC、BiDi/零宽与 C0/C1 控制字符并折叠空白) */
export function sanitizeCliText(raw: string): string {
  return stripAnsi(raw)
    .replace(BIDI_ZERO_WIDTH_RE, '')
    .replace(/\p{Cc}/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/** 按首个非前导控制旗标子命令作用域计算有效值旗标集, 防止根命令将 update/uninstall 专属旗标误当值旗标穿透 `--` */
export function scopeValueFlagsForSubcommand(
  argv: readonly string[],
  options: {
    rootFlags: readonly string[];
    updateFlags: readonly string[];
    uninstallFlags: readonly string[];
    leadingBooleanFlags?: readonly string[];
  },
): ReadonlySet<string> {
  const leadBool = new Set(
    options.leadingBooleanFlags ?? [
      '--json',
      '-h',
      '--help',
      '-V',
      '--version',
    ],
  );
  let i = 0;
  while (i < argv.length) {
    const tok = argv[i]!;
    if (leadBool.has(tok)) {
      i += 1;
      continue;
    }
    if (tok === '--lang') {
      const next = argv[i + 1];
      i += next !== undefined && !next.startsWith('-') ? 2 : 1;
      continue;
    }
    if (tok.startsWith('--lang=')) {
      i += 1;
      continue;
    }
    break;
  }
  const head = argv[i];
  if (head === 'update') return new Set([...options.updateFlags, '--lang']);
  if (head === 'uninstall') {
    return new Set([...options.uninstallFlags, '--lang']);
  }
  return new Set([...options.rootFlags, '--lang']);
}

/**
 * `@iyowei/site-gate-cli` 双语分层帮助页渲染器 (全页单轴线对齐, 严格 <= 80 显示列, 零 ANSI 泄漏)。
 */
import {
  HELP_BAR_BLOCK,
  HELP_RULE,
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  createHelpStyles,
} from '@iyowei/cli-i18n';
import { paintSgr, wrapDisplay } from '@iyowei/cli-tty';

import { CATALOG_EN, CATALOG_ZH, type HelpCatalog } from './help-catalog.ts';

const GITHUB_URL =
  'https://github.com/iyowei/clis/tree/main/packages/site-gate-cli';
const MAX_LINE_COLS = 80;
const LINE_INDENT = '    ';

function paint(text: string, code: string, color: boolean): string {
  return paintSgr(text, code, color);
}

function examplePlainParts(item: HelpCatalog['examples'][number]): string[] {
  return [item.cmd, ...(item.tail ?? []).map(([, val]) => val)];
}

function computeDescColumn(cat: HelpCatalog): number {
  return computeHelpDescColumn([
    ...cat.subcommands.map((s) => s.name),
    ...cat.options.map((o) =>
      o.arg !== undefined ? `${o.flag} ${o.arg}` : o.flag,
    ),
    ...cat.examples.map((ex) => examplePlainParts(ex).join(' ')),
    ...cat.notes.map((n) => n.label),
    ...cat.exitCodes.map((e) => e.label),
  ]);
}

function formatWrappedRow(
  styledLeft: string,
  plainLeft: string,
  desc: string,
  descCol: number,
  maxRightCols: number,
  paintDesc: (s: string) => string,
): string[] {
  const wrapped = wrapDisplay(desc, maxRightCols);
  const first = alignHelpRow(
    styledLeft,
    plainLeft,
    paintDesc(wrapped[0] ?? ''),
    descCol,
    LINE_INDENT,
  );
  if (wrapped.length <= 1) return [first];
  const contIndent = ' '.repeat(LINE_INDENT.length + descCol);
  return [
    first,
    ...wrapped.slice(1).map((ln) => `${contIndent}${paintDesc(ln)}`),
  ];
}

function renderExampleLines(
  item: HelpCatalog['examples'][number],
  color: boolean,
  descCol: number,
  maxRightCols: number,
  dim: (s: string) => string,
): string[] {
  const plain = examplePlainParts(item).join(' ');
  const parts = [paint(item.cmd, '1', color)];
  for (const [kind, val] of item.tail ?? []) {
    parts.push(paint(val, kind === 'arg' ? '36' : '2', color));
  }
  return formatWrappedRow(
    parts.join(' '),
    plain,
    item.desc,
    descCol,
    maxRightCols,
    dim,
  );
}

/** 渲染双语 CLI 帮助页 (中英均严格 <= 80 显示列) */
export function helpText(
  version: string,
  color: boolean,
  locale: Locale = 'zh',
): string {
  const c = locale === 'zh' ? CATALOG_ZH : CATALOG_EN;
  const s = createHelpStyles(color);
  const descCol = computeDescColumn(c);
  const maxRightCols = Math.max(
    24,
    MAX_LINE_COLS - LINE_INDENT.length - descCol,
  );
  const heading = (title: string): string => `  ${s.section(title)}`;
  const lines: string[] = [''];

  const badge = s.badge(`${HELP_BAR_BLOCK} SITE-GATE `);
  lines.push(`  ${badge}  ${s.bold(c.subtitle)} ${s.dim(`v${version}`)}`);
  for (const summaryLine of wrapDisplay(c.summary, MAX_LINE_COLS - 2)) {
    lines.push(`  ${s.dim(summaryLine)}`);
  }
  lines.push(`  ${s.dim(HELP_RULE)}`);
  lines.push('');

  lines.push(heading(c.sections.usage));
  for (const u of c.usageArgs) {
    lines.push(`    ${s.bold('site-gate')} ${s.dim(u)}`);
  }
  lines.push('');

  lines.push(heading(c.sections.subcommands));
  for (const item of c.subcommands) {
    lines.push(
      ...formatWrappedRow(
        s.token(item.name),
        item.name,
        item.desc,
        descCol,
        maxRightCols,
        s.dim,
      ),
    );
  }
  lines.push('');

  lines.push(heading(c.sections.options));
  for (const item of c.options) {
    const plainLeft =
      item.arg !== undefined ? `${item.flag} ${item.arg}` : item.flag;
    const flagStyled = s.token(item.flag);
    const styledLeft =
      item.arg !== undefined ? `${flagStyled} ${s.dim(item.arg)}` : flagStyled;
    lines.push(
      ...formatWrappedRow(
        styledLeft,
        plainLeft,
        item.desc,
        descCol,
        maxRightCols,
        s.dim,
      ),
    );
  }
  lines.push('');

  lines.push(heading(c.sections.examples));
  for (const item of c.examples) {
    lines.push(
      ...renderExampleLines(item, color, descCol, maxRightCols, s.dim),
    );
  }
  lines.push('');

  lines.push(heading(c.sections.notes));
  for (const item of c.notes) {
    lines.push(
      ...formatWrappedRow(
        paint(item.label, '33', color),
        item.label,
        item.desc,
        descCol,
        maxRightCols,
        s.dim,
      ),
    );
  }
  lines.push('');

  lines.push(heading(c.sections.exitCodes));
  for (const item of c.exitCodes) {
    let styledCode = s.red(item.label);
    if (item.tone === 'green') styledCode = s.green(item.label);
    else if (item.tone === 'amber') {
      styledCode = paint(item.label, '1;33', color);
    }
    lines.push(
      ...formatWrappedRow(
        styledCode,
        item.label,
        item.desc,
        descCol,
        maxRightCols,
        s.dim,
      ),
    );
  }
  lines.push('');

  const docsUrl =
    locale === 'zh'
      ? 'https://github.com/iyowei/clis/blob/main/packages/site-gate-cli/README.zh-CN.md'
      : 'https://github.com/iyowei/clis/blob/main/packages/site-gate-cli/README.md';
  lines.push(heading(c.sections.docs));
  lines.push(`    ${s.token(GITHUB_URL)}`);
  lines.push(`    ${s.token(docsUrl)}`);
  lines.push('');

  return lines.join('\n');
}

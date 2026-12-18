/**
 * 终端排版组件 (支持中英双语): 页眉、分段步骤指示器、圆角面板、KV 列表与参数/汇总卡片。
 */
import { stderr, stdout } from 'node:process';

import type { FormulaStep } from '@iyowei/redd';

import { rt } from '../i18n.ts';
import {
  SUMMARY_LABEL_COL,
  currentTheme,
  displayWidth,
  fg,
  getBoxWidth,
  getTermCols,
  hasColor,
  hasStderrColor,
  padEndDisplay,
  palette,
  stripAnsi,
  truncateDisplay,
  wrapMultiline,
} from './ansi.ts';

export { wrapMultiline };

const BIDI_ZERO_WIDTH_RE = /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g;

const sanitizeSingleLine = (text: string): string =>
  stripAnsi(text)
    .replace(BIDI_ZERO_WIDTH_RE, '')
    .replace(/\p{Cc}/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();

export const printCompletedRow = (label: string, value: string): void => {
  const paddedKey = padEndDisplay(sanitizeSingleLine(label), SUMMARY_LABEL_COL);
  console.log(
    `    ${palette.green('✓', true)}  ${palette.muted(paddedKey)}  ${palette.primary(sanitizeSingleLine(value))}`,
  );
};

export const printHeader = (subtitle: string, lead?: string): void => {
  // 含 2 格左缩进后严格 <= 80 列 (窄屏仍按 getBoxWidth() 自适应)
  const w = Math.min(getBoxWidth(), 78);
  const badgePlain = ' Redd ';
  const leftPrefixW = displayWidth(badgePlain) + 2;
  const rightPlain = 'Redis 8';
  const rightW = displayWidth(rightPlain);
  const maxSubW = Math.max(1, w - leftPrefixW - 2 - rightW);
  const cleanSub = truncateDisplay(sanitizeSingleLine(subtitle), maxSubW);
  const gap = Math.max(2, w - leftPrefixW - displayWidth(cleanSub) - rightW);

  console.log('');
  console.log(
    `  ${palette.badge('Redd')}  ${palette.title(cleanSub)}${' '.repeat(gap)}${palette.dim(rightPlain)}`,
  );
  if (lead) {
    for (const line of wrapMultiline(sanitizeAlertMultiline(lead), w)) {
      console.log(`  ${palette.muted(line)}`);
    }
  }
  console.log(`  ${palette.rule('─'.repeat(w))}`);
};

const renderStepTrack = (step: string): string => {
  const m = /^(\d+)\s*\/\s*(\d+)$/.exec(step.trim());
  if (!m) return palette.blue('◉', true);
  const cur = Number(m[1]);
  const tot = Number(m[2]);
  const nodes: string[] = [];
  for (let i = 1; i <= tot; i += 1) {
    if (i < cur) nodes.push(palette.green('●'));
    else if (i === cur) nodes.push(palette.blue('◉', true));
    else nodes.push(palette.dim('○'));
  }
  let joined = '';
  for (let i = 0; i < nodes.length; i += 1) {
    joined += nodes[i];
    if (i < nodes.length - 1) {
      joined += i < cur - 1 ? palette.green('━━') : palette.rule('──');
    }
  }
  return joined;
};

export const printSection = (
  step: string,
  title: string,
  subtitle?: string,
): void => {
  const track = renderStepTrack(step);
  console.log('');
  console.log(
    `  ${track}   ${palette.dim(rt(`步骤 ${step}`, `Step ${step}`))}  ${palette.title(sanitizeSingleLine(title))}`,
  );
  if (subtitle) {
    const w = Math.max(14, getBoxWidth() - 4);
    for (const ln of wrapMultiline(sanitizeAlertMultiline(subtitle), w)) {
      console.log(`    ${palette.muted(ln)}`);
    }
  }
  console.log('');
};

export const printSubGroup = (title: string, gap = true): void => {
  if (gap) console.log('');
  console.log(`    ${palette.subtleBadge(sanitizeSingleLine(title))}`);
};

export const formatKVLines = (
  rows: Array<[string, string]>,
  indent = 4,
  termCols = getTermCols(),
): string[] => {
  const maxW = Math.max(16, termCols - indent - 2);
  const cleanRows: Array<[string, string]> = rows.map(([k, v]) => [
    sanitizeSingleLine(k),
    sanitizeAlertMultiline(v),
  ]);
  const naturalKeyW = Math.max(...cleanRows.map(([k]) => displayWidth(k)), 8);
  const keyW = Math.min(
    24,
    Math.max(6, Math.floor(maxW * 0.4)),
    naturalKeyW + 2,
  );
  const valW = Math.max(8, maxW - keyW - 1);
  const pad = ' '.repeat(indent);
  const out: string[] = [];
  for (const [k, v] of cleanRows) {
    const kFit = padEndDisplay(truncateDisplay(k, keyW), keyW);
    const wrapped = wrapMultiline(v, valW);
    out.push(`${pad}${palette.mono(kFit)} ${palette.muted(wrapped[0] ?? '')}`);
    for (let i = 1; i < wrapped.length; i += 1) {
      out.push(`${pad}${' '.repeat(keyW)} ${palette.muted(wrapped[i]!)}`);
    }
  }
  return out;
};

export const printKV = (rows: Array<[string, string]>, indent = 4): void => {
  for (const line of formatKVLines(rows, indent)) {
    console.log(line);
  }
};

export const formatBoxLines = (
  title: string,
  subtitle: string | undefined,
  renderedLines: string[],
  indent = 2,
  boxW = getBoxWidth(),
): string[] => {
  const safeBoxW = Math.max(20, boxW);
  const innerW = safeBoxW - 6;
  const pad = ' '.repeat(indent);
  const horiz = '─'.repeat(safeBoxW - 2);
  const cleanTitle = sanitizeSingleLine(title);
  const out: string[] = [''];

  if (subtitle) {
    const cleanSub = sanitizeSingleLine(subtitle);
    const maxTitleW = Math.max(4, safeBoxW - 8);
    const titleClipped = truncateDisplay(cleanTitle, maxTitleW);
    const maxSubW = Math.max(4, safeBoxW - displayWidth(titleClipped) - 2);
    const subClipped = truncateDisplay(cleanSub, maxSubW);
    const gap = Math.max(
      2,
      safeBoxW - displayWidth(titleClipped) - displayWidth(subClipped),
    );
    out.push(
      `${pad}${palette.title(titleClipped)}${' '.repeat(gap)}${palette.dim(subClipped)}`,
    );
  } else {
    out.push(`${pad}${palette.title(truncateDisplay(cleanTitle, safeBoxW))}`);
  }

  out.push(`${pad}${palette.rule(`╭${horiz}╮`)}`);
  out.push(
    `${pad}${palette.rule('│')}  ${' '.repeat(innerW)}  ${palette.rule('│')}`,
  );
  for (const rawLine of renderedLines) {
    for (const seg of rawLine.split(/\r?\n/)) {
      const fitted =
        displayWidth(seg) > innerW
          ? truncateDisplay(stripAnsi(seg), innerW)
          : seg;
      out.push(
        `${pad}${palette.rule('│')}  ${padEndDisplay(fitted, innerW)}  ${palette.rule('│')}`,
      );
    }
  }
  out.push(
    `${pad}${palette.rule('│')}  ${' '.repeat(innerW)}  ${palette.rule('│')}`,
  );
  out.push(`${pad}${palette.rule(`╰${horiz}╯`)}`);
  return out;
};

export const drawBox = (
  title: string,
  subtitle: string | undefined,
  renderedLines: string[],
  indent = 2,
): void => {
  for (const line of formatBoxLines(title, subtitle, renderedLines, indent)) {
    console.log(line);
  }
};

export const formatFormulaCardLines = (
  hardwareSummary: string,
  steps: FormulaStep[],
  boxW = getBoxWidth(),
): string[] => {
  const safeBoxW = Math.max(20, boxW);
  const innerW = safeBoxW - 6;
  const labels = steps.map((s) => sanitizeSingleLine(s.label || s.key));
  const rawCol1 = Math.min(
    18,
    Math.max(...labels.map((l) => displayWidth(l)), 10),
  );
  const rawCol2 = Math.min(
    22,
    Math.max(...steps.map((s) => displayWidth(sanitizeSingleLine(s.value))), 8),
  );
  const minDescW = Math.min(12, Math.max(6, Math.floor(innerW * 0.32)));
  const maxColsBudget = Math.max(8, innerW - minDescW - 4);
  const col1 =
    rawCol1 + rawCol2 <= maxColsBudget
      ? rawCol1
      : Math.max(4, Math.floor(maxColsBudget * 0.5));
  const col2 =
    rawCol1 + rawCol2 <= maxColsBudget
      ? rawCol2
      : Math.max(4, maxColsBudget - col1);
  const descW = Math.max(4, innerW - col1 - col2 - 4);

  const lines: string[] = [];
  for (const s of steps) {
    const lblPlain = truncateDisplay(
      sanitizeSingleLine(s.label || s.key),
      col1,
    );
    const valPlain = truncateDisplay(sanitizeSingleLine(s.value), col2);
    const wrapped = wrapMultiline(
      sanitizeAlertMultiline(s.plainReason || s.formula),
      descW,
    );

    const kStyled = palette.primary(padEndDisplay(lblPlain, col1));
    const vStyled = palette.green(padEndDisplay(valPlain, col2), true);
    lines.push(`${kStyled}  ${vStyled}  ${palette.muted(wrapped[0] ?? '')}`);
    for (let i = 1; i < wrapped.length; i += 1) {
      lines.push(
        `${' '.repeat(col1)}  ${' '.repeat(col2)}  ${palette.muted(wrapped[i]!)}`,
      );
    }
  }
  return formatBoxLines(
    rt('已为你自动测算最佳运行参数', 'Optimal Sizing Parameters'),
    hardwareSummary,
    lines,
    2,
    safeBoxW,
  );
};

export const printFormulaCard = (
  hardwareSummary: string,
  steps: FormulaStep[],
): void => {
  for (const line of formatFormulaCardLines(hardwareSummary, steps)) {
    console.log(line);
  }
};

export const formatSummaryCardLines = (
  title: string,
  badgeText: string,
  rows: Array<[string, string]>,
  boxW = getBoxWidth(),
): string[] => {
  const safeBoxW = Math.max(20, boxW);
  const innerW = safeBoxW - 6;
  const cleanRows: Array<[string, string]> = rows.map(([k, v]) => [
    sanitizeSingleLine(k),
    sanitizeAlertMultiline(v),
  ]);
  const naturalKeyW = Math.max(...cleanRows.map(([k]) => displayWidth(k)), 8);
  const maxKeyW = Math.max(6, Math.min(22, Math.floor(innerW * 0.42)));
  const keyW = Math.min(maxKeyW, naturalKeyW + 2);
  const valW = Math.max(6, innerW - keyW - 2);
  const lines: string[] = [];
  for (const [k, v] of cleanRows) {
    const kPart = palette.muted(padEndDisplay(truncateDisplay(k, keyW), keyW));
    const wrapped = wrapMultiline(v, valW);
    lines.push(`${kPart}  ${palette.mono(wrapped[0] ?? '')}`);
    for (let i = 1; i < wrapped.length; i += 1) {
      lines.push(`${' '.repeat(keyW)}  ${palette.mono(wrapped[i]!)}`);
    }
  }
  return formatBoxLines(
    sanitizeSingleLine(title),
    sanitizeSingleLine(badgeText),
    lines,
    2,
    safeBoxW,
  );
};

export const printSummaryCard = (
  title: string,
  badgeText: string,
  rows: Array<[string, string]>,
): void => {
  for (const line of formatSummaryCardLines(title, badgeText, rows)) {
    console.log(line);
  }
};

const alertGlyph = (
  kind: 'ok' | 'warn' | 'err',
  colorEnabled: boolean,
): string => {
  if (kind === 'ok') return fg(currentTheme().green, '✓', true, colorEnabled);
  if (kind === 'warn')
    return fg(currentTheme().orange, '!', true, colorEnabled);
  return fg(currentTheme().red, '✕', true, colorEnabled);
};

const alertStyle = (
  kind: 'ok' | 'warn' | 'err',
  colorEnabled: boolean,
): ((s: string) => string) => {
  if (kind === 'err')
    return (s: string) => fg(currentTheme().red, s, false, colorEnabled);
  if (kind === 'warn')
    return (s: string) => fg(currentTheme().orange, s, false, colorEnabled);
  return (s: string) => fg(currentTheme().labelPrimary, s, false, colorEnabled);
};

const sanitizeAlertMultiline = (raw: string): string =>
  raw
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) =>
      stripAnsi(line)
        .replace(BIDI_ZERO_WIDTH_RE, '')
        .replace(/\p{Cc}/gu, ' '),
    )
    .join('\n');

export const printAlert = (
  kind: 'ok' | 'warn' | 'err',
  msg: string,
  stream?: 'stdout' | 'stderr',
): void => {
  const w = Math.max(12, getBoxWidth() - 6);
  const wrapped = wrapMultiline(sanitizeAlertMultiline(msg), w);
  const useStderr = stream !== undefined ? stream === 'stderr' : kind === 'err';
  const target = useStderr ? stderr : stdout;
  const colorEnabled = useStderr ? hasStderrColor() : hasColor();
  const glyph = alertGlyph(kind, colorEnabled);
  const styleFn = alertStyle(kind, colorEnabled);
  target.write(`    ${glyph}  ${styleFn(wrapped[0] ?? '')}\n`);
  for (let i = 1; i < wrapped.length; i += 1) {
    target.write(`       ${styleFn(wrapped[i]!)}\n`);
  }
};

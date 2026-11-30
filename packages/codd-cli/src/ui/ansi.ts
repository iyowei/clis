/**
 * Apple Human Interface Guidelines (HIG) 级终端色彩、全角宽度、安全折行与光标微控引擎。
 * 供 `ui/widgets.ts`、`ui/prompts.ts`、`ui/text-input.ts`、`ui/raw-session.ts` 与 `cli.ts` 共用。
 * - 遵循 Apple System Colors (macOS Sequoia Dark / Light 自适应 sRGB 与 256 色回退, 支持 `CODD_THEME`/`COLORFGBG`)
 * - 表面涂装 (`paintSurface`) 与 DECSCUSR 细竖线光标 (`\x1b[6 q`) 退出自动复位
 */
import { stderr, stdin, stdout } from 'node:process';

import {
  isLightBackgroundEnv,
  paintFg,
  paintFgOnBg,
  supportsStreamColor,
  supportsTrueColor,
} from '@iyowei/tty-color';
import {
  charWidth,
  countPhysicalLines as countPhysicalLinesForCols,
  displayWidth,
  padEndDisplay,
  stripAnsi,
  truncateDisplay,
  wrapDisplay,
  wrapMultiline,
} from '@iyowei/tty-width';

export {
  charWidth,
  displayWidth,
  padEndDisplay,
  stripAnsi,
  truncateDisplay,
  wrapDisplay,
  wrapMultiline,
};

export const SUMMARY_LABEL_COL = 16;

export const hasColor = (stream: { isTTY?: boolean } = stdout): boolean =>
  supportsStreamColor(stream);

export const hasStderrColor = (): boolean => supportsStreamColor(stderr);

export const isInteractive = (): boolean =>
  Boolean(stdin.isTTY && stdout.isTTY) &&
  process.env.TERM?.toLowerCase() !== 'dumb';

export const isTrueColor = (): boolean => supportsTrueColor();

/** 自动感知浅色与深色终端背景 (支持 CODD_THEME=light|dark 与标准 COLORFGBG 环境变量) */
export const detectLightTerminal = (): boolean =>
  isLightBackgroundEnv(process.env, process.env.CODD_THEME);

export interface SemanticTheme {
  labelPrimary: [string, string];
  labelSecondary: [string, string];
  labelTertiary: [string, string];
  separator: [string, string];
  blue: [string, string];
  blueSubtle: [string, string];
  green: [string, string];
  orange: [string, string];
  red: [string, string];
  cyan: [string, string];
  selectionBg: [string, string];
  inputBg: [string, string];
  keycapBg: [string, string];
}

const DARK_THEME: SemanticTheme = {
  labelPrimary: ['245;245;247', '255'],
  labelSecondary: ['161;161;166', '248'],
  labelTertiary: ['110;110;115', '242'],
  separator: ['56;56;58', '238'],
  blue: ['10;132;255', '39'],
  blueSubtle: ['142;192;255', '117'],
  green: ['48;209;88', '42'],
  orange: ['255;159;10', '214'],
  red: ['255;69;58', '203'],
  cyan: ['100;210;255', '81'],
  selectionBg: ['20;35;58', '236'],
  inputBg: ['28;28;32', '235'],
  keycapBg: ['44;44;48', '237'],
};

const LIGHT_THEME: SemanticTheme = {
  labelPrimary: ['29;29;31', '234'],
  labelSecondary: ['110;110;115', '242'],
  labelTertiary: ['142;142;147', '246'],
  separator: ['210;210;215', '252'],
  blue: ['0;122;255', '27'],
  blueSubtle: ['26;95;180', '25'],
  green: ['40;167;69', '34'],
  orange: ['196;102;0', '166'],
  red: ['215;0;21', '160'],
  cyan: ['0;102;204', '26'],
  selectionBg: ['230;241;255', '195'],
  inputBg: ['242;242;247', '255'],
  keycapBg: ['229;229;234', '254'],
};

export const currentTheme = (): SemanticTheme =>
  detectLightTerminal() ? LIGHT_THEME : DARK_THEME;

export const fg = (
  pair: [string, string],
  text: string,
  bold = false,
  colorEnabled = hasColor(),
): string => paintFg(pair, text, colorEnabled, isTrueColor(), bold);

const fgOnBg = (
  fgPair: [string, string],
  bgPair: [string, string],
  text: string,
  bold = false,
): string => paintFgOnBg(fgPair, bgPair, text, hasColor(), isTrueColor(), bold);

/** 统计一组输出行在给定终端列宽下实际占用的物理终端行数 (含软折行) */
export const countPhysicalLines = (
  lines: readonly string[],
  termCols = getTermCols(),
): number => countPhysicalLinesForCols(lines, termCols);

/** 将含局部前景色的行铺满统一表面底色, 保证整条选中带或输入槽右侧边缘笔直齐整 */
export const paintSurface = (
  content: string,
  totalWidth: number,
  bgTok: [string, string],
): string => {
  const padded = padEndDisplay(content, totalWidth);
  if (!hasColor()) return padded;
  const bgSeq = isTrueColor()
    ? `\x1b[48;2;${bgTok[0]}m`
    : `\x1b[48;5;${bgTok[1]}m`;
  const reapplied = padded.replaceAll('\x1b[0m', `\x1b[0m${bgSeq}`);
  return `${bgSeq}${reapplied}\x1b[0m`;
};

export const palette = {
  title: (t: string) => fg(currentTheme().labelPrimary, t, true),
  primary: (t: string) => fg(currentTheme().labelPrimary, t, false),
  body: (t: string) => fg(currentTheme().labelSecondary, t, false),
  muted: (t: string) => fg(currentTheme().labelSecondary, t, false),
  dim: (t: string) => fg(currentTheme().labelTertiary, t, false),
  rule: (t: string) => fg(currentTheme().separator, t, false),
  blue: (t: string, bold = false) => fg(currentTheme().blue, t, bold),
  blueSubtle: (t: string) => fg(currentTheme().blueSubtle, t, false),
  green: (t: string, bold = false) => fg(currentTheme().green, t, bold),
  amber: (t: string, bold = false) => fg(currentTheme().orange, t, bold),
  red: (t: string, bold = false) => fg(currentTheme().red, t, bold),
  mono: (t: string) => fg(currentTheme().cyan, t, false),
  badge: (t: string) =>
    fgOnBg(['255;255;255', '255'], currentTheme().blue, ` ${t} `, true),
  subtleBadge: (t: string) =>
    fgOnBg(currentTheme().blue, currentTheme().keycapBg, ` ${t} `, false),
  keycap: (t: string) =>
    fgOnBg(
      currentTheme().labelSecondary,
      currentTheme().keycapBg,
      ` ${t} `,
      false,
    ),
  pillActive: (t: string) =>
    fgOnBg(['255;255;255', '255'], currentTheme().blue, `  ${t}  `, true),
  pillIdle: (t: string) =>
    fgOnBg(
      currentTheme().labelSecondary,
      currentTheme().keycapBg,
      `  ${t}  `,
      false,
    ),
};

let cursorManaged = false;
const ensureCursorExitHook = (): void => {
  if (cursorManaged) return;
  cursorManaged = true;
  process.once('exit', () => {
    if (isInteractive()) {
      stdout.write('\x1b[0 q\x1b[?25h');
    }
  });
};

export const hideCursor = (): void => {
  if (!isInteractive()) return;
  ensureCursorExitHook();
  stdout.write('\x1b[?25l');
};

export const showAppleBarCursor = (): void => {
  if (!isInteractive()) return;
  ensureCursorExitHook();
  stdout.write('\x1b[6 q\x1b[?25h');
};

export const restoreDefaultCursor = (): void => {
  if (!isInteractive()) return;
  stdout.write('\x1b[0 q\x1b[?25h');
};

export const eraseBlock = (lineCount: number): void => {
  if (!isInteractive() || lineCount <= 0) return;
  stdout.write(`\r\x1b[${lineCount}A\x1b[0J`);
};

export const getTermCols = (): number => stdout.columns || 80;

/** 严格钳制卡片宽度在终端实际列宽内 (<= Math.max(20, getTermCols() - 4)), 防止窄屏触发软折行残影 */
export const getBoxWidth = (min = 58, max = 88): number => {
  const hardCap = Math.max(20, getTermCols() - 4);
  const boundedMin = Math.min(min, hardCap);
  return Math.min(max, Math.max(boundedMin, hardCap));
};

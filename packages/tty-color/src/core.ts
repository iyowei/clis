/**
 * 终端色彩能力判定与 ANSI SGR 样式渲染纯核 (100% 纯函数, 零宿主 I/O)。
 */

const ESC = String.fromCharCode(0x1b);

/** 已知原生支持 24-bit TrueColor 的终端程序标识 (刻意排除仅 256 色的 Apple Terminal.app) */
const TRUECOLOR_TERM_PROGRAMS: readonly string[] = [
  'iterm',
  'vscode',
  'ghostty',
  'warp',
  'wezterm',
];

/** stdout 与 stderr 各自独立的着色开关 (任一通道重定向为非 TTY 时互不串色) */
export interface ColorChannels {
  stdout: boolean;
  stderr: boolean;
}

/** 终端色彩能力判定所需的最小环境变量子集 (兼容 ProcessEnv 与测试注入对象) */
export interface ColorEnv {
  readonly NO_COLOR?: string;
  readonly TERM?: string;
  readonly COLORTERM?: string;
  readonly TERM_PROGRAM?: string;
  readonly WT_SESSION?: string;
  readonly COLORFGBG?: string;
  readonly [key: string]: string | undefined;
}

/** stdout / stderr 的 TTY 布尔状态 */
export interface TtyFlags {
  stdout?: boolean;
  stderr?: boolean;
}

/** 双模色彩对: `[24-bit RGB ("r;g;b"), 256 色回退索引 ("0".."255")]` */
export type ColorPair = readonly [rgb: string, c256: string];

/** 判定给定环境变量是否允许输出 ANSI 颜色 (遵循 NO_COLOR 与 TERM=dumb 约定) */
export function isColorAllowedByEnv(env: ColorEnv): boolean {
  return !env.NO_COLOR && env.TERM?.toLowerCase() !== 'dumb';
}

/** 根据环境变量与双通道 TTY 标志解析独立的 stdout / stderr 着色开关 */
export function resolveColorChannels(
  env: ColorEnv,
  tty: TtyFlags,
): ColorChannels {
  const allowed = isColorAllowedByEnv(env);
  return {
    stdout: allowed && tty.stdout === true,
    stderr: allowed && tty.stderr === true,
  };
}

/** 判定终端环境变量是否表明支持 24-bit TrueColor */
export function isTrueColorEnv(env: ColorEnv): boolean {
  if (env.WT_SESSION !== undefined && env.WT_SESSION !== '') return true;
  const colorTerm = (env.COLORTERM ?? '').toLowerCase();
  if (colorTerm.includes('truecolor') || colorTerm.includes('24bit')) {
    return true;
  }
  const termProgram = (env.TERM_PROGRAM ?? '').toLowerCase();
  return TRUECOLOR_TERM_PROGRAMS.some((item) => termProgram.includes(item));
}

/**
 * 判定终端是否为浅色背景:
 * 优先采纳显式 `explicitTheme` (`light` / `dark`), 其次解析标准 `COLORFGBG` 末段背景色号 (`>= 7 && !== 8`)。
 */
export function isLightBackgroundEnv(
  env: ColorEnv,
  explicitTheme?: string,
): boolean {
  const explicit = (explicitTheme ?? '').trim().toLowerCase();
  if (explicit === 'light') return true;
  if (explicit === 'dark') return false;
  const fgbg = env.COLORFGBG;
  if (fgbg !== undefined && fgbg !== '') {
    const parts = fgbg.split(';');
    const bg = Number(parts[parts.length - 1]);
    if (Number.isFinite(bg) && bg >= 7 && bg !== 8) return true;
  }
  return false;
}

/** 施加受控标准 ANSI SGR 样式 (`enabled=false` 或空串时零 ANSI 透出) */
export function paintSgr(text: string, sgr: string, enabled: boolean): string {
  if (!enabled || text === '') return text;
  return `${ESC}[${sgr}m${text}${ESC}[0m`;
}

/** 施加 24-bit TrueColor 或 256 色降级前景色 (`enabled=false` 或空串时原样返回) */
export function paintFg(
  pair: ColorPair,
  text: string,
  enabled: boolean,
  trueColor: boolean,
  bold = false,
): string {
  if (!enabled || text === '') return text;
  const weight = bold ? '1;' : '';
  return trueColor
    ? `${ESC}[${weight}38;2;${pair[0]}m${text}${ESC}[0m`
    : `${ESC}[${weight}38;5;${pair[1]}m${text}${ESC}[0m`;
}

/** 施加 24-bit TrueColor 或 256 色降级前景+背景色 (`enabled=false` 或空串时原样返回) */
export function paintFgOnBg(
  fgPair: ColorPair,
  bgPair: ColorPair,
  text: string,
  enabled: boolean,
  trueColor: boolean,
  bold = false,
): string {
  if (!enabled || text === '') return text;
  const weight = bold ? '1;' : '';
  return trueColor
    ? `${ESC}[${weight}38;2;${fgPair[0]};48;2;${bgPair[0]}m${text}${ESC}[0m`
    : `${ESC}[${weight}38;5;${fgPair[1]};48;5;${bgPair[1]}m${text}${ESC}[0m`;
}

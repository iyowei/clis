/**
 * TTY Braille 点阵旋转帧、流光文本渲染与耗时格式化纯核 (100% 纯函数, 零宿主 I/O)。
 */
import { paintSgr } from '@iyowei/tty-color';
import { displayWidth, truncateDisplay } from '@iyowei/tty-width';

/** 顺滑 Braille 点阵旋转帧序列 */
export const BRAILLE_SPINNER_FRAMES: readonly string[] = [
  '⠋',
  '⠙',
  '⠹',
  '⠸',
  '⠼',
  '⠴',
  '⠦',
  '⠧',
  '⠇',
  '⠏',
];

/** 默认旋转帧刷新间隔 (毫秒) */
export const DEFAULT_SPINNER_INTERVAL_MS = 80;

const ESC = String.fromCharCode(0x1b);

/** 单行回车擦除控制序列 */
export const CLEAR_LINE_SEQ = `\r${ESC}[2K`;

/** 跑马灯流光渐进调色配置 (仅使用标准 ANSI SGR, 零 24-bit RGB 硬编码) */
export interface ShimmerSgrPalette {
  /** 静默背景字符 SGR (默认 `'2'` 压暗灰) */
  base: string;
  /** 光斑过渡边缘 SGR (默认 `'34'` 柔和蓝) */
  shoulder: string;
  /** 光斑高光核心 SGR (默认 `'1;94'` 亮蓝加粗) */
  peak: string;
}

/** 默认标准 SGR 流光色盘 */
export const DEFAULT_SHIMMER_PALETTE: ShimmerSgrPalette = {
  base: '2',
  shoulder: '34',
  peak: '1;94',
};

/** 单行进度帧渲染参数 */
export interface SpinnerLineInput {
  frameIndex: number;
  action: string;
  detail?: string;
  maxCols: number;
  color: boolean;
  frames?: readonly string[];
  palette?: ShimmerSgrPalette;
}

/** 根据步进序号取对应旋转帧字符 (支持负步进归一) */
export function spinnerFrameAt(
  step: number,
  frames: readonly string[] = BRAILLE_SPINNER_FRAMES,
): string {
  if (frames.length === 0) return '';
  const idx =
    ((Math.trunc(step) % frames.length) + frames.length) % frames.length;
  return frames[idx]!;
}

/** 格式化已用耗时 (`>= 100ms` 显示一位小数秒; 更短或非法返回空串防闪烁) */
export function formatElapsedMs(elapsedMs: number | undefined): string {
  if (
    elapsedMs === undefined ||
    !Number.isFinite(elapsedMs) ||
    elapsedMs < 100
  ) {
    return '';
  }
  return `${(elapsedMs / 1000).toFixed(1)}s`;
}

/**
 * 跑马灯流光渲染 (零 24-bit RGB 硬编码, `enabled=false` 时原样返回零 ANSI 文本):
 * 按终端显示列宽推进光斑中心使中英文保持视觉等速平滑扫过, 合并连续同色片段减少控制符开销。
 */
export function renderShimmerText(
  text: string,
  step: number,
  enabled: boolean,
  palette: ShimmerSgrPalette = DEFAULT_SHIMMER_PALETTE,
): string {
  if (!enabled || text === '') return text;
  const chars = Array.from(text);
  const widths = chars.map((ch) => Math.max(1, displayWidth(ch)));
  const starts: number[] = [];
  let totalWidth = 0;
  for (const w of widths) {
    starts.push(totalWidth);
    totalWidth += w;
  }

  const pauseCols = 6;
  const cycle = Math.max(1, totalWidth + pauseCols);
  const pos = ((Math.trunc(step) % cycle) + cycle) % cycle;
  const centerCol = pos - 1;

  const pickSgr = (colCenter: number): string => {
    const dist = Math.abs(colCenter - centerCol);
    if (dist <= 1.1) return palette.peak;
    if (dist <= 2.6) return palette.shoulder;
    return palette.base;
  };

  const parts: string[] = [];
  let runSgr = '';
  let runText = '';
  for (let i = 0; i < chars.length; i += 1) {
    const ch = chars[i]!;
    const colCenter = starts[i]! + widths[i]! / 2;
    const sgr = pickSgr(colCenter);
    if (sgr === runSgr) {
      runText += ch;
    } else {
      if (runText !== '') parts.push(paintSgr(runText, runSgr, true));
      runSgr = sgr;
      runText = ch;
    }
  }
  if (runText !== '') parts.push(paintSgr(runText, runSgr, true));
  return parts.join('');
}

/** 按终端列宽安全裁剪并拼装带旋转帧、流光动作与压暗细节的单行进度内容 */
export function formatSpinnerLine(input: SpinnerLineInput): string {
  const frame = spinnerFrameAt(input.frameIndex, input.frames);
  const bodyPlain =
    input.detail !== undefined && input.detail !== ''
      ? `${input.action} · ${input.detail}`
      : input.action;
  const maxCols = Math.max(12, Math.floor(input.maxCols));
  const fitted = truncateDisplay(bodyPlain, maxCols - 4);
  const splitIdx = fitted.indexOf(' · ');
  const actionPart = splitIdx === -1 ? fitted : fitted.slice(0, splitIdx);
  const detailPart = splitIdx === -1 ? '' : fitted.slice(splitIdx);
  const styledAction = renderShimmerText(
    actionPart,
    input.frameIndex,
    input.color,
    input.palette,
  );
  const styledBody =
    detailPart === ''
      ? styledAction
      : `${styledAction}${paintSgr(detailPart, '2', input.color)}`;
  const styledFrame = paintSgr(frame, '36', input.color);
  return `  ${styledFrame} ${styledBody}`;
}

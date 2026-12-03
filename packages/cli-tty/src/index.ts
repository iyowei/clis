/**
 * `@iyowei/cli-tty` 公共入口: 终端显示列宽、色彩能力探测与 SGR 样式、Braille 进度旋转器统一原语。
 */
export {
  type ColorChannels,
  type ColorEnv,
  type ColorPair,
  type TtyFlags,
  isColorAllowedByEnv,
  isLightBackgroundEnv,
  isTrueColorEnv,
  paintFg,
  paintFgOnBg,
  paintSgr,
  resolveColorChannels,
} from './color-core.ts';
export {
  detectColorChannels,
  detectLightTerminal,
  supportsStreamColor,
  supportsTrueColor,
} from './color-detect.ts';
export {
  type ConfirmPromptResult,
  type ReadlineSession,
  type ReadlineSessionOptions,
  createReadlineSession,
  parseConfirmAnswer,
  promptConfirmOnce,
} from './readline-session.ts';
export {
  type SpinnerTimerHandle,
  type TtySpinner,
  type TtySpinnerFrameText,
  type TtySpinnerOptions,
  createTtySpinner,
} from './spinner-controller.ts';
export {
  BRAILLE_SPINNER_FRAMES,
  CLEAR_LINE_SEQ,
  DEFAULT_SHIMMER_PALETTE,
  DEFAULT_SPINNER_INTERVAL_MS,
  type ShimmerSgrPalette,
  type SpinnerLineInput,
  formatElapsedMs,
  formatSpinnerLine,
  renderShimmerText,
  spinnerFrameAt,
} from './spinner-core.ts';
export {
  charWidth,
  countPhysicalLines,
  displayWidth,
  isFullWidthCodePoint,
  isZeroWidthCodePoint,
  padEndDisplay,
  padStartDisplay,
  stripAnsi,
  truncateDisplay,
  wrapDisplay,
  wrapMultiline,
} from './width.ts';

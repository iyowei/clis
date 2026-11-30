/**
 * `@iyowei/tty-spinner` 公共入口: Braille 点阵旋转进度控制器、流光文本渲染器与耗时格式化原语。
 */
export {
  type SpinnerTimerHandle,
  type TtySpinner,
  type TtySpinnerFrameText,
  type TtySpinnerOptions,
  createTtySpinner,
} from './controller.ts';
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
} from './core.ts';

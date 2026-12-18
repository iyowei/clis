/**
 * `@iyowei/reel` — 高清终端演示视频与 GIF 渲染器可编程 API。
 */
export {
  encodeRgbPng,
  renderBackdropPng,
  samplePngTopLeftRgb,
} from './backdrop-png.ts';
export {
  defaultExecAbsolute,
  diagnoseReel,
  resolveExecutableOnPath,
} from './env-tools.ts';
export { isReelError, ReelError } from './errors.ts';
export {
  BUILTIN_THEMES,
  computeLayout,
  DEFAULT_BACKDROP,
  DEFAULT_CRF,
  DEFAULT_FONT_FAMILY,
  DEFAULT_FPS,
  DEFAULT_THEME,
  detectOutputFormat,
  findBuiltinTheme,
  parseHexColor,
  parseResolution,
  RESOLUTION_PRESETS,
  validateCrf,
  validateFps,
} from './layout.ts';
export { buildFfmpegEncodeArgs } from './ffmpeg.ts';
export { planReel } from './plan.ts';
export { renderReel } from './render.ts';
export {
  buildCommandsBodyLines,
  buildVhsFramesTape,
  parseTapeContent,
  quoteTapeString,
  validateTapeDuration,
} from './tape.ts';
export type * from './types.ts';

/**
 * `@iyowei/tty-color` 公共入口: 终端色彩能力探测、TTY/NO_COLOR 降级与 ANSI SGR 样式原语。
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
} from './core.ts';
export {
  detectColorChannels,
  detectLightTerminal,
  supportsStreamColor,
  supportsTrueColor,
} from './detect.ts';

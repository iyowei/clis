/**
 * 宿主进程环境与 TTY 流探测薄适配层 (委派纯核 `color-core.ts` 执行全部判定逻辑)。
 */
import {
  type ColorChannels,
  type ColorEnv,
  type TtyFlags,
  isColorAllowedByEnv,
  isLightBackgroundEnv,
  isTrueColorEnv,
  resolveColorChannels,
} from './color-core.ts';

/** 探测当前进程 stdout / stderr 各自是否允许着色 (可注入 env / tty 覆盖以供无副作用单测) */
export function detectColorChannels(
  env: ColorEnv = process.env,
  tty?: TtyFlags,
): ColorChannels {
  return resolveColorChannels(env, {
    stdout: tty?.stdout ?? process.stdout.isTTY === true,
    stderr: tty?.stderr ?? process.stderr.isTTY === true,
  });
}

/** 判定指定可写流是否允许着色 (尊重 NO_COLOR / TERM=dumb / stream.isTTY) */
export function supportsStreamColor(
  stream: { isTTY?: boolean },
  env: ColorEnv = process.env,
): boolean {
  return stream.isTTY === true && isColorAllowedByEnv(env);
}

/** 判定当前终端是否支持 24-bit TrueColor */
export function supportsTrueColor(env: ColorEnv = process.env): boolean {
  return isTrueColorEnv(env);
}

/** 探测当前终端是否为浅色背景 */
export function detectLightTerminal(options?: {
  env?: ColorEnv;
  explicitTheme?: string;
}): boolean {
  return isLightBackgroundEnv(
    options?.env ?? process.env,
    options?.explicitTheme,
  );
}

/**
 * 自更新 TTY 实时进度指示器 (薄适配层, 底层委托 `@iyowei/tty-spinner`):
 * 接管「检查远端版本」与「静默执行包管理器升级」两段等待期, 结束后彻底擦除不留残影。
 */
import { type SpinnerTimerHandle, createTtySpinner } from '@iyowei/tty-spinner';

export type { SpinnerTimerHandle };

export interface UpdateSpinnerOptions {
  /** 是否启用动态进度 (调用方按 stderr.isTTY && TERM !== 'dumb' 判定; false 时恒零输出) */
  enabled: boolean;
  /** 是否允许着色 (尊重 NO_COLOR / stderr.isTTY; false 时输出无色旋转进度) */
  color: boolean;
  /** 写入通道 (默认 process.stderr.write, 供单测注入) */
  write?: (chunk: string) => void;
  /** 终端列宽读取器 (默认 process.stderr.columns || 80, 防超宽软折行残影) */
  columns?: () => number;
  /** 时钟源 (默认 Date.now, 供单测确定性断言) */
  now?: () => number;
  /** 定时器源 (默认全局 setInterval / clearInterval, 供单测注入) */
  setTimer?: (fn: () => void, ms: number) => SpinnerTimerHandle;
  clearTimer?: (handle: SpinnerTimerHandle) => void;
}

export interface UpdateSpinner {
  /** 启动并立即同步渲染第 0 帧 (消除回车后的空白等待感) */
  start(action: string, detail?: string): void;
  /** 在不重置帧序的前提下切换阶段文案 */
  update(action: string, detail?: string): void;
  /** 彻底停止并擦除进度行 (幂等, 结束后零残影) */
  stop(): void;
}

/** 创建自更新 TTY 旋转进度指示器 (enabled=false 时全部方法为无副作用空操作) */
export function createUpdateSpinner(
  options: UpdateSpinnerOptions,
): UpdateSpinner {
  const spinner = createTtySpinner(options);
  return {
    start(action: string, detail = '') {
      spinner.start(action, detail);
    },
    update(action: string, detail = '') {
      spinner.setText(action, detail);
    },
    stop() {
      spinner.stop();
    },
  };
}

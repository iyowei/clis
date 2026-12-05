/**
 * TTY 单行旋转进度控制器: 全宿主副作用 (`write` / `columns` / `now` / 定时器) 可注入,
 * `enabled=false` 时恒零字节输出, 支持暂停插队 (`suspend`/`resume`) 与幂等清行 (`stop`)。
 */
import {
  BRAILLE_SPINNER_FRAMES,
  CLEAR_LINE_SEQ,
  DEFAULT_SPINNER_INTERVAL_MS,
  type ShimmerSgrPalette,
  formatElapsedMs,
  formatSpinnerLine,
} from './spinner-core.ts';

/** 定时器句柄抽象 (支持可选 `unref()` 防阻塞进程退出) */
export interface SpinnerTimerHandle {
  unref?: () => void;
}

/** 动态文案回调返回结构 */
export interface TtySpinnerFrameText {
  action: string;
  detail?: string;
}

/** TTY 进度旋转器构造配置 */
export interface TtySpinnerOptions {
  /** 是否启用动态进度 (`false` 时全部方法为无副作用空操作, 恒零字节输出) */
  enabled: boolean;
  /** 是否允许着色 (`false` 时仅输出清行控制符与纯文本旋转帧, 零 SGR 色码) */
  color: boolean;
  /** 帧刷新间隔毫秒数 (默认 `80`) */
  intervalMs?: number;
  /** 自定义旋转帧字符序列 (默认 Braille 点阵) */
  frames?: readonly string[];
  /** 自定义流光色盘 (默认标准 SGR 蓝灰渐进) */
  palette?: ShimmerSgrPalette;
  /** 写入通道 (默认 `process.stderr.write`, 供单测注入) */
  write?: (chunk: string) => void;
  /** 终端列宽读取器 (默认 `process.stderr.columns || 80`, 防软折行留残影) */
  columns?: () => number;
  /** 时钟源 (默认 `Date.now`, 供单测确定性断言) */
  now?: () => number;
  /** 定时器源 (默认全局 `setInterval` / `clearInterval`, 供单测注入) */
  setTimer?: (fn: () => void, ms: number) => SpinnerTimerHandle;
  clearTimer?: (handle: SpinnerTimerHandle) => void;
  /** 可选动态文案源; 省略时使用 `start`/`setText` 传入文本并自动追加已用耗时 */
  resolveText?: (elapsedMs: number) => TtySpinnerFrameText;
}

/** TTY 进度旋转器控制句柄 */
export interface TtySpinner {
  /** 启动并立即同步渲染第 0 帧; 已激活且传入新 `action` 时重置计时并刷新 */
  start(action?: string, detail?: string): void;
  /** 在不重置帧序的前提下更新静态阶段文案 */
  setText(action: string, detail?: string): void;
  /** 立即按当前状态重绘一帧 (常配合 `resolveText` 使用) */
  refresh(): void;
  /** 告警插队前暂停帧刷新定时器并擦除当前进度行 (保留总耗时计时) */
  suspend(): void;
  /** 插队输出完毕后恢复进度行渲染与定时器 */
  resume(): void;
  /** 彻底停止并擦除进度行 (幂等, 结束后零残影) */
  stop(): void;
}

/** 创建 TTY 旋转进度控制器 (`enabled=false` 时全部方法为无副作用空操作) */
export function createTtySpinner(options: TtySpinnerOptions): TtySpinner {
  if (!options.enabled) {
    return {
      start() {},
      setText() {},
      refresh() {},
      suspend() {},
      resume() {},
      stop() {},
    };
  }

  const write =
    options.write ?? ((chunk: string) => process.stderr.write(chunk));
  const columns = options.columns ?? (() => process.stderr.columns || 80);
  const now = options.now ?? (() => Date.now());
  const setTimer =
    options.setTimer ??
    ((fn: () => void, ms: number): SpinnerTimerHandle => setInterval(fn, ms));
  const clearTimer =
    options.clearTimer ??
    ((handle: SpinnerTimerHandle) => {
      clearInterval(handle as ReturnType<typeof setInterval>);
    });
  const intervalMs = options.intervalMs ?? DEFAULT_SPINNER_INTERVAL_MS;
  const frames = options.frames ?? BRAILLE_SPINNER_FRAMES;
  const palette = options.palette;
  const resolveText = options.resolveText;

  let active = false;
  let suspended = false;
  let visible = false;
  let frameIndex = 0;
  let startedAt = 0;
  let currentAction = '';
  let currentDetail = '';
  let timer: SpinnerTimerHandle | undefined;

  const renderFrame = (): void => {
    if (!active || suspended) return;
    const elapsedMs = now() - startedAt;
    let action: string;
    let detail: string | undefined;
    if (resolveText !== undefined) {
      const next = resolveText(elapsedMs);
      action = next.action;
      detail = next.detail;
    } else {
      const elapsed = formatElapsedMs(elapsedMs);
      const parts: string[] = [];
      if (currentDetail !== '') parts.push(currentDetail);
      if (elapsed !== '') parts.push(elapsed);
      action = currentAction;
      detail = parts.length === 0 ? undefined : parts.join(' · ');
    }
    const maxCols = Math.max(12, columns() - 1);
    const line = formatSpinnerLine({
      frameIndex,
      action,
      detail,
      maxCols,
      color: options.color,
      frames,
      palette,
    });
    write(`${CLEAR_LINE_SEQ}${line}`);
    visible = true;
  };

  const clearIfVisible = (): void => {
    if (!visible) return;
    write(CLEAR_LINE_SEQ);
    visible = false;
  };

  const startTimer = (): void => {
    if (timer !== undefined) return;
    timer = setTimer(() => {
      frameIndex += 1;
      renderFrame();
    }, intervalMs);
    timer.unref?.();
  };

  const stopTimer = (): void => {
    if (timer === undefined) return;
    clearTimer(timer);
    timer = undefined;
  };

  return {
    start(action?: string, detail = '') {
      if (action !== undefined) {
        currentAction = action;
        currentDetail = detail;
        startedAt = now();
        if (!active) {
          active = true;
          suspended = false;
          frameIndex = 0;
          renderFrame();
          startTimer();
        } else {
          const wasSuspended = suspended;
          suspended = false;
          renderFrame();
          if (wasSuspended) startTimer();
        }
        return;
      }
      if (active) {
        if (suspended) {
          suspended = false;
          renderFrame();
          startTimer();
        }
        return;
      }
      active = true;
      suspended = false;
      startedAt = now();
      frameIndex = 0;
      renderFrame();
      startTimer();
    },
    setText(action: string, detail = '') {
      if (!active) return;
      currentAction = action;
      currentDetail = detail;
      renderFrame();
    },
    refresh() {
      if (!active) return;
      renderFrame();
    },
    suspend() {
      if (!active || suspended) return;
      suspended = true;
      stopTimer();
      clearIfVisible();
    },
    resume() {
      if (!active || !suspended) return;
      suspended = false;
      renderFrame();
      startTimer();
    },
    stop() {
      if (!active) return;
      active = false;
      suspended = false;
      stopTimer();
      clearIfVisible();
    },
  };
}

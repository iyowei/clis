/**
 * TTY 实时进度指示器 (走 stderr): 上游由 `cli.ts` 挂载到 `@iyowei/sweep` 的 `onProgress` 回调,
 * 底层帧循环、流光文本、列宽截断与擦行生命周期统一委托 `@iyowei/cli-tty`。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  type SpinnerTimerHandle,
  createTtySpinner,
  formatElapsedMs,
} from '@iyowei/cli-tty';
import {
  type SweepPhase,
  type SweepProgressEvent,
  formatBytes,
} from '@iyowei/sweep';

export type TimerHandle = SpinnerTimerHandle;

export interface SweepProgressOptions {
  /** 是否启用动态进度 (调用方按 stderr.isTTY && TERM !== 'dumb' 判定; false 时恒零输出) */
  enabled: boolean;
  /** 是否允许着色 (按 NO_COLOR / stderr.isTTY 判定; false 时输出无色旋转进度) */
  color: boolean;
  /** 本次扫描根数量 (初始首帧立即展示) */
  rootCount: number;
  /** 界面语言 (缺省 `'zh'`) */
  locale?: Locale;
  /** 写入通道 (默认 process.stderr.write, 供单测注入) */
  write?: (chunk: string) => void;
  /** 读取终端列宽 (默认 process.stderr.columns || 80, 防软折行留残影) */
  columns?: () => number;
  /** 时钟源 (默认 Date.now, 供单测确定性断言) */
  now?: () => number;
  /** 定时器源 (默认全局 setInterval / clearInterval, 供单测注入) */
  setTimer?: (fn: () => void, ms: number) => TimerHandle;
  clearTimer?: (handle: TimerHandle) => void;
}

export interface SweepProgress {
  /** 启动指示器并立即同步渲染第 0 帧 (消除回车后的空白等待感) */
  start(): void;
  /** 消费编排器进度事件并刷新状态文本 */
  update(event: SweepProgressEvent): void;
  /** 告警等输出插队前暂停帧刷新定时器并擦除当前进度行 (总耗时计时不中断) */
  suspend(): void;
  /** 告警输出完毕后恢复当前进度行渲染 */
  resume(): void;
  /** 彻底停止并擦除进度行 (幂等, 结束后零残影) */
  stop(): void;
}

interface ProgressState {
  phase: SweepPhase;
  hits: number;
  measured: number;
  measuredBytes: number;
  skipped: number;
  removed: number;
  failed: number;
}

/** 按当前阶段与实时计数构造 (动作词, 辅助细节) */
function describeState(
  state: ProgressState,
  rootCount: number,
  elapsedMs: number,
  locale: Locale,
): { action: string; detail: string } {
  const elapsed = formatElapsedMs(elapsedMs);
  const parts: string[] = [];
  let action = t(locale, '扫描中', 'Scanning');

  switch (state.phase) {
    case 'scan':
      action = t(locale, '扫描中', 'Scanning');
      parts.push(
        state.hits > 0
          ? t(locale, `已发现 ${state.hits} 处`, `${state.hits} found`)
          : t(
              locale,
              `${rootCount} 个根`,
              `${rootCount} ${rootCount === 1 ? 'root' : 'roots'}`,
            ),
      );
      break;
    case 'measure':
      action = t(locale, '统计体积', 'Sizing');
      if (state.measured > 0) {
        const denom = Math.max(state.hits, state.measured);
        parts.push(
          t(
            locale,
            `${state.measured}/${denom} 处`,
            `${state.measured}/${denom}`,
          ),
        );
        if (state.measuredBytes > 0) {
          parts.push(formatBytes(state.measuredBytes));
        }
      } else {
        parts.push(t(locale, `共 ${state.hits} 处`, `${state.hits} total`));
      }
      break;
    case 'classify':
    case 'device':
    case 'plan':
      action = t(locale, '整理清单', 'Planning');
      parts.push(t(locale, `${state.hits} 处`, `${state.hits} targets`));
      break;
    case 'validate': {
      action = t(locale, '安全复核', 'Verifying');
      const count = Math.max(0, state.hits - state.skipped);
      parts.push(t(locale, `${count} 处`, `${count} targets`));
      break;
    }
    case 'remove': {
      action = t(locale, '正在清理', 'Cleaning');
      const total = Math.max(
        state.hits - state.skipped,
        state.removed + state.failed,
      );
      parts.push(
        t(
          locale,
          `${state.removed + state.failed}/${total} 处`,
          `${state.removed + state.failed}/${total}`,
        ),
      );
      if (state.failed > 0) {
        parts.push(t(locale, `失败 ${state.failed}`, `${state.failed} failed`));
      }
      break;
    }
  }

  if (elapsed !== '') parts.push(elapsed);
  return { action, detail: parts.join(' · ') };
}

/**
 * 创建 TTY 实时进度指示器 (`enabled=false` 时全部方法返回无副作用空操作):
 * 维护阶段与实时计数 (`hits` / `measured` / `measuredBytes` / `skipped` / `removed` / `failed`),
 * 经 `@iyowei/cli-tty` 驱动 80ms 旋转帧与告警插队擦行。
 */
export function createSweepProgress(
  options: SweepProgressOptions,
): SweepProgress {
  if (!options.enabled) {
    return {
      start() {},
      update() {},
      suspend() {},
      resume() {},
      stop() {},
    };
  }

  const state: ProgressState = {
    phase: 'scan',
    hits: 0,
    measured: 0,
    measuredBytes: 0,
    skipped: 0,
    removed: 0,
    failed: 0,
  };

  const spinner = createTtySpinner({
    enabled: options.enabled,
    color: options.color,
    write: options.write,
    columns: options.columns,
    now: options.now,
    setTimer: options.setTimer,
    clearTimer: options.clearTimer,
    resolveText: (elapsedMs) =>
      describeState(
        state,
        options.rootCount,
        elapsedMs,
        options.locale ?? 'zh',
      ),
  });

  let active = false;

  return {
    start() {
      if (active) return;
      active = true;
      spinner.start();
    },
    update(event: SweepProgressEvent) {
      if (!active) return;
      switch (event.kind) {
        case 'phase':
          if (event.status === 'start') state.phase = event.phase;
          break;
        case 'hit':
          state.hits += 1;
          break;
        case 'measured':
          state.measured += 1;
          state.measuredBytes += event.bytes;
          break;
        case 'unmeasured':
          state.measured += 1;
          break;
        case 'skipped':
          state.skipped += 1;
          break;
        case 'removed':
          state.removed += 1;
          break;
        case 'failed':
          state.failed += 1;
          break;
        case 'plan-done':
        case 'done':
        case 'aborted':
        case 'warning':
          return;
      }
      spinner.refresh();
    },
    suspend() {
      spinner.suspend();
    },
    resume() {
      spinner.resume();
    },
    stop() {
      if (!active) return;
      active = false;
      spinner.stop();
    },
  };
}

const DUPLICATE_SIGINT_DEBOUNCE_MS = 400;

/** 收到 SIGINT 进入收尾阶段时短暂吸收迟到的重复转发信号, 避免进程在打印取消 JSON 或落盘退出码前被默认 SIGINT 强杀 */
function armSigintTeardownShield(ms = 500): void {
  const shield = (): void => {};
  process.on('SIGINT', shield);
  const timer = setTimeout(() => {
    process.off('SIGINT', shield);
  }, ms);
  timer.unref?.();
}

/** 挂接 SIGINT 中断信号并在收尾时幂等停止进度条; 400ms 防抖避免 TTY 进程组+启动器双发误判, 再次按 Ctrl+C 立即以 130 退出。 */
export async function runWithInterrupt<T>(
  progress: SweepProgress,
  onInterrupted: () => void,
  execute: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const controller = new AbortController();
  let sigintCount = 0;
  let firstSigintAt = 0;
  const onSigint = (): void => {
    const now = Date.now();
    if (
      sigintCount >= 1 &&
      now - firstSigintAt < DUPLICATE_SIGINT_DEBOUNCE_MS
    ) {
      return;
    }
    if (sigintCount === 0) firstSigintAt = now;
    sigintCount += 1;
    onInterrupted();
    progress.stop();
    if (sigintCount >= 2) {
      if (process.stderr.isTTY === true) process.stderr.write('\n');
      process.exit(130);
    }
    controller.abort();
  };
  process.on('SIGINT', onSigint);
  try {
    return await execute(controller.signal);
  } finally {
    process.off('SIGINT', onSigint);
    if (sigintCount > 0) armSigintTeardownShield();
    progress.stop();
  }
}

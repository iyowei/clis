/**
 * `@iyowei/fan-cli` `status -w/--watch` 实时轮询控制器:
 * - 交互 TTY 默认启用原地重绘完整状态面板 (隐藏光标、支持动态列宽软折行与终端缩放, `SIGINT` 定格洁净末帧并恢复光标;
 *   异常退出或非 win32 `SIGTERM`/`SIGHUP`/进程退出前尽力恢复光标且不掩盖原信号/原异常);
 * - 非 TTY 或 `TERM=dumb` 自动降级为单行流式采样 (`renderWatchLine`), 零 ANSI 转义;
 * - `--json` 保持逐行 NDJSON 输出; 全部三种模式均优雅响应 `SIGINT` / `SIGPIPE` / 管道关闭并返回退出码 0。
 */
import type { Locale } from '@iyowei/cli-i18n';
import { countPhysicalLines } from '@iyowei/cli-tty';
import {
  type FanController,
  type FanStatusReport,
  isFanError,
} from '@iyowei/fan';

import { renderReport, renderWatchLine, renderWatchPanel } from './render.ts';

export interface LiveStdoutIo {
  hasCustomStdout: boolean;
  isInteractiveStdout: boolean;
  writeRaw: (chunk: string) => void;
  getColumns: (() => number | undefined) | undefined;
}

/** 解析 stdout 交互 TTY 状态、裸写通道与终端列宽 (供 `status -w` 与 `liveSettle` 共用) */
export function resolveLiveStdoutIo(input: {
  out?: (line: string) => void;
  rawWrite?: (chunk: string) => void;
  env: Record<string, string | undefined>;
}): LiveStdoutIo {
  const hasCustomStdout =
    input.out !== undefined || input.rawWrite !== undefined;
  const isTty = !hasCustomStdout && process.stdout.isTTY === true;
  const isInteractiveStdout =
    isTty && (input.env.TERM ?? '').toLowerCase() !== 'dumb';
  let writeRaw: (chunk: string) => void;
  if (input.rawWrite !== undefined) {
    writeRaw = input.rawWrite;
  } else if (input.out !== undefined) {
    const outFn = input.out;
    writeRaw = (chunk: string) =>
      outFn(chunk.endsWith('\n') ? chunk.slice(0, -1) : chunk);
  } else {
    writeRaw = (chunk: string) => {
      process.stdout.write(chunk);
    };
  }
  return {
    hasCustomStdout,
    isInteractiveStdout,
    writeRaw,
    getColumns: isInteractiveStdout ? () => process.stdout.columns : undefined,
  };
}

export function visualLineCount(frame: string, columns?: number): number {
  const lines = frame.split('\n');
  if (columns === undefined || !Number.isFinite(columns) || columns <= 0) {
    return lines.length;
  }
  return countPhysicalLines(lines, columns);
}

export function isInterruptedPoll(
  error: unknown,
  interrupted: boolean,
): boolean {
  if (interrupted) return true;
  return (
    isFanError(error) &&
    error.code === 'SMC_COMMAND_FAILED' &&
    /SIGINT|KeyboardInterrupt|退出码 130|exit code 130/i.test(
      `${error.message} ${error.details?.detail ?? ''}`,
    )
  );
}

let sigintShieldActive = false;
let sigintShieldTimer: ReturnType<typeof setTimeout> | undefined;
const sigintShieldHandler = (): void => {};

/** 单例收尾防抖护盾: 避免短时间多次 SIGINT 退出在 `process` 上累积重复监听 */
export function armSigintTeardownShield(ms = 500): void {
  if (!sigintShieldActive) {
    sigintShieldActive = true;
    process.on('SIGINT', sigintShieldHandler);
  }
  if (sigintShieldTimer !== undefined) {
    clearTimeout(sigintShieldTimer);
  }
  sigintShieldTimer = setTimeout(() => {
    sigintShieldTimer = undefined;
    if (sigintShieldActive) {
      sigintShieldActive = false;
      process.off('SIGINT', sigintShieldHandler);
    }
  }, ms);
  sigintShieldTimer.unref?.();
}

const PIPE_CLOSED_CODES: ReadonlySet<unknown> = new Set([
  'EPIPE',
  'ECONNRESET',
  'ERR_STREAM_DESTROYED',
  'ERR_STREAM_WRITE_AFTER_END',
]);

export function isPipeClosedError(error: unknown): boolean {
  return (
    typeof error === 'object' &&
    error !== null &&
    PIPE_CLOSED_CODES.has((error as { code?: unknown }).code)
  );
}

function formatTime(showTenths: boolean): string {
  const now = new Date();
  const hh = String(now.getHours()).padStart(2, '0');
  const mm = String(now.getMinutes()).padStart(2, '0');
  const ss = String(now.getSeconds()).padStart(2, '0');
  if (!showTenths) return `${hh}:${mm}:${ss}`;
  const tenths = Math.floor(now.getMilliseconds() / 100);
  return `${hh}:${mm}:${ss}.${String(tenths)}`;
}

interface InPlaceRenderer {
  writeTick: (
    report: FanStatusReport,
    timestamp: string,
    stopped: boolean,
  ) => boolean;
  finalize: () => void;
  restoreCursor: () => void;
}

function createInPlaceRenderer(opts: {
  intervalSec: number;
  color: boolean;
  locale: Locale;
  getColumns?: () => number | undefined;
  isPipeClosed: () => boolean;
  safeRawWrite: (chunk: string) => boolean;
}): InPlaceRenderer {
  let cursorHidden = false;
  let lastFrame: string | undefined;
  let lastReport: FanStatusReport | undefined;

  const restoreCursor = () => {
    if (!cursorHidden) return;
    cursorHidden = false;
    if (opts.isPipeClosed()) return;
    try {
      opts.safeRawWrite('\u001B[?25h');
    } catch {
      // 清理/信号阶段忽略 EIO/EBADF/流已销毁等二次错误, 防掩盖原异常或阻断信号退场
    }
  };

  const writeTick = (
    report: FanStatusReport,
    timestamp: string,
    stopped: boolean,
  ): boolean => {
    if (stopped) {
      lastReport = report;
      if (lastFrame === undefined) {
        return opts.safeRawWrite(
          `${renderReport(report, { color: opts.color, json: false, locale: opts.locale })}\n`,
        );
      }
      return true;
    }
    const nextFrame = renderWatchPanel(report, {
      timestamp,
      intervalSec: opts.intervalSec,
      color: opts.color,
      locale: opts.locale,
    });
    let ok: boolean;
    if (lastFrame === undefined) {
      cursorHidden = true;
      ok = opts.safeRawWrite(`\u001B[?25l${nextFrame}\n`);
    } else {
      const prevLines = Math.max(
        1,
        visualLineCount(lastFrame, opts.getColumns?.()),
      );
      ok = opts.safeRawWrite(
        `\u001B[${String(prevLines)}A\r\u001B[0J${nextFrame}\n`,
      );
    }
    if (ok) {
      lastFrame = nextFrame;
      lastReport = report;
    }
    return ok;
  };

  const finalize = () => {
    if (
      lastFrame === undefined ||
      lastReport === undefined ||
      opts.isPipeClosed()
    ) {
      return;
    }
    const prevLines = Math.max(
      1,
      visualLineCount(lastFrame, opts.getColumns?.()),
    );
    const finalFrame = renderReport(lastReport, {
      color: opts.color,
      json: false,
      locale: opts.locale,
    });
    const cursorRestore = cursorHidden ? '\u001B[?25h' : '';
    cursorHidden = false;
    opts.safeRawWrite(
      `\u001B[${String(prevLines)}A\r\u001B[0J${finalFrame}\n${cursorRestore}`,
    );
  };

  return { writeTick, finalize, restoreCursor };
}

function computeNextTick(
  prevNextTickAt: number | undefined,
  now: number,
  intervalMs: number,
): { nextTickAt: number; waitMs: number } {
  let nextTickAt =
    prevNextTickAt === undefined
      ? now + intervalMs
      : prevNextTickAt + intervalMs;
  if (nextTickAt <= now) {
    nextTickAt = now - nextTickAt >= intervalMs ? now + intervalMs : now + 10;
  } else if (nextTickAt - now > intervalMs) {
    nextTickAt = now + intervalMs;
  }
  return { nextTickAt, waitMs: Math.max(10, Math.round(nextTickAt - now)) };
}

export interface RunWatchLoopOptions {
  controller: FanController;
  fanIndex: number | undefined;
  intervalSec: number;
  color: boolean;
  json?: boolean;
  locale: Locale;
  out: (line: string) => void;
  /** 交互 TTY 原地重绘状态面板模式 (仅非 JSON 启用; 默认 false 保持单行流式兼容) */
  inPlace?: boolean;
  /** 原地重绘裸写入通道 (默认回退至 `out`, 真实 CLI 传入 `process.stdout.write`) */
  writeRaw?: (chunk: string) => void;
  /** 动态读取当前终端列宽 (精准计算软折行回退行数, 兼容中途缩放终端) */
  getColumns?: () => number | undefined;
  /** 仅真实 CLI 标准输出流启用 `SIGPIPE`/`EPIPE`/关流及 POSIX `SIGTERM`/`SIGHUP` 光标兜底监听 */
  watchStdoutPipe?: boolean;
}

export async function runWatchLoop(
  options: RunWatchLoopOptions,
): Promise<number> {
  const {
    controller,
    fanIndex,
    intervalSec,
    color,
    json,
    locale,
    out,
    inPlace = false,
    writeRaw,
    getColumns,
    watchStdoutPipe = true,
  } = options;
  const intervalMs = Math.max(100, Math.round(intervalSec * 1000));
  const effectiveIntervalSec = intervalMs / 1000;
  const showTenths = intervalMs < 1000;
  const useInPlace = json !== true && inPlace;
  const rawOut =
    writeRaw ??
    ((chunk: string) => out(chunk.endsWith('\n') ? chunk.slice(0, -1) : chunk));

  let stopped = false;
  let brokenPipe = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let wake: (() => void) | undefined;
  let stoppedBySigint = false;
  let nextTickAt: number | undefined;

  const isStdoutClosed = () =>
    watchStdoutPipe &&
    (process.stdout.destroyed || process.stdout.writableEnded);
  const isPipeClosed = () => brokenPipe || isStdoutClosed();
  const stopLoop = () => {
    stopped = true;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    const resolve = wake;
    wake = undefined;
    resolve?.();
  };
  const onSigint = () => {
    stoppedBySigint = true;
    stopLoop();
  };
  const onPipeBroken = () => {
    brokenPipe = true;
    stopLoop();
  };
  const onStdoutError = (error: unknown) => {
    if (isPipeClosedError(error)) {
      onPipeBroken();
      return;
    }
    throw error instanceof Error ? error : new Error(String(error));
  };
  const safeRawWrite = (chunk: string): boolean => {
    try {
      rawOut(chunk);
      return true;
    } catch (error) {
      if (isPipeClosedError(error)) {
        onPipeBroken();
        return false;
      }
      throw error;
    }
  };
  const emitStreamLine = (report: FanStatusReport): boolean => {
    try {
      out(
        json === true
          ? JSON.stringify({ timestamp: new Date().toISOString(), ...report })
          : renderWatchLine(report, formatTime(showTenths), color, locale),
      );
      return true;
    } catch (error) {
      if (isPipeClosedError(error)) {
        onPipeBroken();
        return false;
      }
      throw error;
    }
  };

  const inPlaceRenderer = useInPlace
    ? createInPlaceRenderer({
        intervalSec: effectiveIntervalSec,
        color,
        locale,
        getColumns,
        isPipeClosed,
        safeRawWrite,
      })
    : undefined;

  const onTerminateSignal = (sig: NodeJS.Signals) => {
    inPlaceRenderer?.restoreCursor();
    if (process.listenerCount(sig) === 0) {
      process.kill(process.pid, sig);
      return;
    }
    stopLoop();
  };
  const onSigterm = () => onTerminateSignal('SIGTERM');
  const onSighup = () => onTerminateSignal('SIGHUP');
  const guardPosixTerminate =
    inPlaceRenderer !== undefined &&
    watchStdoutPipe &&
    process.platform !== 'win32';

  process.on('SIGINT', onSigint);
  if (inPlaceRenderer !== undefined) {
    process.once('exit', inPlaceRenderer.restoreCursor);
  }
  if (guardPosixTerminate) {
    process.once('SIGTERM', onSigterm);
    process.once('SIGHUP', onSighup);
  }
  if (watchStdoutPipe) {
    process.on('SIGPIPE', onPipeBroken);
    process.stdout.on('error', onStdoutError);
    process.stdout.on('close', onPipeBroken);
  }
  try {
    while (!stopped) {
      if (isPipeClosed()) {
        brokenPipe = true;
        break;
      }
      let report: FanStatusReport;
      try {
        report = controller.status({ fanIndex });
      } catch (error) {
        if (isPipeClosed()) {
          brokenPipe = true;
          break;
        }
        if (isInterruptedPoll(error, stoppedBySigint)) {
          stoppedBySigint = true;
          break;
        }
        throw error;
      }
      if (isPipeClosed()) {
        brokenPipe = true;
        break;
      }
      const wroteOk =
        inPlaceRenderer !== undefined
          ? inPlaceRenderer.writeTick(report, formatTime(showTenths), stopped)
          : emitStreamLine(report);
      if (!wroteOk || stopped || isPipeClosed()) {
        break;
      }
      const scheduled = computeNextTick(
        nextTickAt,
        performance.now(),
        intervalMs,
      );
      nextTickAt = scheduled.nextTickAt;
      await new Promise<void>((resolve) => {
        wake = resolve;
        timer = setTimeout(() => {
          timer = undefined;
          wake = undefined;
          resolve();
        }, scheduled.waitMs);
      });
    }
    inPlaceRenderer?.finalize();
  } finally {
    if (timer !== undefined) clearTimeout(timer);
    inPlaceRenderer?.restoreCursor();
    if (inPlaceRenderer !== undefined) {
      process.off('exit', inPlaceRenderer.restoreCursor);
    }
    if (guardPosixTerminate) {
      process.off('SIGTERM', onSigterm);
      process.off('SIGHUP', onSighup);
    }
    process.off('SIGINT', onSigint);
    if (stoppedBySigint) armSigintTeardownShield();
    if (watchStdoutPipe) {
      process.off('SIGPIPE', onPipeBroken);
      process.stdout.off('error', onStdoutError);
      process.stdout.off('close', onPipeBroken);
    }
  }
  return 0;
}

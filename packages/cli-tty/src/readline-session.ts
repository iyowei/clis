/**
 * 共享受控 `readline/promises` 终端交互原语:
 * - 单 `Interface` 长存 + 自管行缓冲 (支持管道批量投喂多行, 流关闭后仍消费完剩余缓冲行再返 `null`);
 * - 仅等待输入期 `ref` stdin, 完成后立即 `unref` 防止进程挂起;
 * - `SIGINT` (Ctrl+C) 与 EOF 统一收敛为 `null`, 不抛生硬异常且自动补齐换行。
 */
import { type Interface, createInterface } from 'node:readline/promises';

export interface ReadlineSessionOptions {
  input?: NodeJS.ReadableStream;
  output?: NodeJS.WritableStream;
}

export interface ReadlineSession {
  /** 输出提示并读取一行; Ctrl+C 或 EOF 时返回 `null` */
  ask(prompt: string): Promise<string | null>;
  /** 主动关闭底层 `Interface` 并释放 `SIGINT` 监听与 `stdin` 引用 */
  close(): void;
}

export type ConfirmPromptResult = 'yes' | 'no' | 'cancelled';

function setStreamRef(stream: NodeJS.ReadableStream, shouldRef: boolean): void {
  const candidate = stream as NodeJS.ReadableStream & {
    ref?: () => void;
    unref?: () => void;
  };
  const fn = shouldRef ? candidate.ref : candidate.unref;
  if (typeof fn === 'function') fn.call(stream);
}

function isTtyWritable(stream: NodeJS.WritableStream): boolean {
  return (stream as { isTTY?: boolean }).isTTY === true;
}

function isStreamEndedOrDestroyed(
  input: NodeJS.ReadableStream,
  rl: Interface | null,
): boolean {
  const s = input as { readableEnded?: boolean; destroyed?: boolean };
  const closed = rl !== null && (rl as { closed?: boolean }).closed === true;
  return s.readableEnded === true || s.destroyed === true || closed;
}

/** 创建跨 CLI 复用的受控 `readline` 行读取会话 */
export function createReadlineSession(
  options: ReadlineSessionOptions = {},
): ReadlineSession {
  const input: NodeJS.ReadableStream = options.input ?? process.stdin;
  const output = options.output ?? process.stdout;
  const buffered: string[] = [];
  let rl: Interface | null = null;
  let ended = false;
  let aborted = false;
  let pending: ((line: string | null) => void) | null = null;
  let processSigintAttached = false;
  let inputCloseAttached = false;
  let errorAbsorberAttached = false;

  const detachProcessSigint = (): void => {
    if (!processSigintAttached) return;
    processSigintAttached = false;
    process.off('SIGINT', onSigint);
  };

  const absorbDanglingError = (): void => {
    if (errorAbsorberAttached) return;
    const state = input as { destroyed?: boolean; errored?: unknown };
    if (state.destroyed !== true && state.errored == null) return;
    errorAbsorberAttached = true;
    const sink = (): void => {
      errorAbsorberAttached = false;
    };
    input.once('error', sink);
    // 吸收同 tick input.destroy(err) 排入 nextTick 的延迟 'error', 并在下轮循环无引用自动拆除防泄漏
    const timer = setTimeout(() => {
      errorAbsorberAttached = false;
      input.off('error', sink);
    }, 0);
    timer.unref?.();
  };

  const detachInputListeners = (): void => {
    absorbDanglingError();
    if (!inputCloseAttached) return;
    inputCloseAttached = false;
    input.off('close', onStreamClosed);
    input.off('error', onStreamClosed);
  };

  const noopError = (): void => {};

  const finishPendingAsNull = (writeNewline: boolean): void => {
    if (pending === null) return;
    if (writeNewline && !aborted && isTtyWritable(output)) output.write('\n');
    const resolve = pending;
    pending = null;
    setStreamRef(input, false);
    resolve(null);
  };

  const closeInterfaceSafe = (current: Interface): void => {
    current.off('SIGINT', onSigint);
    // 保留空 error 兜底防止同轮 EventEmitter 快照中 readline.onerror 二次转发触发 Unhandled 'error'
    current.on('error', noopError);
    current.off('error', onStreamClosed);
    current.close();
  };

  const onStreamClosed = (): void => {
    ended = true;
    detachProcessSigint();
    detachInputListeners();
    if (rl !== null) {
      const current = rl;
      rl = null;
      closeInterfaceSafe(current);
    }
    finishPendingAsNull(true);
  };

  const onSigint = (): void => {
    if (aborted) return;
    aborted = true;
    const shield = (): void => {};
    process.on('SIGINT', shield);
    const timer = setTimeout(() => process.off('SIGINT', shield), 500);
    timer.unref?.();
    detachProcessSigint();
    detachInputListeners();
    buffered.length = 0;
    if (isTtyWritable(output)) output.write('\n');
    if (rl !== null) {
      const current = rl;
      rl = null;
      closeInterfaceSafe(current);
    }
    finishPendingAsNull(false);
  };

  function ensure(): Interface {
    if (rl !== null) return rl;

    const created = createInterface({ input, output });
    created.on('line', (line) => {
      if (pending === null) {
        buffered.push(line);
        return;
      }
      const resolve = pending;
      pending = null;
      setStreamRef(input, false);
      resolve(line);
    });
    created.on('close', onStreamClosed);
    created.on('error', onStreamClosed);
    created.on('SIGINT', onSigint);
    // 必须在 createInterface 之后注册 input 监听, 确保 readline.onerror 先经 created.on('error') 安全吸收
    if (!inputCloseAttached) {
      inputCloseAttached = true;
      input.once('close', onStreamClosed);
      input.once('error', onStreamClosed);
    }
    // node:readline 仅在 output.isTTY 且读到原始 0x03 时发 rl 'SIGINT', 同步挂接 process SIGINT 以覆盖外部 kill -INT 与管道 stdout Ctrl+C
    if (input === process.stdin && !processSigintAttached) {
      processSigintAttached = true;
      process.on('SIGINT', onSigint);
    }
    rl = created;
    return created;
  }

  return {
    ask(prompt: string): Promise<string | null> {
      if (pending !== null) {
        return Promise.reject(
          new Error('ReadlineSession.ask() does not support concurrent calls'),
        );
      }
      if (aborted) return Promise.resolve(null);
      if (ended || isStreamEndedOrDestroyed(input, null)) {
        ended = true;
        detachProcessSigint();
        detachInputListeners();
        const bufferedLine = buffered.shift();
        if (bufferedLine === undefined) return Promise.resolve(null);
        output.write(`${prompt}\n`);
        return Promise.resolve(bufferedLine);
      }

      const created = ensure();
      // 若 createInterface() 触发同步 resume()->end/close, 绝不对已关闭 rl 调用 prompt() (防 ERR_USE_AFTER_CLOSE)
      if (aborted) return Promise.resolve(null);
      if (ended || rl === null || isStreamEndedOrDestroyed(input, created)) {
        onStreamClosed();
        const bufferedLine = buffered.shift();
        if (bufferedLine === undefined) return Promise.resolve(null);
        output.write(`${prompt}\n`);
        return Promise.resolve(bufferedLine);
      }
      created.setPrompt(prompt);
      created.prompt();

      const ready = buffered.shift();
      if (ready !== undefined) {
        absorbDanglingError();
        output.write('\n');
        return Promise.resolve(ready);
      }
      // 若 prompt() 期间同步触发关流/销毁/中断 (含 emitClose: false), 绝不挂起永不结算的 Promise
      if (
        aborted ||
        ended ||
        rl === null ||
        isStreamEndedOrDestroyed(input, created)
      ) {
        onStreamClosed();
        return Promise.resolve(null);
      }

      setStreamRef(input, true);
      return new Promise((resolve) => {
        pending = resolve;
      });
    },
    close(): void {
      ended = true;
      buffered.length = 0;
      detachProcessSigint();
      detachInputListeners();
      if (rl !== null) {
        const current = rl;
        rl = null;
        closeInterfaceSafe(current);
      }
      finishPendingAsNull(false);
      setStreamRef(input, false);
    },
  };
}

/** 解析交互确认输入 (`null` 取消 -> `null`, 空答取 `defaultYes`, `y`/`yes` 为 `true`) */
export function parseConfirmAnswer(
  answer: string | null,
  defaultYes: boolean,
): boolean | null {
  if (answer === null) return null;
  const normalized = answer.trim().toLowerCase();
  if (normalized === '') return defaultYes;
  return normalized === 'y' || normalized === 'yes';
}

/** 单次交互确认辅助 (`[y/N]`, Ctrl+C / EOF 返回 `'cancelled'`) */
export async function promptConfirmOnce(
  question: string,
  options: ReadlineSessionOptions = {},
): Promise<ConfirmPromptResult> {
  const session = createReadlineSession(options);
  try {
    const answer = await session.ask(question);
    const parsed = parseConfirmAnswer(answer, false);
    if (parsed === null) return 'cancelled';
    return parsed ? 'yes' : 'no';
  } finally {
    session.close();
  }
}

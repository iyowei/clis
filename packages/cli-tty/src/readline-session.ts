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

/** 创建跨 CLI 复用的受控 `readline` 行读取会话 */
export function createReadlineSession(
  options: ReadlineSessionOptions = {},
): ReadlineSession {
  const input = options.input ?? process.stdin;
  const output = options.output ?? process.stdout;
  const buffered: string[] = [];
  let rl: Interface | null = null;
  let ended = false;
  let aborted = false;
  let pending: ((line: string | null) => void) | null = null;
  let processSigintAttached = false;

  const detachProcessSigint = (): void => {
    if (!processSigintAttached) return;
    processSigintAttached = false;
    process.off('SIGINT', onSigint);
  };

  const onSigint = (): void => {
    if (aborted) return;
    aborted = true;
    const shield = (): void => {};
    process.on('SIGINT', shield);
    const timer = setTimeout(() => process.off('SIGINT', shield), 500);
    timer.unref?.();
    detachProcessSigint();
    buffered.length = 0;
    if (isTtyWritable(output)) output.write('\n');
    rl?.close();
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
    created.on('close', () => {
      ended = true;
      detachProcessSigint();
      if (pending === null) return;
      if (!aborted && isTtyWritable(output)) output.write('\n');
      const resolve = pending;
      pending = null;
      setStreamRef(input, false);
      resolve(null);
    });
    created.on('SIGINT', onSigint);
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
      const streamState = input as {
        readableEnded?: boolean;
        destroyed?: boolean;
      };
      if (
        ended ||
        streamState.readableEnded === true ||
        streamState.destroyed === true
      ) {
        ended = true;
        detachProcessSigint();
        const bufferedLine = buffered.shift();
        if (bufferedLine === undefined) return Promise.resolve(null);
        output.write(`${prompt}\n`);
        return Promise.resolve(bufferedLine);
      }

      const created = ensure();
      created.setPrompt(prompt);
      created.prompt();

      const ready = buffered.shift();
      if (ready !== undefined) {
        output.write('\n');
        return Promise.resolve(ready);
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
      if (rl === null) return;
      const current = rl;
      rl = null;
      current.off('SIGINT', onSigint);
      current.close();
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

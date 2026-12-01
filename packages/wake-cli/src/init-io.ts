/**
 * `@iyowei/wake-cli` 交互式终端 IO 适配 (`readline/promises` 封装):
 * 单 interface 长存 + 自管行缓冲; 输出至 stderr 保持 stdout 洁净;
 * Ctrl+C (`SIGINT`) / Ctrl+D (EOF) 均补齐换行并收敛为 null, 不抛生硬异常且防粘连提示行。
 */
import { type Interface, createInterface } from 'node:readline/promises';

import { formatAskPrompt, formatConfirmPrompt } from './render-primitives.ts';

export interface WakeInitIO {
  readonly color: boolean;
  ask(question: string, hint?: string): Promise<string | null>;
  confirm(question: string, defaultYes: boolean): Promise<boolean | null>;
  print(line: string): void;
  close(): void;
}

function setStdinRef(shouldRef: boolean): void {
  const fn = shouldRef ? process.stdin.ref : process.stdin.unref;
  if (typeof fn === 'function') fn.call(process.stdin);
}

/** 创建基于 stderr 的 `readline` 交互 IO (供 `wake init` 使用, 可在单测注入替身) */
export function createWakeReadlineIO(
  color: boolean,
  writeLine: (line: string) => void = (line) =>
    process.stderr.write(`${line}\n`),
): WakeInitIO {
  const buffered: string[] = [];
  let rl: Interface | null = null;
  let ended = false;
  let aborted = false;
  let pending: ((line: string | null) => void) | null = null;

  const onSigint = (): void => {
    aborted = true;
    buffered.length = 0;
    if (process.stderr.isTTY === true) process.stderr.write('\n');
    rl?.close();
  };

  function ensure(): Interface {
    if (rl !== null) return rl;

    const created = createInterface({
      input: process.stdin,
      output: process.stderr,
    });
    created.on('line', (line) => {
      if (pending === null) {
        buffered.push(line);
        return;
      }
      const resolve = pending;
      pending = null;
      setStdinRef(false);
      resolve(line);
    });
    created.on('close', () => {
      ended = true;
      if (pending === null) return;
      if (!aborted && process.stderr.isTTY === true) {
        process.stderr.write('\n');
      }
      const resolve = pending;
      pending = null;
      setStdinRef(false);
      resolve(null);
    });
    created.on('SIGINT', onSigint);
    rl = created;
    return created;
  }

  function readLine(prompt: string): Promise<string | null> {
    if (aborted) return Promise.resolve(null);
    if (ended) {
      const bufferedLine = buffered.shift();
      if (bufferedLine === undefined) return Promise.resolve(null);
      process.stderr.write(`${prompt}\n`);
      return Promise.resolve(bufferedLine);
    }

    const created = ensure();
    created.setPrompt(prompt);
    created.prompt();

    const ready = buffered.shift();
    if (ready !== undefined) {
      process.stderr.write('\n');
      return Promise.resolve(ready);
    }

    setStdinRef(true);
    return new Promise((resolve) => {
      pending = resolve;
    });
  }

  return {
    color,
    ask(question, hint) {
      return readLine(formatAskPrompt(question, hint, color));
    },
    async confirm(question, defaultYes) {
      const answer = await readLine(
        formatConfirmPrompt(question, defaultYes, color),
      );
      if (answer === null) return null;
      const normalized = answer.trim().toLowerCase();
      if (normalized === '') return defaultYes;
      return normalized === 'y' || normalized === 'yes';
    },
    print(line) {
      writeLine(line);
    },
    close() {
      if (rl === null) return;
      const current = rl;
      rl = null;
      current.off('SIGINT', onSigint);
      current.close();
      setStdinRef(false);
    },
  };
}

/**
 * `@iyowei/wake-cli` 交互式终端 IO 适配 (复用 `@iyowei/cli-tty` `createReadlineSession`):
 * 输出至 `stderr` 保持 `stdout` 洁净, Ctrl+C / EOF 收敛为 `null`。
 */
import { createReadlineSession, parseConfirmAnswer } from '@iyowei/cli-tty';

import { formatAskPrompt, formatConfirmPrompt } from './render-primitives.ts';

export interface WakeInitIO {
  readonly color: boolean;
  ask(question: string, hint?: string): Promise<string | null>;
  confirm(question: string, defaultYes: boolean): Promise<boolean | null>;
  print(line: string): void;
  close(): void;
}

/** 创建基于 stderr 的 `readline` 交互 IO (供 `wake init` 使用, 可在单测注入替身) */
export function createWakeReadlineIO(
  color: boolean,
  writeLine: (line: string) => void = (line) =>
    process.stderr.write(`${line}\n`),
): WakeInitIO {
  const session = createReadlineSession({
    input: process.stdin,
    output: process.stderr,
  });

  return {
    color,
    ask(question, hint) {
      return session.ask(formatAskPrompt(question, hint, color));
    },
    async confirm(question, defaultYes) {
      const answer = await session.ask(
        formatConfirmPrompt(question, defaultYes, color),
      );
      return parseConfirmAnswer(answer, defaultYes);
    },
    print(line) {
      writeLine(line);
    },
    close() {
      session.close();
    },
  };
}

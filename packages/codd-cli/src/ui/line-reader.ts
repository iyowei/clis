/**
 * 非交互 / 管道模式共享行队列读取器, 供 `prompts.ts`、`text-input.ts` 与 `wizard.ts` (退出清理) 共用。
 * 单次监听输入流并缓冲全部预读行, 避免多题向导反复 `createInterface` 丢弃缓冲区剩余行导致后续题 EOF (退出 130);
 * 使用 `StringDecoder('utf8')` 防跨 chunk 多字节截断, 兼容 `\r\n`, 流结束时先交付末尾无换行残段再以 `null` 唤醒等待者。
 */
import { stdin, stdout } from 'node:process';
import type { Readable, Writable } from 'node:stream';
import { StringDecoder } from 'node:string_decoder';

export interface LineQueueReader {
  question: (promptText?: string) => Promise<string | null>;
  close: () => void;
}

/**
 * 创建可复用的行队列读取器 (惰性挂载 `input` 事件, `question()` 依次返回已缓冲或新到达的行, EOF/关闭后返回 `null`)。
 */
export const createLineQueueReader = (
  input: Readable = stdin,
  output: Writable = stdout,
  onClosed?: () => void,
): LineQueueReader => {
  const decoder = new StringDecoder('utf8');
  const queue: string[] = [];
  const waiters: Array<(line: string | null) => void> = [];
  let remainder = '';
  let ended = false;
  let closed = false;
  let attached = false;
  let processSigintAttached = false;

  const detachProcessSigint = (): void => {
    if (!processSigintAttached) return;
    processSigintAttached = false;
    process.off('SIGINT', onSigint);
  };

  const onSigint = (): void => {
    if (closed) return;
    // 吸收启动器 100ms 延迟补发并收敛为 EOF (null), 由 prompts/text-input 抛 PromptCancelledError 依 ADR 0031 退 130
    const shield = (): void => {};
    process.on('SIGINT', shield);
    setTimeout(() => process.off('SIGINT', shield), 500).unref?.();
    closed = true;
    detach();
    onClosed?.();
    ended = true;
    queue.length = 0;
    remainder = '';
    while (waiters.length > 0) {
      waiters.shift()!(null);
    }
  };

  const flushWaitersWithLine = (line: string): void => {
    const nextWaiter = waiters.shift();
    if (nextWaiter) {
      nextWaiter(line);
    } else {
      queue.push(line);
    }
  };

  const drainTailAndEnd = (): void => {
    if (ended) return;
    detachProcessSigint();
    const tail = `${remainder}${decoder.end()}`;
    remainder = '';
    if (tail.length > 0) {
      const cleaned = tail.endsWith('\r') ? tail.slice(0, -1) : tail;
      flushWaitersWithLine(cleaned);
    }
    ended = true;
    while (waiters.length > 0) {
      waiters.shift()!(null);
    }
  };

  const onData = (chunk: Buffer | string): void => {
    const text = typeof chunk === 'string' ? chunk : decoder.write(chunk);
    remainder += text;
    let nlIdx = remainder.indexOf('\n');
    while (nlIdx !== -1) {
      const rawLine = remainder.slice(0, nlIdx);
      const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;
      remainder = remainder.slice(nlIdx + 1);
      flushWaitersWithLine(line);
      nlIdx = remainder.indexOf('\n');
    }
  };

  const onEnd = (): void => {
    drainTailAndEnd();
  };

  const attach = (): void => {
    if (attached || closed) return;
    if (input.readableEnded || input.destroyed) {
      drainTailAndEnd();
      return;
    }
    attached = true;
    input.on('data', onData);
    input.once('end', onEnd);
    input.once('close', onEnd);
    input.once('error', onEnd);
    if (input === stdin && !processSigintAttached) {
      processSigintAttached = true;
      process.on('SIGINT', onSigint);
    }
    input.resume();
  };

  const detach = (): void => {
    detachProcessSigint();
    if (!attached) return;
    attached = false;
    input.off('data', onData);
    input.off('end', onEnd);
    input.off('close', onEnd);
    input.off('error', onEnd);
    if (typeof input.pause === 'function') {
      input.pause();
    }
  };

  return {
    question: async (promptText?: string): Promise<string | null> => {
      if (queue.length > 0) {
        if (promptText) output.write(promptText);
        return queue.shift()!;
      }
      const streamState = input as {
        readableEnded?: boolean;
        destroyed?: boolean;
      };
      if (
        ended ||
        closed ||
        streamState.readableEnded === true ||
        streamState.destroyed === true
      ) {
        if (!ended) drainTailAndEnd();
        return queue.length > 0 ? queue.shift()! : null;
      }
      if (promptText) output.write(promptText);
      attach();
      if (queue.length > 0) {
        return queue.shift()!;
      }
      if (ended || closed) {
        return null;
      }
      return await new Promise<string | null>((resolve) => {
        waiters.push(resolve);
      });
    },
    close: (): void => {
      if (closed) return;
      closed = true;
      detach();
      onClosed?.();
      ended = true;
      queue.length = 0;
      remainder = '';
      while (waiters.length > 0) {
        waiters.shift()!(null);
      }
    },
  };
};

let sharedReader: LineQueueReader | null = null;

export const readNonInteractiveLine = async (
  promptText?: string,
): Promise<string | null> => {
  if (sharedReader === null) {
    sharedReader = createLineQueueReader(stdin, stdout, () => {
      sharedReader = null;
    });
  }
  return await sharedReader.question(promptText);
};

export const closeSharedLineReader = (): void => {
  if (sharedReader !== null) {
    sharedReader.close();
    sharedReader = null;
  }
};

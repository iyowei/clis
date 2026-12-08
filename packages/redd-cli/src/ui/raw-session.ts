/**
 * 终端 Raw-Mode 交互会话统一守卫, 供 `ui/prompts.ts` 与 `ui/text-input.ts` 共用。
 */
import { stdin, stdout } from 'node:process';
import { StringDecoder } from 'node:string_decoder';

import { rt } from '../i18n.ts';
import { restoreDefaultCursor } from './ansi.ts';

export class PromptCancelledError extends Error {
  constructor(message = rt('已取消配置向导', 'Wizard cancelled')) {
    super(message);
    this.name = 'PromptCancelledError';
  }
}

export const isPromptCancelledError = (
  err: unknown,
): err is PromptCancelledError =>
  err instanceof PromptCancelledError ||
  (typeof err === 'object' &&
    err !== null &&
    'name' in err &&
    (err as { name?: unknown }).name === 'PromptCancelledError');

const CSI_SEQ_RE = new RegExp(
  `^${String.fromCharCode(0x1b)}\\[[0-9:;<=>?]*[ -/]*[@-~]`,
);
const SS3_SEQ_RE = new RegExp(`^${String.fromCharCode(0x1b)}O[@-~]`);

export const tokenizeKeyStream = (chunk: string): string[] => {
  const tokens: string[] = [];
  let i = 0;
  while (i < chunk.length) {
    if (chunk[i] === '\x1b') {
      const rest = chunk.slice(i);
      const csi = CSI_SEQ_RE.exec(rest);
      if (csi) {
        tokens.push(csi[0]);
        i += csi[0].length;
        continue;
      }
      const ss3 = SS3_SEQ_RE.exec(rest);
      if (ss3) {
        tokens.push(ss3[0]);
        i += ss3[0].length;
        continue;
      }
      if (i + 1 < chunk.length && chunk[i + 1] !== '\x1b') {
        const nextCp = chunk.codePointAt(i + 1)!;
        if (nextCp >= 0x20 && nextCp !== 0x7f) {
          const nextCh = String.fromCodePoint(nextCp);
          tokens.push(`\x1b${nextCh}`);
          i += 1 + nextCh.length;
          continue;
        }
      }
      tokens.push('\x1b');
      i += 1;
      continue;
    }
    if (chunk[i] === '\r' && chunk[i + 1] === '\n') {
      tokens.push('\r');
      i += 2;
      continue;
    }
    const cp = chunk.codePointAt(i)!;
    const ch = String.fromCodePoint(cp);
    tokens.push(ch);
    i += ch.length;
  }
  return tokens;
};

const safeSetRawMode = (enabled: boolean): void => {
  try {
    if (stdin.isTTY && typeof stdin.setRawMode === 'function') {
      stdin.setRawMode(enabled);
    }
  } catch {
    // PTY 已断开或不支持 raw mode 时忽略异常
  }
};

export interface RawSessionControls<T> {
  finish: (value: T, afterCleanup?: () => void) => void;
  cancel: (message?: string, afterCleanup?: () => void) => void;
}

export interface RawSessionHandlers<T> {
  onKeys: (keys: string[], controls: RawSessionControls<T>) => void;
  onResize: () => void;
  onBeforeClose?: () => void;
  onAfterCancel?: () => void;
}

const RESIZE_DEBOUNCE_MS = 60;

export const withRawModeSession = async <T>(
  handlers: RawSessionHandlers<T>,
): Promise<T> =>
  await new Promise<T>((resolve, reject) => {
    const stdinState = stdin as {
      readableEnded?: boolean;
      destroyed?: boolean;
    };
    if (stdinState.readableEnded === true || stdinState.destroyed === true) {
      handlers.onBeforeClose?.();
      safeSetRawMode(false);
      restoreDefaultCursor();
      reject(
        new PromptCancelledError(
          rt(
            '输入流已关闭, 已取消配置向导',
            'Input stream closed; wizard cancelled',
          ),
        ),
      );
      return;
    }

    const decoder = new StringDecoder('utf8');
    let settled = false;
    let resizeTimer: ReturnType<typeof setTimeout> | null = null;

    const cleanup = (): void => {
      if (resizeTimer !== null) {
        clearTimeout(resizeTimer);
        resizeTimer = null;
      }
      stdin.off('data', onData);
      stdin.off('end', onClose);
      stdin.off('close', onClose);
      stdin.off('error', onClose);
      stdout.off('resize', onResize);
      process.off('SIGINT', onSigInt);
      process.off('SIGTERM', onSigTerm);
      process.off('SIGHUP', onSigHup);
      safeSetRawMode(false);
      stdin.pause();
      restoreDefaultCursor();
    };

    const controls: RawSessionControls<T> = {
      finish: (value, afterCleanup) => {
        if (settled) return;
        settled = true;
        cleanup();
        afterCleanup?.();
        resolve(value);
      },
      cancel: (
        message = rt('已取消配置向导', 'Wizard cancelled'),
        afterCleanup,
      ) => {
        if (settled) return;
        settled = true;
        cleanup();
        afterCleanup?.();
        reject(new PromptCancelledError(message));
      },
    };

    const terminateOnSignal = (sig: 'SIGTERM' | 'SIGHUP', code: number) => {
      if (settled) return;
      settled = true;
      cleanup();
      try {
        process.kill(process.pid, sig);
      } catch {
        process.exit(code);
      }
    };
    const onSigInt = (): void => {
      // 挂 500ms 空 SIGINT 护盾 (unref 不阻塞正常退出), 防止会话拆解与终端复位期间二次 SIGINT 击穿优雅退出
      const shield = (): void => {};
      process.on('SIGINT', shield);
      const timer = setTimeout(() => process.off('SIGINT', shield), 500);
      timer.unref?.();
      controls.cancel(
        rt('已取消配置向导', 'Wizard cancelled'),
        handlers.onAfterCancel,
      );
    };
    const onSigTerm = (): void => terminateOnSignal('SIGTERM', 143);
    const onSigHup = (): void => terminateOnSignal('SIGHUP', 129);

    const onResize = (): void => {
      if (settled) return;
      if (resizeTimer !== null) clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => {
        resizeTimer = null;
        if (!settled) handlers.onResize();
      }, RESIZE_DEBOUNCE_MS);
    };

    const onClose = (): void => {
      if (settled) return;
      settled = true;
      decoder.end();
      handlers.onBeforeClose?.();
      cleanup();
      reject(
        new PromptCancelledError(
          rt(
            '输入流已关闭, 已取消配置向导',
            'Input stream closed; wizard cancelled',
          ),
        ),
      );
    };

    const onData = (buf: Buffer | string): void => {
      if (settled) return;
      const text = typeof buf === 'string' ? buf : decoder.write(buf);
      if (!text) return;
      const keys = tokenizeKeyStream(text);
      const cancelIdx = keys.findIndex((k) => k === '\u0003' || k === '\u0004');
      if (cancelIdx !== -1) {
        const before = keys.slice(0, cancelIdx);
        if (before.length > 0) {
          handlers.onKeys(before, controls);
          if (settled) return;
        }
        controls.cancel(
          rt('已取消配置向导', 'Wizard cancelled'),
          handlers.onAfterCancel,
        );
        return;
      }
      handlers.onKeys(keys, controls);
    };

    safeSetRawMode(true);
    stdin.resume();
    stdin.on('data', onData);
    stdin.once('end', onClose);
    stdin.once('close', onClose);
    stdin.once('error', onClose);
    stdout.on('resize', onResize);
    process.once('SIGINT', onSigInt);
    process.once('SIGTERM', onSigTerm);
    process.once('SIGHUP', onSigHup);
  });

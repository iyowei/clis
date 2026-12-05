import { describe, expect, test } from 'bun:test';

import { PassThrough, Readable } from 'node:stream';

import {
  createReadlineSession,
  parseConfirmAnswer,
  promptConfirmOnce,
} from './readline-session.ts';

describe('@iyowei/cli-tty readline-session', () => {
  test('parseConfirmAnswer 覆盖取消、空答默认与 y/yes/n 归一化', () => {
    expect(parseConfirmAnswer(null, true)).toBeNull();
    expect(parseConfirmAnswer(null, false)).toBeNull();
    expect(parseConfirmAnswer('   ', true)).toBe(true);
    expect(parseConfirmAnswer('', false)).toBe(false);
    expect(parseConfirmAnswer('Y', false)).toBe(true);
    expect(parseConfirmAnswer(' yes ', false)).toBe(true);
    expect(parseConfirmAnswer('no', true)).toBe(false);
  });

  test('createReadlineSession 支持管道多行缓冲与 EOF 收敛为 null', async () => {
    const input = new PassThrough();
    const chunks: string[] = [];
    const output = new PassThrough();
    output.on('data', (chunk) => chunks.push(String(chunk)));

    const session = createReadlineSession({ input, output });
    const firstPromise = session.ask('Q1: ');
    input.write('alpha\nbeta\n');
    expect(await firstPromise).toBe('alpha');
    expect(await session.ask('Q2: ')).toBe('beta');

    const eofPromise = session.ask('Q3: ');
    input.end();
    expect(await eofPromise).toBeNull();
    session.close();
    expect(chunks.join('')).toContain('Q1: ');
  });

  test('createReadlineSession 拒绝并发重叠的 ask() 调用以防首个 Promise 永久悬挂', async () => {
    const input = new PassThrough();
    const output = new PassThrough();
    const session = createReadlineSession({ input, output });
    const first = session.ask('Q1: ');
    await expect(session.ask('Q2: ')).rejects.toThrow(/concurrent/i);
    input.end('done\n');
    expect(await first).toBe('done');
    session.close();
  });

  test('promptConfirmOnce 返回 yes / no / cancelled 三态', async () => {
    const yesIn = new PassThrough();
    const out1 = new PassThrough();
    const pYes = promptConfirmOnce('Proceed? ', { input: yesIn, output: out1 });
    yesIn.end('yes\n');
    expect(await pYes).toBe('yes');

    const noIn = new PassThrough();
    const out2 = new PassThrough();
    const pNo = promptConfirmOnce('Proceed? ', { input: noIn, output: out2 });
    noIn.end('\n');
    expect(await pNo).toBe('no');

    const eofIn = new PassThrough();
    const out3 = new PassThrough();
    const pCancel = promptConfirmOnce('Proceed? ', {
      input: eofIn,
      output: out3,
    });
    eofIn.end();
    expect(await pCancel).toBe('cancelled');
  });

  test('R12-B05: 对已 readableEnded 或已 destroyed 的流调用 ask() 立即返回 null 不挂死', async () => {
    const endedStream = new PassThrough();
    endedStream.end();
    endedStream.resume();
    await new Promise<void>((resolve) => endedStream.once('end', resolve));
    const s1 = createReadlineSession({
      input: endedStream,
      output: new PassThrough(),
    });
    expect(await s1.ask('Ended? ')).toBeNull();
    s1.close();

    const destroyedStream = new PassThrough();
    destroyedStream.destroy();
    const s2 = createReadlineSession({
      input: destroyedStream,
      output: new PassThrough(),
    });
    expect(await s2.ask('Destroyed? ')).toBeNull();
    s2.close();
  });

  test('R13-B07: ask() 挂起期 input.destroy() 立即收敛 null 不挂死且不泄漏 pending, 同步关闭流不抛 ERR_USE_AFTER_CLOSE', async () => {
    const active = new PassThrough();
    const s1 = createReadlineSession({
      input: active,
      output: new PassThrough(),
    });
    const pendingAsk = s1.ask('Mid-destroy? ');
    active.destroy();
    expect(await pendingAsk).toBeNull();
    // 不得残留 pending 导致后续 ask 误抛 concurrent 错误
    expect(await s1.ask('After? ')).toBeNull();
    s1.close();

    const syncEndStream = new Readable({
      read() {
        this.push(null);
      },
    });
    const origResume = syncEndStream.resume.bind(syncEndStream);
    syncEndStream.resume = function resumeAndEnd() {
      this.push(null);
      this.destroy();
      return origResume();
    };
    const s2 = createReadlineSession({
      input: syncEndStream,
      output: new PassThrough(),
    });
    expect(await s2.ask('Sync? ')).toBeNull();
    s2.close();
  });
});

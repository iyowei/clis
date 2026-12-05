import { describe, expect, test } from 'bun:test';

import { createReadStream, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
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

  test('R14-B01: ask() 挂起期 input.destroy(err) / emit(error) 不触发 Unhandled error 崩溃, 写 prompt 同步断流不挂死', async () => {
    const errIn = new PassThrough();
    const s1 = createReadlineSession({
      input: errIn,
      output: new PassThrough(),
    });
    const p1 = s1.ask('ErrDestroy? ');
    errIn.destroy(new Error('simulated-eio'));
    expect(await p1).toBeNull();
    expect(await s1.ask('AfterErrDestroy? ')).toBeNull();
    s1.close();

    const emitIn = new PassThrough();
    const s2 = createReadlineSession({
      input: emitIn,
      output: new PassThrough(),
    });
    const p2 = s2.ask('EmitErr? ');
    emitIn.emit('error', new Error('direct-stream-error'));
    expect(await p2).toBeNull();
    s2.close();

    // 模拟 output.write(prompt) 期间同步触发 input.destroy() (覆盖 prompt() 后置状态复检)
    const promptIn = new PassThrough();
    const killerOut = new PassThrough();
    const origWrite = killerOut.write.bind(killerOut);
    let killed = false;
    killerOut.write = ((chunk: unknown, ...rest: unknown[]) => {
      if (!killed) {
        killed = true;
        promptIn.destroy(new Error('broken-pipe-during-prompt'));
      }
      return (origWrite as (...a: unknown[]) => boolean)(chunk, ...rest);
    }) as typeof killerOut.write;
    const s3 = createReadlineSession({ input: promptIn, output: killerOut });
    expect(await s3.ask('SyncPromptKill? ')).toBeNull();
    s3.close();
  });

  test('R15-B03: 跨 ask() 销毁流带错误进 finally.close() 零未捕获 error; emitClose:false 同步销毁不挂死', async () => {
    const betweenIn = new PassThrough();
    const s1 = createReadlineSession({
      input: betweenIn,
      output: new PassThrough(),
    });
    const p1 = s1.ask('Q1: ');
    betweenIn.write('first\n');
    expect(await p1).toBe('first');
    betweenIn.destroy(new Error('between-asks-eio'));
    expect(await s1.ask('Q2: ')).toBeNull();
    s1.close();
    await new Promise((r) => setTimeout(r, 15));

    const sameTickIn = new PassThrough();
    const s2 = createReadlineSession({
      input: sameTickIn,
      output: new PassThrough(),
    });
    const p2 = s2.ask('Q1: ');
    sameTickIn.write('ok\n');
    expect(await p2).toBe('ok');
    sameTickIn.destroy(new Error('same-tick-close-eio'));
    s2.close();
    await new Promise((r) => setTimeout(r, 15));

    const noEmitCloseIn = new PassThrough({ emitClose: false });
    const killerOut = new PassThrough();
    const origWrite = killerOut.write.bind(killerOut);
    let killed = false;
    killerOut.write = ((chunk: unknown, ...rest: unknown[]) => {
      if (!killed) {
        killed = true;
        noEmitCloseIn.destroy();
      }
      return (origWrite as (...a: unknown[]) => boolean)(chunk, ...rest);
    }) as typeof killerOut.write;
    const s3 = createReadlineSession({
      input: noEmitCloseIn,
      output: killerOut,
    });
    expect(await s3.ask('NoEmitClose: ')).toBeNull();
    s3.close();
  });
});

describe('@iyowei/cli-tty readline-session (R16-B06 异步销毁防崩)', () => {
  test('R16-B06: 异步 _destroy 流与原生 fs.createReadStream 在 destroy(err)+close() 后零未捕获 error', async () => {
    const uncaught: unknown[] = [];
    const onUncaught = (err: unknown): void => {
      uncaught.push(err);
    };
    process.on('uncaughtException', onUncaught);
    const tmp = mkdtempSync(join(tmpdir(), 'cli-tty-r16-'));
    try {
      const asyncStream = new Readable({
        read() {},
        destroy(err, cb) {
          setTimeout(() => cb(err), 20);
        },
      });
      const s1 = createReadlineSession({
        input: asyncStream,
        output: new PassThrough(),
      });
      const p1 = s1.ask('Q1: ');
      asyncStream.push('line1\n');
      expect(await p1).toBe('line1');
      asyncStream.destroy(new Error('async-destroy-between-asks'));
      expect(await s1.ask('Q2: ')).toBeNull();
      s1.close();

      const sample = join(tmp, 'sample.txt');
      writeFileSync(sample, 'hello\nworld\n');
      for (let i = 0; i < 3; i += 1) {
        const rs = createReadStream(sample);
        const s2 = createReadlineSession({
          input: rs,
          output: new PassThrough(),
        });
        const p = s2.ask('FS: ');
        rs.destroy(new Error(`inflight-open-${i}`));
        s2.close();
        expect(await p).toBeNull();
      }

      await new Promise((r) => setTimeout(r, 60));
      expect(uncaught).toEqual([]);

      // R17-NB01: 同一已销毁流重复建 12 个 session 仅挂 1 个常驻监听器 (零 MaxListenersExceeded) 且吸收二次 error
      const reusedDead = new PassThrough();
      reusedDead.destroy(new Error('first-err'));
      for (let i = 0; i < 12; i += 1) {
        const s = createReadlineSession({
          input: reusedDead,
          output: new PassThrough(),
        });
        expect(await s.ask('Dead: ')).toBeNull();
        s.close();
      }
      expect(reusedDead.listenerCount('error')).toBe(1);
      reusedDead.emit('error', new Error('second-late-err'));
      expect(uncaught).toEqual([]);
    } finally {
      process.off('uncaughtException', onUncaught);
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

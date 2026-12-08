import { describe, expect, test } from 'bun:test';

import { spawn } from 'node:child_process';
import { EventEmitter } from 'node:events';
import { stdin, stdout } from 'node:process';
import { PassThrough, type Readable, type Writable } from 'node:stream';

import { getReddLocale, rt, setReddLocale } from './i18n.ts';
import {
  countPhysicalLines,
  currentTheme,
  detectLightTerminal,
  eraseBlock,
  getBoxWidth,
  hasColor,
  hasStderrColor,
  hideCursor,
  isInteractive,
  paintSurface,
  palette,
  restoreDefaultCursor,
  showAppleBarCursor,
  stripAnsi,
} from './ui/ansi.ts';
import { createLineQueueReader } from './ui/line-reader.ts';

const ESC = String.fromCharCode(0x1b);

describe('i18n & ui/ansi primitives', () => {
  test('manages locale state cleanly via getReddLocale / setReddLocale / rt', () => {
    const prev = getReddLocale();
    try {
      setReddLocale('en');
      expect(getReddLocale()).toBe('en');
      expect(rt('中', 'EN')).toBe('EN');
      setReddLocale('zh');
      expect(getReddLocale()).toBe('zh');
      expect(rt('中', 'EN')).toBe('中');
    } finally {
      setReddLocale(prev);
    }
  });

  test('enforces NO_COLOR zero-ANSI, truecolor/256-color paintSurface, themes, and cursor guards', () => {
    const origStdoutTTY = stdout.isTTY;
    const origStdinTTY = stdin.isTTY;
    const origWrite = stdout.write.bind(stdout);
    const savedEnv = {
      NO_COLOR: process.env.NO_COLOR,
      FORCE_COLOR: process.env.FORCE_COLOR,
      TERM: process.env.TERM,
      COLORTERM: process.env.COLORTERM,
      REDD_THEME: process.env.REDD_THEME,
    };
    const captured: string[] = [];

    try {
      process.env.NO_COLOR = '1';
      delete process.env.FORCE_COLOR;
      const plain = paintSurface('hi', 6, currentTheme().selectionBg);
      expect(plain).toBe('hi    ');
      expect(plain.includes(ESC)).toBe(false);
      for (const fn of [
        palette.title,
        palette.primary,
        palette.body,
        palette.muted,
        palette.dim,
        palette.rule,
        palette.blue,
        palette.blueSubtle,
        palette.green,
        palette.amber,
        palette.red,
        palette.mono,
        palette.badge,
        palette.subtleBadge,
        palette.keycap,
        palette.pillActive,
        palette.pillIdle,
      ]) {
        expect(fn('x').includes(ESC)).toBe(false);
      }

      delete process.env.NO_COLOR;
      process.env.TERM = 'xterm-256color';
      process.env.COLORTERM = 'truecolor';
      Object.defineProperty(stdout, 'isTTY', {
        value: true,
        configurable: true,
      });
      expect(hasColor()).toBe(true);
      const tc = paintSurface(
        `${palette.blue('ok')}!`,
        8,
        currentTheme().selectionBg,
      );
      expect(tc).toContain(`${ESC}[48;2;`);
      expect(stripAnsi(tc)).toBe('ok!     ');

      delete process.env.COLORTERM;
      const c256 = paintSurface('ok', 4, currentTheme().selectionBg);
      expect(c256).toContain(`${ESC}[48;5;`);

      process.env.REDD_THEME = 'light';
      expect(detectLightTerminal()).toBe(true);
      process.env.REDD_THEME = 'dark';
      expect(detectLightTerminal()).toBe(false);

      expect(countPhysicalLines(['abcdef'], 4)).toBe(2);
      expect(getBoxWidth(58, 88)).toBeGreaterThanOrEqual(20);
      expect(typeof hasStderrColor()).toBe('boolean');

      (stdout as { write: typeof stdout.write }).write = ((chunk: unknown) => {
        captured.push(String(chunk));
        return true;
      }) as typeof stdout.write;

      Object.defineProperty(stdin, 'isTTY', {
        value: false,
        configurable: true,
      });
      expect(isInteractive()).toBe(false);
      hideCursor();
      showAppleBarCursor();
      restoreDefaultCursor();
      eraseBlock(2);
      expect(captured).toEqual([]);

      Object.defineProperty(stdin, 'isTTY', {
        value: true,
        configurable: true,
      });
      expect(isInteractive()).toBe(true);
      hideCursor();
      showAppleBarCursor();
      restoreDefaultCursor();
      eraseBlock(0);
      eraseBlock(3);
      expect(captured.join('')).toContain(`${ESC}[?25l`);
      expect(captured.join('')).toContain(`${ESC}[6 q`);
      expect(captured.join('')).toContain(`${ESC}[0 q`);
      expect(captured.join('')).toContain(`${ESC}[3A${ESC}[0J`);
    } finally {
      (stdout as { write: typeof stdout.write }).write = origWrite;
      Object.defineProperty(stdout, 'isTTY', {
        value: origStdoutTTY,
        configurable: true,
      });
      Object.defineProperty(stdin, 'isTTY', {
        value: origStdinTTY,
        configurable: true,
      });
      for (const [k, v] of Object.entries(savedEnv)) {
        if (v === undefined) delete process.env[k];
        else process.env[k] = v;
      }
    }
  });
});

describe('ui/line-reader', () => {
  test('decodes split UTF-8 and CRLF, handles close/ended streams, and detaches listeners on stream error', async () => {
    const inp = new PassThrough();
    const out = new PassThrough();
    const prompts: string[] = [];
    out.on('data', (c) => prompts.push(String(c)));
    const reader = createLineQueueReader(inp, out);
    inp.write(Buffer.from([0xe4, 0xb8]));
    inp.write(Buffer.from([0xad, 0x0d]));
    inp.write(Buffer.from('\nnext'));
    inp.end();
    expect(await reader.question('> ')).toBe('中');
    expect(await reader.question()).toBe('next');
    expect(await reader.question()).toBeNull();
    expect(prompts.join('')).toBe('> ');
    reader.close();

    const inp2 = new PassThrough();
    const r2 = createLineQueueReader(inp2, out);
    const pending = r2.question('ask: ');
    r2.close();
    expect(await pending).toBeNull();

    const inp3 = new PassThrough();
    inp3.end();
    inp3.resume();
    await new Promise((r) => setTimeout(r, 10));
    const r3 = createLineQueueReader(inp3, out);
    expect(await r3.question()).toBeNull();
    r3.close();

    const fake = Object.assign(new EventEmitter(), {
      resume() {},
      pause() {},
      readableEnded: false,
      destroyed: false,
    });
    const r4 = createLineQueueReader(
      fake as unknown as Readable,
      { write: () => true } as unknown as Writable,
    );
    const waitErr = r4.question();
    fake.emit('error', new Error('io'));
    expect(await waitErr).toBeNull();
    expect(fake.listenerCount('data')).toBe(0);
    fake.emit('data', 'ghost\n');
    expect(await r4.question()).toBeNull();
  });

  test('resolves null cleanly on real OS SIGINT while awaiting open stdin pipe', async () => {
    if (process.platform === 'win32') return;
    const childCode = [
      `import { readNonInteractiveLine, closeSharedLineReader } from '${new URL('./ui/line-reader.ts', import.meta.url).href}';`,
      'const p = readNonInteractiveLine();',
      'setTimeout(() => process.stdout.write("READY\\n"), 20);',
      'const v = await p;',
      'closeSharedLineReader();',
      'process.stdout.write("RES=" + String(v));',
    ].join('\n');

    const res = await new Promise<{
      code: number | null;
      signal: string | null;
      stdout: string;
    }>((resolve, reject) => {
      const child = spawn(process.execPath, ['-e', childCode], {
        stdio: ['pipe', 'pipe', 'pipe'],
      });
      let outBuf = '';
      let sent = false;
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        reject(new Error('SIGINT child timed out'));
      }, 15_000);
      child.stdout.on('data', (chunk) => {
        outBuf += String(chunk);
        if (!sent && outBuf.includes('READY')) {
          sent = true;
          child.kill('SIGINT');
        }
      });
      child.once('close', (code, signal) => {
        clearTimeout(timer);
        resolve({ code, signal, stdout: outBuf });
      });
    });

    expect(res.code).toBe(0);
    expect(res.signal).toBeNull();
    expect(res.stdout).toContain('RES=null');
  }, 20_000);
});

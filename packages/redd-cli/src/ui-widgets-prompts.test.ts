import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { stderr, stdin, stdout } from 'node:process';

import { setReddLocale } from './i18n.ts';
import { displayWidth } from './ui/ansi.ts';
import {
  PromptCancelledError,
  askConfirm,
  isPromptCancelledError,
  selectOption,
  tokenizeKeyStream,
} from './ui/prompts.ts';
import { withRawModeSession } from './ui/raw-session.ts';
import { askText } from './ui/text-input.ts';
import {
  drawBox,
  formatBoxLines,
  formatFormulaCardLines,
  formatKVLines,
  formatSummaryCardLines,
  printAlert,
  printCompletedRow,
  printFormulaCard,
  printHeader,
  printKV,
  printSection,
  printSubGroup,
  printSummaryCard,
} from './ui/widgets.ts';

const ESC = String.fromCharCode(0x1b);
const BEL = String.fromCharCode(0x07);
const hasEvilControl = (text: string): boolean =>
  text.includes(ESC) || text.includes(BEL) || text.includes('\u202e');

const emitCtrlC = (): void => {
  stdin.emit('data', Buffer.from('\u0003'));
};

const withMockTty = async (fn: () => Promise<void>): Promise<void> => {
  const origInTTY = stdin.isTTY;
  const origOutTTY = stdout.isTTY;
  const origWrite = stdout.write.bind(stdout);
  const origResume = stdin.resume.bind(stdin);
  const origPause = stdin.pause.bind(stdin);
  const origLog = console.log;
  const origTerm = process.env.TERM;
  const origNoColor = process.env.NO_COLOR;
  process.env.TERM = 'xterm-256color';
  process.env.NO_COLOR = '1';
  Object.defineProperty(stdin, 'isTTY', { value: true, configurable: true });
  Object.defineProperty(stdout, 'isTTY', { value: true, configurable: true });
  (stdout as { write: typeof stdout.write }).write = (() =>
    true) as typeof stdout.write;
  (stdin as { resume: typeof stdin.resume }).resume = (() =>
    stdin) as typeof stdin.resume;
  (stdin as { pause: typeof stdin.pause }).pause = (() =>
    stdin) as typeof stdin.pause;
  console.log = () => {};
  try {
    await fn();
  } finally {
    console.log = origLog;
    (stdout as { write: typeof stdout.write }).write = origWrite;
    (stdin as { resume: typeof stdin.resume }).resume = origResume;
    (stdin as { pause: typeof stdin.pause }).pause = origPause;
    Object.defineProperty(stdin, 'isTTY', {
      value: origInTTY,
      configurable: true,
    });
    Object.defineProperty(stdout, 'isTTY', {
      value: origOutTTY,
      configurable: true,
    });
    if (origTerm === undefined) delete process.env.TERM;
    else process.env.TERM = origTerm;
    if (origNoColor === undefined) delete process.env.NO_COLOR;
    else process.env.NO_COLOR = origNoColor;
  }
};

describe('ui/widgets sanitization, narrow layout, and dual-stream alerts', () => {
  test('sanitizes ANSI/control/bidi in KV and formula cards and clamps narrow box headers', () => {
    const prevNoColor = process.env.NO_COLOR;
    process.env.NO_COLOR = '1';
    const evil = `${ESC}[31mRED${ESC}[0m\u202e\x07boom`;
    try {
      const kv = formatKVLines([['Key', evil]], 4, 60).join('\n');
      expect(hasEvilControl(kv)).toBe(false);
      expect(kv).toContain('RED');

      const formula = formatFormulaCardLines(
        '2C / 4G',
        [
          {
            key: 'maxmemory',
            label: 'Max Mem',
            value: '2048mb',
            formula: evil,
            plainReason: evil,
          },
        ],
        28,
      ).join('\n');
      expect(hasEvilControl(formula)).toBe(false);

      const narrowWithSub = formatBoxLines(
        'Very Long Title Exceeding Narrow Box Width',
        'Long Subtitle Too',
        ['ok'],
        0,
        24,
      );
      expect(Math.max(...narrowWithSub.map(displayWidth))).toBeLessThanOrEqual(
        24,
      );

      const narrowNoSub = formatBoxLines(
        'Very Long Title Without Subtitle At All',
        undefined,
        ['line1\nvery long body line exceeding inner width'],
        0,
        24,
      );
      expect(Math.max(...narrowNoSub.map(displayWidth))).toBeLessThanOrEqual(
        24,
      );

      const summary = formatSummaryCardLines(
        'Summary',
        'fp',
        [['Path', evil]],
        32,
      ).join('\n');
      expect(hasEvilControl(summary)).toBe(false);
    } finally {
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
    }
  });

  test('renders header, section tracks, subgroups, KV, boxes, and dual-stream printAlert cleanly', () => {
    const prevNoColor = process.env.NO_COLOR;
    process.env.NO_COLOR = '1';
    const logs: string[] = [];
    const outChunks: string[] = [];
    const errChunks: string[] = [];
    const origLog = console.log;
    const origOut = stdout.write.bind(stdout);
    const origErr = stderr.write.bind(stderr);
    console.log = (...a: unknown[]) => {
      logs.push(a.map(String).join(' '));
    };
    (stdout as { write: typeof stdout.write }).write = ((c: unknown) => {
      outChunks.push(String(c));
      return true;
    }) as typeof stdout.write;
    (stderr as { write: typeof stderr.write }).write = ((c: unknown) => {
      errChunks.push(String(c));
      return true;
    }) as typeof stderr.write;
    try {
      setReddLocale('en');
      printHeader('Sub', `Lead ${ESC}[31mred${ESC}[0m`);
      printSection('3 / 4', 'Title', 'Subtitle text');
      printSection('intro', 'Custom Track');
      printSubGroup('Group', false);
      printCompletedRow('Key', 'Value');
      printKV([['K', 'V']]);
      drawBox('Box', undefined, ['body']);
      printFormulaCard('1C / 2G', [
        {
          key: 'k',
          label: 'L',
          value: '1',
          formula: 'f',
          plainReason: 'reason',
        },
      ]);
      printSummaryCard('Done', 'fp', [['A', 'B']]);
      printAlert('ok', 'good');
      printAlert('warn', 'careful');
      printAlert('err', `bad ${ESC}[31mboom${ESC}[0m`);
      printAlert('warn', 'to-stderr', 'stderr');
      expect(logs.join('\n').includes(ESC)).toBe(false);
      expect(outChunks.join('')).toContain('good');
      expect(outChunks.join('')).toContain('careful');
      expect(errChunks.join('')).toContain('bad boom');
      expect(errChunks.join('')).toContain('to-stderr');
      expect(errChunks.join('').includes(ESC)).toBe(false);
    } finally {
      console.log = origLog;
      (stdout as { write: typeof stdout.write }).write = origOut;
      (stderr as { write: typeof stderr.write }).write = origErr;
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
    }
  });
});

describe('ui/raw-session, prompts, and text-input', () => {
  test('tokenizeKeyStream preserves Ctrl+C/Ctrl+D/Enter after ESC and decodes CSI/SS3/Alt/emoji', () => {
    expect(tokenizeKeyStream(`${ESC}\u0003`)).toEqual([ESC, '\u0003']);
    expect(tokenizeKeyStream(`${ESC}\u0004`)).toEqual([ESC, '\u0004']);
    expect(tokenizeKeyStream(`${ESC}\r\n`)).toEqual([ESC, '\r']);
    expect(tokenizeKeyStream(`${ESC}[A${ESC}OB${ESC}b${ESC}🚀`)).toEqual([
      `${ESC}[A`,
      `${ESC}OB`,
      `${ESC}b`,
      `${ESC}🚀`,
    ]);
    expect(tokenizeKeyStream(`a${ESC}`)).toEqual(['a', ESC]);
    expect(isPromptCancelledError(new PromptCancelledError())).toBe(true);
    expect(isPromptCancelledError({ name: 'PromptCancelledError' })).toBe(true);
    expect(isPromptCancelledError(new Error('other'))).toBe(false);
  });

  test('drives interactive selectOption, askConfirm, askText, and withRawModeSession cleanly', async () => {
    await withMockTty(async () => {
      const emptyAbort = setTimeout(emitCtrlC, 40);
      try {
        await expect(
          selectOption({ label: 'Empty', options: [] }),
        ).rejects.toThrow(RangeError);
      } finally {
        clearTimeout(emptyAbort);
      }

      const selP = selectOption({
        label: 'Topology',
        subtitle: 'Choose one',
        defaultIndex: 99,
        options: [
          { label: 'Single', badge: 'Rec', hint: '1 host', value: 'single' },
          { label: 'Sentinel', value: 'sentinel' },
        ],
      });
      stdin.emit('data', Buffer.from(`${ESC}[A${ESC}[B12\r`, 'utf8'));
      expect(await selP).toBe('sentinel');

      const confP = askConfirm({
        label: 'Proceed?',
        hint: 'Confirm action',
        defaultYes: true,
      });
      stdin.emit('data', Buffer.from(' n y\t\r', 'utf8'));
      expect(await confP).toBe(false);

      const textP = askText({
        label: 'Name',
        hint: 'Enter name',
        defaultVal: 'cache',
        validate: (v) => (v.length >= 2 ? null : 'too short'),
      });
      stdin.emit(
        'data',
        Buffer.from(`\t${ESC}[D${ESC}[C\u0001\u0005\u0015a\r`, 'utf8'),
      );
      stdin.emit(
        'data',
        Buffer.from(`\u0015x\u009byz\u007f${ESC}[D${ESC}[3~b\r`, 'utf8'),
      );
      expect(await textP).toBe('xb');

      let cancelledImmediately = false;
      const cancelP = withRawModeSession<string>({
        onResize: () => {},
        onKeys: () => {},
        onAfterCancel: () => {
          cancelledImmediately = true;
        },
      });
      const fallbackAbort = setTimeout(emitCtrlC, 40);
      try {
        stdin.emit('data', `${ESC}\u0003`);
        expect(cancelledImmediately).toBe(true);
        await expect(cancelP).rejects.toBeInstanceOf(PromptCancelledError);
      } finally {
        clearTimeout(fallbackAbort);
      }
    });
  });

  test('non-interactive selectOption, askConfirm, and askText retry invalid input and sanitize ANSI', () => {
    const promptsUrl = new URL('./ui/prompts.ts', import.meta.url).href;
    const textUrl = new URL('./ui/text-input.ts', import.meta.url).href;
    const readerUrl = new URL('./ui/line-reader.ts', import.meta.url).href;
    const code = [
      `import { selectOption, askConfirm } from '${promptsUrl}';`,
      `import { askText } from '${textUrl}';`,
      `import { closeSharedLineReader } from '${readerUrl}';`,
      `const s = await selectOption({ label: 'Pick', options: [{ label: 'A', value: 'a' }, { label: 'B', value: 'b' }] });`,
      `const c = await askConfirm({ label: 'Ok?', defaultYes: false });`,
      `const t = await askText({ label: 'Port', defaultVal: '6479', validate: (v) => v === 'bad' ? 'no' : null });`,
      'closeSharedLineReader();',
      'console.log(JSON.stringify({ s, c, t }));',
    ].join('\n');

    const res = spawnSync(process.execPath, ['-e', code], {
      encoding: 'utf8',
      env: { ...process.env, NO_COLOR: '1', TERM: 'dumb' },
      input: `${ESC}[31m99\n2\nmaybe\nyes\nbad\n\n`,
      stdio: ['pipe', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    expect(res.status).toBe(0);
    expect(res.stdout.includes(ESC)).toBe(false);
    expect(res.stdout).toContain('{"s":"b","c":true,"t":"6479"}');
  }, 20_000);
});

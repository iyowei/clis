/**
 * 单行文本输入框 (`askText`), 供 `wizard.ts` 与 `wizard-steps.ts` 调用。
 */
import { stdout } from 'node:process';

import { rt } from '../i18n.ts';
import {
  countPhysicalLines,
  currentTheme,
  displayWidth,
  eraseBlock,
  getBoxWidth,
  getTermCols,
  hideCursor,
  isInteractive,
  paintSurface,
  palette,
  showAppleBarCursor,
  truncateDisplay,
  wrapMultiline,
} from './ansi.ts';
import { readNonInteractiveLine } from './line-reader.ts';
import { PromptCancelledError, withRawModeSession } from './raw-session.ts';
import { printCompletedRow } from './widgets.ts';

export interface AskTextConfig {
  label: string;
  summaryLabel?: string;
  hint?: string;
  placeholder?: string;
  defaultVal?: string;
  emptySummary?: string;
  validate?: (v: string) => string | null;
}

interface TextEditBuffer {
  chars: string[];
  cursor: number;
}

const LEFT_KEYS = new Set(['\x1b[D', '\x1bOD']);
const RIGHT_KEYS = new Set(['\x1b[C', '\x1bOC']);
const HOME_KEYS = new Set(['\u0001', '\x1b[H', '\x1bOH', '\x1b[1~']);
const END_KEYS = new Set(['\u0005', '\x1b[F', '\x1bOF', '\x1b[4~']);

const mutateTextBuffer = (
  buf: TextEditBuffer,
  key: string,
  defaultVal: string,
): void => {
  if (
    (key === '\t' || RIGHT_KEYS.has(key)) &&
    buf.chars.length === 0 &&
    defaultVal
  ) {
    buf.chars = [...defaultVal];
    buf.cursor = buf.chars.length;
    return;
  }
  if (LEFT_KEYS.has(key)) {
    buf.cursor = Math.max(0, buf.cursor - 1);
    return;
  }
  if (RIGHT_KEYS.has(key)) {
    buf.cursor = Math.min(buf.chars.length, buf.cursor + 1);
    return;
  }
  if (HOME_KEYS.has(key)) {
    buf.cursor = 0;
    return;
  }
  if (END_KEYS.has(key)) {
    buf.cursor = buf.chars.length;
    return;
  }
  if (key === '\u0015') {
    buf.chars = [];
    buf.cursor = 0;
    return;
  }
  if (key === '\u007f' || key === '\b') {
    if (buf.cursor > 0) {
      buf.chars.splice(buf.cursor - 1, 1);
      buf.cursor -= 1;
    }
    return;
  }
  if (key === '\x1b[3~') {
    if (buf.cursor < buf.chars.length) {
      buf.chars.splice(buf.cursor, 1);
    }
    return;
  }
  if (key.startsWith('\x1b')) return;

  const code = key.codePointAt(0) ?? 0;
  if (code >= 32 && code !== 127 && !(code >= 0x80 && code <= 0x9f)) {
    buf.chars.splice(buf.cursor, 0, key);
    buf.cursor += 1;
  }
};

const pickPromptGlyph = (
  hasError: boolean,
  hasInput: boolean,
  isLiveValid: boolean,
): string => {
  if (hasError) return palette.red('❯', true);
  if (hasInput && isLiveValid) return palette.green('❯', true);
  return palette.blue('❯', true);
};

const buildTextFooter = (
  hasInput: boolean,
  hasDefault: boolean,
  cardW: number,
): string => {
  const parts: string[] = [];
  if (!hasInput && hasDefault) {
    parts.push(
      `${palette.keycap('Enter')} ${palette.dim(rt('采用默认值', 'Use Default'))}`,
    );
    if (cardW >= 58) {
      parts.push(
        `${palette.keycap('Tab')} ${palette.dim(rt('填入并修改默认值', 'Edit Default'))}`,
      );
    }
  } else if (!hasInput) {
    parts.push(
      `${palette.keycap('Enter')} ${palette.dim(rt('留空跳过', 'Skip'))}`,
    );
  } else {
    parts.push(
      `${palette.keycap('Enter')} ${palette.dim(rt('确认输入', 'Confirm'))}`,
    );
    if (cardW >= 58) {
      parts.push(
        `${palette.keycap('Ctrl+U')} ${palette.dim(rt('清空重填', 'Clear'))}`,
      );
    }
  }
  return `    ${parts.join('   ')}`;
};

const askTextNonInteractive = async (cfg: AskTextConfig): Promise<string> => {
  const {
    label,
    summaryLabel,
    defaultVal = '',
    emptySummary = rt('未填写 (使用默认设置)', 'Empty (using default)'),
    validate,
  } = cfg;
  const summaryKey = summaryLabel ?? label;
  for (;;) {
    const defText = defaultVal
      ? rt(` [默认: ${defaultVal}]`, ` [default: ${defaultVal}]`)
      : '';
    const raw = await readNonInteractiveLine(`    ${label}${defText}: `);
    if (raw === null) {
      throw new PromptCancelledError(
        rt(
          '输入流已关闭, 已取消配置向导',
          'Input stream closed; wizard cancelled',
        ),
      );
    }
    const val = raw.trim() || defaultVal;
    const err = validate ? validate(val) : null;
    if (!err) {
      printCompletedRow(summaryKey, val || emptySummary);
      return val;
    }
    console.log(`    ${palette.red(`✕ ${err}`)}`);
  }
};

export const askText = async (cfg: AskTextConfig): Promise<string> => {
  if (!isInteractive()) return await askTextNonInteractive(cfg);

  const {
    label,
    summaryLabel,
    hint,
    placeholder,
    defaultVal = '',
    emptySummary = rt('未填写 (使用默认设置)', 'Empty (using default)'),
    validate,
  } = cfg;
  const summaryKey = summaryLabel ?? label;

  const editBuf: TextEditBuffer = { chars: [], cursor: 0 };
  let errorMsg: string | null = null;
  let renderedLines = 0;
  let cursorUpFromBottom = 0;

  const moveCursorToBottom = (): void => {
    if (cursorUpFromBottom > 0) {
      stdout.write(`\x1b[${cursorUpFromBottom}B\r`);
      cursorUpFromBottom = 0;
    } else {
      stdout.write('\r');
    }
  };

  const render = (): void => {
    hideCursor();
    moveCursorToBottom();
    if (renderedLines > 0) eraseBlock(renderedLines);

    const termCols = getTermCols();
    const cardW = Math.max(16, getBoxWidth() - 4);
    const outLines: string[] = [];

    const labelLines = wrapMultiline(label, Math.max(12, cardW - 4));
    outLines.push(
      `    ${palette.blue('▸', true)}  ${palette.title(labelLines[0] ?? '')}`,
    );
    for (let i = 1; i < labelLines.length; i += 1) {
      outLines.push(`       ${palette.title(labelLines[i]!)}`);
    }
    if (hint) {
      for (const hl of wrapMultiline(hint, Math.max(12, cardW - 4))) {
        outLines.push(`       ${palette.muted(hl)}`);
      }
    }

    const currentStr = editBuf.chars.join('');
    const effectiveCandidate = currentStr.trim() || defaultVal;
    const isLiveValid = validate ? validate(effectiveCandidate) === null : true;
    const promptGlyph = pickPromptGlyph(
      Boolean(errorMsg),
      currentStr.length > 0,
      isLiveValid,
    );

    const fieldInnerBudget = Math.max(10, cardW - 6);
    let fieldContent: string;
    let cursorColumn1Based: number;

    if (currentStr.length === 0) {
      const ghostRaw =
        defaultVal ||
        placeholder ||
        rt('可留空, 直接按回车跳过', 'Optional, press Enter to skip');
      const ghostClipped = truncateDisplay(ghostRaw, fieldInnerBudget);
      fieldContent = `  ${promptGlyph}  ${palette.dim(ghostClipped)}`;
      cursorColumn1Based = Math.min(termCols, 10);
    } else {
      let visBefore = editBuf.chars.slice(0, editBuf.cursor).join('');
      const after = editBuf.chars.slice(editBuf.cursor).join('');
      while (
        displayWidth(visBefore) > fieldInnerBudget - 2 &&
        visBefore.length > 1
      ) {
        visBefore = [...visBefore].slice(1).join('');
      }
      const remainW = Math.max(0, fieldInnerBudget - displayWidth(visBefore));
      const visAfter = truncateDisplay(after, remainW);
      fieldContent = `  ${promptGlyph}  ${palette.primary(`${visBefore}${visAfter}`)}`;
      cursorColumn1Based = Math.min(termCols, 10 + displayWidth(visBefore));
    }

    const inputRowIndex = outLines.length;
    outLines.push(
      `    ${paintSurface(fieldContent, cardW, currentTheme().inputBg)}`,
    );

    if (errorMsg) {
      for (const el of wrapMultiline(errorMsg, Math.max(12, cardW - 6))) {
        outLines.push(`       ${palette.red(`✕ ${el}`)}`);
      }
    }

    outLines.push(
      buildTextFooter(currentStr.length > 0, Boolean(defaultVal), cardW),
    );

    stdout.write(outLines.map((l) => `\x1b[2K${l}\n`).join(''));
    renderedLines = countPhysicalLines(outLines, termCols);

    cursorUpFromBottom = countPhysicalLines(
      outLines.slice(inputRowIndex),
      termCols,
    );
    stdout.write(`\x1b[${cursorUpFromBottom}A\x1b[${cursorColumn1Based}G`);
    showAppleBarCursor();
  };

  render();

  return await withRawModeSession<string>({
    onResize: () => {
      moveCursorToBottom();
      renderedLines = 0;
      stdout.write('\r\x1b[0J');
      render();
    },
    onBeforeClose: () => {
      moveCursorToBottom();
    },
    onAfterCancel: () => {
      moveCursorToBottom();
      eraseBlock(renderedLines);
    },
    onKeys: (keys, controls) => {
      let dirty = false;
      for (const s of keys) {
        if (s === '\r' || s === '\n') {
          if (dirty) {
            render();
            dirty = false;
          }
          const finalVal = editBuf.chars.join('').trim() || defaultVal;
          const err = validate ? validate(finalVal) : null;
          moveCursorToBottom();
          if (!err) {
            controls.finish(finalVal, () => {
              eraseBlock(renderedLines);
              printCompletedRow(summaryKey, finalVal || emptySummary);
            });
            return;
          }
          errorMsg = err;
          render();
          return;
        }
        dirty = true;
        errorMsg = null;
        mutateTextBuffer(editBuf, s, defaultVal);
      }
      if (dirty) render();
    },
  });
};

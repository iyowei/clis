/**
 * `@iyowei/tty-color` 单元测试: 覆盖 NO_COLOR/TERM=dumb 降级、双通道独立 TTY 判定、
 * TrueColor/256 色探测、明暗背景检测与 SGR/RGB/256 样式渲染。
 */
import { describe, expect, test } from 'bun:test';

import {
  detectColorChannels,
  detectLightTerminal,
  isColorAllowedByEnv,
  isLightBackgroundEnv,
  isTrueColorEnv,
  paintFg,
  paintFgOnBg,
  paintSgr,
  resolveColorChannels,
  supportsStreamColor,
  supportsTrueColor,
} from './index.ts';

describe('纯核色彩能力判定', () => {
  test('遵循 NO_COLOR 与 TERM=dumb 约束并按通道隔离 TTY', () => {
    expect(isColorAllowedByEnv({})).toBe(true);
    expect(isColorAllowedByEnv({ NO_COLOR: '1' })).toBe(false);
    expect(isColorAllowedByEnv({ TERM: 'dumb' })).toBe(false);
    expect(isColorAllowedByEnv({ TERM: 'DUMB' })).toBe(false);
    expect(isColorAllowedByEnv({ TERM: 'xterm-256color' })).toBe(true);

    expect(resolveColorChannels({}, { stdout: true, stderr: false })).toEqual({
      stdout: true,
      stderr: false,
    });
    expect(
      resolveColorChannels({ NO_COLOR: '1' }, { stdout: true, stderr: true }),
    ).toEqual({ stdout: false, stderr: false });
  });

  test('TrueColor 探测兼容 WT_SESSION / COLORTERM / 主流现代终端并排除 Apple_Terminal', () => {
    expect(isTrueColorEnv({ TERM_PROGRAM: 'Apple_Terminal' })).toBe(false);
    expect(isTrueColorEnv({ WT_SESSION: 'abc' })).toBe(true);
    expect(isTrueColorEnv({ COLORTERM: 'truecolor' })).toBe(true);
    expect(isTrueColorEnv({ COLORTERM: '24bit' })).toBe(true);
    expect(isTrueColorEnv({ TERM_PROGRAM: 'iTerm.app' })).toBe(true);
    expect(isTrueColorEnv({ TERM_PROGRAM: 'ghostty' })).toBe(true);
    expect(isTrueColorEnv({ TERM_PROGRAM: 'WezTerm' })).toBe(true);
    expect(isTrueColorEnv({ TERM_PROGRAM: 'vscode' })).toBe(true);
    expect(isTrueColorEnv({})).toBe(false);
  });

  test('浅色背景判定优先显式主题覆盖并支持标准 COLORFGBG', () => {
    expect(isLightBackgroundEnv({ COLORFGBG: '0;15' })).toBe(true);
    expect(isLightBackgroundEnv({ COLORFGBG: '15;0' })).toBe(false);
    expect(isLightBackgroundEnv({ COLORFGBG: '15;8' })).toBe(false);
    expect(isLightBackgroundEnv({ COLORFGBG: '15;0' }, 'light')).toBe(true);
    expect(isLightBackgroundEnv({ COLORFGBG: '0;15' }, 'dark')).toBe(false);
    expect(isLightBackgroundEnv({})).toBe(false);
  });
});

describe('ANSI SGR / TrueColor / 256 色渲染', () => {
  test('paintSgr 在 enabled=false 或空串时严格零 ANSI', () => {
    expect(paintSgr('ok', '1;32', false)).toBe('ok');
    expect(paintSgr('', '1;32', true)).toBe('');
    expect(paintSgr('ok', '1;32', true)).toBe('\u001b[1;32mok\u001b[0m');
  });

  test('paintFg 与 paintFgOnBg 按 trueColor 切换 24-bit RGB 或 256 色回退', () => {
    const blue = ['10;132;255', '39'] as const;
    const white = ['255;255;255', '255'] as const;
    expect(paintFg(blue, 'tag', false, true, true)).toBe('tag');
    expect(paintFg(blue, '', true, true, false)).toBe('');
    expect(paintFg(blue, 'tag', true, true, false)).toBe(
      '\u001b[38;2;10;132;255mtag\u001b[0m',
    );
    expect(paintFg(blue, 'tag', true, false, true)).toBe(
      '\u001b[1;38;5;39mtag\u001b[0m',
    );
    expect(paintFgOnBg(white, blue, ' badge ', true, true, true)).toBe(
      '\u001b[1;38;2;255;255;255;48;2;10;132;255m badge \u001b[0m',
    );
    expect(paintFgOnBg(white, blue, ' badge ', true, false, false)).toBe(
      '\u001b[38;5;255;48;5;39m badge \u001b[0m',
    );
    expect(paintFgOnBg(white, blue, ' badge ', false, true, true)).toBe(
      ' badge ',
    );
  });
});

describe('宿主探测适配层', () => {
  test('支持显式注入 env 与 stream / tty 标志进行无副作用检测', () => {
    expect(supportsStreamColor({ isTTY: true }, {})).toBe(true);
    expect(supportsStreamColor({ isTTY: false }, {})).toBe(false);
    expect(supportsStreamColor({ isTTY: true }, { NO_COLOR: '1' })).toBe(false);
    expect(
      detectColorChannels(
        { TERM: 'xterm-256color' },
        { stdout: true, stderr: false },
      ),
    ).toEqual({ stdout: true, stderr: false });
    expect(supportsTrueColor({ COLORTERM: 'truecolor' })).toBe(true);
    expect(
      detectLightTerminal({
        env: { COLORFGBG: '0;15' },
        explicitTheme: 'dark',
      }),
    ).toBe(false);
  });
});

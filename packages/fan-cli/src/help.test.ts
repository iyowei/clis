/**
 * `help.ts` 单元测试: 覆盖全部子命令/选项、无 ANSI 降级等价性及全分段精确垂直左对齐。
 */
import { describe, expect, test } from 'bun:test';

import { HELP_DESC_COL, displayWidth, helpText } from './help.ts';

const ANSI_CSI_RE = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');

function stripAnsi(text: string): string {
  return text.replace(ANSI_CSI_RE, '');
}

describe('helpText', () => {
  test('包含全部子命令与选项, 且无颜色版与去色版逐字等价', () => {
    const plain = helpText(false);
    const colored = helpText(true);

    expect(plain).not.toContain('\u001B');
    expect(stripAnsi(colored)).toBe(plain);
    // 主次层级: 一级章节粗蓝高亮, 二级说明统一灰色压暗
    expect(colored).toContain('\u001b[1;34m用法\u001b[0m');
    expect(colored).toContain(
      '\u001b[2m查看风扇当前转速、范围与控制模式 (默认动作)\u001b[0m',
    );
    expect(colored).toContain(
      '\u001b[2m成功 (含全部子命令、-V/--version 与 -h/--help)\u001b[0m',
    );
    for (const token of [
      'status',
      'set',
      'max',
      'min',
      'auto',
      'boost',
      'apply',
      'persist',
      'install',
      'uninstall',
      'update',
      '--fan',
      '--fixed',
      '--once',
      '--no-save',
      '--json',
      '--watch',
      '-w',
      '-V, --version',
      '-h, --help',
      '--check',
      'fan set 3000',
      'fan set 60%',
      'https://github.com/iyowei/clis/tree/main/packages/fan-cli',
    ]) {
      expect(plain).toContain(token);
    }
  });

  test('所有分段的右侧说明严格对齐到同一视觉列线', () => {
    const plain = helpText(false);
    const lines = plain.split('\n');
    const alignedSections = new Set([
      '子命令',
      '选项',
      '示例',
      '环境与持久化',
      '退出码',
    ]);

    let currentSection = '';
    const columnsSeen = new Set<number>();

    for (const line of lines) {
      const heading = line.trim();
      if (/^  \S/.test(line)) {
        currentSection = heading;
        continue;
      }
      if (!alignedSections.has(currentSection) || heading === '') continue;

      const match = /^(    .+?)( {2,})(\S.*)$/.exec(line);
      expect(match, `未匹配到两栏结构: ${line}`).not.toBeNull();
      const leftPlusIndent = match![1]!;
      const gap = match![2]!;
      const leftWidth = displayWidth(leftPlusIndent.slice(4));
      const descStartCol = leftWidth + gap.length;
      expect(descStartCol).toBe(HELP_DESC_COL);
      columnsSeen.add(descStartCol);
    }

    expect(columnsSeen.size).toBe(1);
    expect([...columnsSeen][0]).toBe(HELP_DESC_COL);
  });

  test('英文 helpText 去色等价且分段右侧说明严格对齐到同一视觉列线', () => {
    const plain = helpText(false, 'en');
    const colored = helpText(true, 'en');
    expect(plain).not.toContain('\u001B');
    expect(stripAnsi(colored)).toBe(plain);
    expect(colored).toContain('\u001b[1;34mUsage\u001b[0m');
    expect(colored).toContain(
      '\u001b[2mShow live fan speeds, ranges, and mode (default)\u001b[0m',
    );
    expect(plain).toContain(
      'https://github.com/iyowei/clis/tree/main/packages/fan-cli',
    );

    const alignedSections = new Set([
      'Commands',
      'Options',
      'Examples',
      'Persistence & Safety',
      'Exit Codes',
    ]);
    let currentSection = '';
    const columnsSeen = new Set<number>();
    for (const line of plain.split('\n')) {
      const heading = line.trim();
      if (/^  \S/.test(line)) {
        currentSection = heading;
        continue;
      }
      if (!alignedSections.has(currentSection) || heading === '') continue;
      const match = /^(    .+?)( {2,})(\S.*)$/.exec(line);
      expect(match, `未匹配到英文两栏结构: ${line}`).not.toBeNull();
      const leftWidth = displayWidth(match![1]!.slice(4));
      columnsSeen.add(leftWidth + match![2]!.length);
    }
    expect(columnsSeen.size).toBe(1);
  });

  test('全部子命令专项与主 helpText 在中英文下严格 <= 80 显示列且去色等价', () => {
    for (const locale of ['zh', 'en'] as const) {
      for (const line of helpText(false, locale).split('\n')) {
        expect(displayWidth(line), `主帮助超宽: ${line}`).toBeLessThanOrEqual(
          80,
        );
      }
      for (const sub of [
        'status',
        'set',
        'max',
        'min',
        'auto',
        'boost',
        'apply',
        'persist',
      ] as const) {
        const plain = helpText(false, locale, sub);
        const colored = helpText(true, locale, sub);
        expect(plain).not.toContain('\u001B');
        expect(stripAnsi(colored)).toBe(plain);
        expect(plain).toContain(`FAN ${sub.toUpperCase()}`);
        for (const line of plain.split('\n')) {
          expect(
            displayWidth(line),
            `${sub}/${locale} 超宽: ${line}`,
          ).toBeLessThanOrEqual(80);
        }
      }
    }
    expect(helpText(false, 'zh', 'persist')).toContain('com.iyowei.fan.plist');
    expect(helpText(false, 'zh', 'persist')).toContain('state.json');
    expect(helpText(false, 'zh', 'set')).toContain('0%');
    expect(helpText(false, 'zh', 'status')).not.toContain('  子命令\n');
    for (const sub of ['min', 'max', 'auto'] as const) {
      expect(helpText(false, 'en', sub)).toContain('--lang');
      expect(helpText(false, 'zh', sub)).toContain('--lang');
    }
  });
});

/**
 * `@iyowei/watermark-cli` 参数语法单测 (零 IO)。
 */
import { describe, expect, test } from 'bun:test';

import { parseArgs, parsePositionText, parseStrictNumber } from './args.ts';

function ok(argv: string[]) {
  const res = parseArgs(argv, 'en');
  if (!res.ok) throw new Error(res.message);
  return res.options;
}

function fail(argv: string[]): string {
  const res = parseArgs(argv, 'en');
  if (res.ok) throw new Error('expected failure');
  return res.message;
}

describe('parseArgs', () => {
  test('完整长短选项', () => {
    const o = ok([
      'm.png',
      'p.png',
      '-s',
      '0.3',
      '-O',
      '0.8',
      '-p',
      'center',
      '-g',
      '18',
      '-q',
      '80',
      '-o',
      'out/',
    ]);
    expect(o).toMatchObject({
      positional: ['m.png', 'p.png'],
      scale: 0.3,
      opacity: 0.8,
      position: 'center',
      gap: 18,
      quality: 80,
      out: 'out/',
    });
  });

  test('长选项 = 形式与短选项紧贴值', () => {
    const o = ok([
      '--scale=0.5',
      '--opacity=1',
      '--position=top-left',
      '--gap=0',
      '--out=x.png',
      '-q75',
      '-s=2',
    ]);
    expect(o).toMatchObject({
      scale: 2,
      opacity: 1,
      position: 'top-left',
      gap: 0,
      out: 'x.png',
      quality: 75,
    });
  });

  test('选项可穿插在位置参数之间; 后者覆盖前者', () => {
    const o = ok(['m', '-s', '1', 'p', '-s', '2']);
    expect(o.positional).toEqual(['m', 'p']);
    expect(o.scale).toBe(2);
  });

  test('-- 之后全部按位置参数 (含 - 开头文件名)', () => {
    const o = ok(['--', '-m.png', '--p.png']);
    expect(o.positional).toEqual(['-m.png', '--p.png']);
  });

  test('单独的 - 视为位置参数 (不当作旗标)', () => {
    expect(ok(['-', 'x']).positional).toEqual(['-', 'x']);
  });

  test('坐标位置含负值与空白', () => {
    expect(ok(['-p', '-10,20']).position).toEqual({ x: -10, y: 20 });
    expect(ok(['-p', ' 5.5 , -3 ']).position).toEqual({ x: 5.5, y: -3 });
    for (const [raw, want] of [
      ['1e3,2', { x: 1000, y: 2 }],
      ['.5,1', { x: 0.5, y: 1 }],
      ['5.,1', { x: 5, y: 1 }],
      ['+5,5', { x: 5, y: 5 }],
      ['-1e1,-.5', { x: -10, y: -0.5 }],
    ] as const) {
      expect(parsePositionText(raw)).toEqual(want);
    }
    expect(parsePositionText('0x10,1') as string).toBe('0x10,1');
    expect(parsePositionText('center')).toBe('center');
    expect(parsePositionText('1,2,3') as string).toBe('1,2,3');
  });

  test('help / version 旗标', () => {
    expect(ok(['-h']).help).toBe(true);
    expect(ok(['--help']).help).toBe(true);
    expect(ok(['-V']).version).toBe(true);
    expect(ok(['--version']).version).toBe(true);
  });

  test('错误: 未知 / 缺值 / 非数值 / 空 out', () => {
    expect(fail(['--bogus'])).toBe('Unknown argument: --bogus');
    expect(fail(['-x'])).toBe('Unknown argument: -x');
    expect(fail(['-hV'])).toContain('Unknown argument');
    expect(fail(['--scale'])).toBe('--scale requires a value');
    expect(fail(['m', 'p', '-o'])).toBe('-o requires a value');
    expect(fail(['-s', 'abc'])).toBe('-s expects a number, got "abc"');
    expect(fail(['--gap=NaN'])).toContain('expects a number');
    expect(fail(['-s', ''])).toContain('expects a number');
    expect(fail(['--out='])).toBe('--out must not be empty');
    expect(fail(['-O', '0x10'])).toContain('expects a number');
    expect(fail(['-O', 'Infinity'])).toContain('expects a number');
  });

  test('中文报错', () => {
    const res = parseArgs(['--bogus'], 'zh');
    expect(res).toEqual({ ok: false, message: '未知参数: --bogus' });
  });
});

describe('parseStrictNumber', () => {
  test('接受常见数值写法', () => {
    expect(parseStrictNumber('0.5')).toBe(0.5);
    expect(parseStrictNumber(' 3 ')).toBe(3);
    expect(parseStrictNumber('1e-1')).toBe(0.1);
    expect(parseStrictNumber('-2')).toBe(-2);
    expect(parseStrictNumber('.5')).toBe(0.5);
  });

  test('拒绝歧义写法', () => {
    for (const bad of [
      '',
      ' ',
      'abc',
      '0x1f',
      '0b11',
      '0o7',
      'NaN',
      'Infinity',
      '1,5',
      '30%',
    ]) {
      expect(parseStrictNumber(bad)).toBeUndefined();
    }
  });
});

describe('取值位置出现已知旗标视为漏写取值', () => {
  test('-o / -p / -s 后紧跟 --json / --lang / -h 等', () => {
    expect(fail(['-o', '--json'])).toBe('-o requires a value');
    expect(fail(['-o', '--lang', 'en'])).toBe('-o requires a value');
    expect(fail(['-p', '--lang=en'])).toBe('-p requires a value');
    expect(fail(['-s', '-O', '0.5'])).toBe('-s requires a value');
    expect(fail(['--out', '--help'])).toBe('--out requires a value');
  });

  test('以 - 开头但并非旗标的取值照常接受', () => {
    expect(ok(['-p', '-10,20']).position).toEqual({ x: -10, y: 20 });
    expect(ok(['-o', '-x.png']).out).toBe('-x.png');
    expect(ok(['-g', '-1']).gap).toBe(-1);
  });
});

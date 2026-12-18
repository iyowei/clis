import { describe, expect, test } from 'bun:test';

import { parseArgs, parseStrictInt } from './args.ts';

describe('@iyowei/slim-cli parseArgs', () => {
  test('默认选项为无损、递归、非 dry-run', () => {
    const res = parseArgs(['a.png', 'b.jpg'], 'en');
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.options.positional).toEqual(['a.png', 'b.jpg']);
    expect(res.options.lossy).toBe(false);
    expect(res.options.variants).toBe(false);
    expect(res.options.verify).toBe(false);
    expect(res.options.recursive).toBe(true);
    expect(res.options.dryRun).toBe(false);
  });

  test('解析完整旗标组合与 = 内联取值及 -- 终止符', () => {
    const res = parseArgs(
      [
        '-o',
        'out/',
        '--lossy',
        '--png-mode=palette',
        '--jpeg-mode',
        'mozjpeg',
        '--variants',
        '--variant-mode=visual',
        '--verify',
        '--jpeg-quality',
        '80',
        '--webp-quality=75',
        '--avif-quality',
        '50',
        '--no-recursive',
        '--concurrency=2',
        '-n',
        '--',
        '--weird-file.png',
      ],
      'zh',
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.options).toMatchObject({
      out: 'out/',
      lossy: true,
      pngMode: 'palette',
      jpegMode: 'mozjpeg',
      variants: true,
      variantMode: 'visual',
      verify: true,
      jpegQuality: 80,
      webpQuality: 75,
      avifQuality: 50,
      recursive: false,
      concurrency: 2,
      dryRun: true,
      positional: ['--weird-file.png'],
    });
  });

  test('拒绝未知旗标、缺失取值与非整数数值', () => {
    expect(parseArgs(['--unknown'], 'en').ok).toBe(false);
    expect(parseArgs(['--out'], 'en').ok).toBe(false);
    expect(parseArgs(['--out', '--json'], 'en').ok).toBe(false);
    expect(parseArgs(['--jpeg-quality', '82.5'], 'en').ok).toBe(false);
    expect(parseArgs(['--concurrency', 'abc'], 'zh').ok).toBe(false);
    expect(parseStrictInt('0x10')).toBeUndefined();
    expect(parseStrictInt('42')).toBe(42);
  });
});

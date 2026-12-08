/**
 * `@iyowei/watermark-cli` 进程内集成测试: 经 `runCli` 驱动真实 API, 捕获 stdout / stderr。
 */
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import sharp from 'sharp';

import { detectSubcommand, resolveOutputTarget, runCli } from './cli.ts';

let dir = '';
let markPath = '';
let paperPath = '';

beforeAll(async () => {
  dir = mkdtempSync(join(tmpdir(), 'wm-cli-'));
  markPath = join(dir, 'mark.png');
  paperPath = join(dir, 'paper.png');
  writeFileSync(
    markPath,
    await sharp({
      create: { width: 20, height: 10, channels: 4, background: '#ff0000' },
    })
      .png()
      .toBuffer(),
  );
  writeFileSync(
    paperPath,
    await sharp({
      create: { width: 100, height: 60, channels: 3, background: '#ffffff' },
    })
      .png()
      .toBuffer(),
  );
}, 30_000);

afterAll(() => {
  rmSync(dir, { recursive: true, force: true });
}, 30_000);

async function run(
  argv: string[],
): Promise<{ code: number; out: string; err: string }> {
  const out: string[] = [];
  const err: string[] = [];
  const o = process.stdout.write.bind(process.stdout);
  const e = process.stderr.write.bind(process.stderr);
  process.stdout.write = ((chunk: string | Uint8Array) => (
    out.push(String(chunk)),
    true
  )) as typeof process.stdout.write;
  process.stderr.write = ((chunk: string | Uint8Array) => (
    err.push(String(chunk)),
    true
  )) as typeof process.stderr.write;
  try {
    const code = await runCli(['--lang', 'en', ...argv]);
    return { code, out: out.join(''), err: err.join('') };
  } finally {
    process.stdout.write = o;
    process.stderr.write = e;
  }
}

describe('runCli', () => {
  test('--version / -V / --help / -h, 含 --json 形态', async () => {
    const v = await run(['--version', '--json']);
    expect(v.code).toBe(0);
    expect(JSON.parse(v.out)).toMatchObject({
      ok: true,
      version: expect.any(String),
    });
    expect((await run(['-V'])).out.trim()).toBe(JSON.parse(v.out).version);
    const h1 = await run(['--help']);
    const h2 = await run(['-h']);
    expect(h1.out).toBe(h2.out);
    expect(h1.out).toContain('--position <pos>');
    expect(JSON.parse((await run(['-h', '--json'])).out).help).toContain(
      '--json',
    );
  });

  test('help 优先于参数个数校验', async () => {
    expect((await run(['only-one', '--help'])).code).toBe(0);
  });

  test('成功: 人类可读一行 + 文件落盘', async () => {
    const out = join(dir, 'ok1.png');
    const res = await run([
      markPath,
      paperPath,
      '-s',
      '0.5',
      '-p',
      'top-left',
      '-g',
      '2',
      '-o',
      out,
    ]);
    expect(res.code).toBe(0);
    expect(res.out).toContain(out);
    expect(res.out).toContain('100×60 png');
    const meta = await sharp(readFileSync(out)).metadata();
    expect([meta.width, meta.height]).toEqual([100, 60]);
  });

  test('成功 --json: 结构化结果含落点', async () => {
    const out = join(dir, 'ok2.webp');
    const res = await run([
      markPath,
      paperPath,
      '-p',
      '5,6',
      '-o',
      out,
      '-q',
      '60',
      '--json',
    ]);
    expect(res.code).toBe(0);
    const body = JSON.parse(res.out);
    expect(body).toMatchObject({
      ok: true,
      output: out,
      format: 'webp',
      width: 100,
      height: 60,
      placement: { x: 5, y: 6, width: 20, height: 10, visible: true },
    });
  });

  test('--out 目录 (已存在 / 尾斜杠) 使用缺省文件名', async () => {
    const existing = join(dir, 'existing-dir');
    await run([markPath, paperPath, '-o', existing + '/']);
    expect(readdirSync(existing)).toEqual(['output.png']);
    const res = await run([markPath, paperPath, '-o', existing, '--json']);
    expect(JSON.parse(res.out).output).toBe(join(existing, 'output.png'));
  });

  test('水印落在画布外: 退出 0 且给出提示 / JSON visible=false', async () => {
    const out = join(dir, 'outside.png');
    const human = await run([markPath, paperPath, '-p', '500,500', '-o', out]);
    expect(human.code).toBe(0);
    expect(human.out).toContain('outside the canvas');
    const js = await run([
      markPath,
      paperPath,
      '-p',
      '500,500',
      '-o',
      out,
      '--json',
    ]);
    expect(JSON.parse(js.out).placement.visible).toBe(false);
  });

  test('错误路径统一退出 1 且 --json 走 stderr 结构化', async () => {
    const cases: Array<[string[], string]> = [
      [[], 'INVALID_ARGUMENT'],
      [[markPath], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, 'extra'], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, '--bogus'], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, '-s', '0'], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, '-O', '2'], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, '-g', '-1'], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, '-q', '0'], 'INVALID_ARGUMENT'],
      [[markPath, paperPath, '-p', 'middle'], 'INVALID_ARGUMENT'],
      [[markPath, join(dir, 'missing.png')], 'INPUT_NOT_FOUND'],
      [[markPath, paperPath, '-o', join(dir, 'x.txt')], 'UNSUPPORTED_FORMAT'],
    ];
    for (const [argv, code] of cases) {
      const res = await run([...argv, '--json']);
      expect(res.code).toBe(1);
      expect(res.out).toBe('');
      expect(JSON.parse(res.err)).toMatchObject({ ok: false, error: { code } });
    }
  });

  test('错误的人类可读输出不带 JSON 且单行', async () => {
    const res = await run([markPath, join(dir, 'missing.png')]);
    expect(res.code).toBe(1);
    expect(res.err).toBe(`Image file not found: ${join(dir, 'missing.png')}\n`);
  });

  test('-- 允许 - 开头的文件名', async () => {
    const dashed = join(dir, '-dash.png');
    writeFileSync(dashed, readFileSync(paperPath));
    const res = await run([
      '-o',
      join(dir, 'dash-out.png'),
      '--',
      markPath,
      dashed,
    ]);
    expect(res.code).toBe(0);
  });
});

describe('resolveOutputTarget', () => {
  test('文件 / 目录判定', () => {
    expect(resolveOutputTarget(join(dir, 'new', 'a.png'))).toEqual({
      path: join(dir, 'new'),
      filename: 'a.png',
    });
    expect(resolveOutputTarget(dir)).toEqual({ path: dir });
    expect(resolveOutputTarget('abc/')).toEqual({ path: 'abc/' });
  });
});

describe('漏写取值不会静默产出怪文件', () => {
  test('-o --json / -o --lang en 退出 1 且不创建同名文件', async () => {
    const cwd = process.cwd();
    const work = join(dir, 'cwd-odd');
    mkdirSync(work);
    process.chdir(work);
    try {
      const a = await run([markPath, paperPath, '-o', '--json']);
      expect(a.code).toBe(1);
      expect(JSON.parse(a.err)).toMatchObject({
        ok: false,
        error: { code: 'INVALID_ARGUMENT' },
      });
      const b = await run([markPath, paperPath, '-o', '--lang', 'en']);
      expect(b.code).toBe(1);
      expect(readdirSync(work)).toEqual([]);
    } finally {
      process.chdir(cwd);
    }
  });
});

describe('子命令判定', () => {
  test('单独的子命令名分派; lang 接受 system|en|zh', () => {
    expect(detectSubcommand(['lang'])).toBe('lang');
    expect(detectSubcommand(['lang', 'en'])).toBe('lang');
    expect(detectSubcommand(['update', '--check'])).toBe('update');
    expect(
      detectSubcommand(['update', '--registry', 'https://x.example/']),
    ).toBe('update');
    expect(detectSubcommand(['uninstall', '--dry-run', '--keep-config'])).toBe(
      'uninstall',
    );
  });

  test('名字与唯一另一个参数都是真实文件时不被劫持; 否则仍按子命令 (含报错)', () => {
    const cwd = process.cwd();
    const work = join(dir, 'sub-detect');
    mkdirSync(work);
    writeFileSync(join(work, 'lang'), 'x');
    writeFileSync(join(work, 'real.png'), 'x');
    process.chdir(work);
    try {
      expect(detectSubcommand(['lang', 'real.png'])).toBeUndefined();
      expect(detectSubcommand(['lang', 'bogus'])).toBe('lang');
      expect(detectSubcommand(['update', 'real.png'])).toBe('update');
      expect(detectSubcommand(['--', 'lang', 'real.png'])).toBeUndefined();
      expect(detectSubcommand(['mark.png', 'lang'])).toBeUndefined();
    } finally {
      process.chdir(cwd);
    }
  });

  test('真实贴图: 水印文件名为 lang', async () => {
    const cwd = process.cwd();
    const work = join(dir, 'lang-file');
    mkdirSync(work);
    writeFileSync(join(work, 'lang'), readFileSync(markPath));
    process.chdir(work);
    try {
      const res = await run([
        'lang',
        paperPath,
        '-o',
        join(work, 'o.png'),
        '--json',
      ]);
      expect(res.code).toBe(0);
      expect(JSON.parse(res.out).ok).toBe(true);
    } finally {
      process.chdir(cwd);
    }
  });
});

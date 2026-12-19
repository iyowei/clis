/**
 * `@iyowei/taut-cli` CLI 入口与双语 JSON 契约单测。
 */
import { describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runCli } from './cli.ts';

describe('@iyowei/taut-cli', () => {
  test('--version / --help / 非法参数与 --diff 缺值返回正确退出码', async () => {
    expect(await runCli(['--version', '--json'])).toBe(0);
    expect(await runCli(['--help', '--lang', 'en'])).toBe(0);
    expect(await runCli(['--unknown-flag', '--json'])).toBe(2);
    expect(await runCli(['--', '--version'])).toBe(1);
    expect(await runCli(['--only', 'bogus', '--json'])).toBe(2);
    expect(await runCli(['--diff', '--strict', '--json'])).toBe(2);
    expect(await runCli(['--diff', '--json'])).toBe(2);
    expect(await runCli(['--diff=', '--json'])).toBe(2);
    expect(await runCli(['--only', 'runtime', '--json'])).toBe(2);
    expect(await runCli(['--runtime-pid', '--json'])).toBe(2);
    expect(await runCli(['--runtime-pid', 'abc', '--json'])).toBe(2);
    expect(await runCli(['--runtime-max-rss-mb', '0', '--json'])).toBe(2);
    expect(
      await runCli([
        '--only',
        'runtime',
        '--runtime-pid',
        '2147483647',
        '--json',
      ]),
    ).toBe(1);
  }, 30_000);

  test('--help 声明 runtime 选项且英文模式零 CJK', async () => {
    const chunks: string[] = [];
    const origWrite = process.stdout.write.bind(process.stdout);
    process.stdout.write = ((chunk: string | Uint8Array): boolean => {
      chunks.push(String(chunk));
      return true;
    }) as typeof process.stdout.write;
    try {
      expect(await runCli(['--help', '--lang', 'en', '--json'])).toBe(0);
    } finally {
      process.stdout.write = origWrite;
    }
    const help = chunks.join('');
    expect(help).toContain('--runtime-pid');
    expect(help).toContain('--runtime-cmd');
    expect(help).toContain('--runtime-max-rss-mb');
    expect(/[\u4E00-\u9FFF]/.test(help)).toBe(false);
  });

  test('支持 -- 后接收短横线开头目录名作为位置参数', async () => {
    const parent = mkdtempSync(join(tmpdir(), 'taut-cli-dash-'));
    const dashDir = join(parent, '-dash-target');
    const prevCwd = process.cwd();
    try {
      mkdirSync(dashDir, { recursive: true });
      writeFileSync(
        join(dashDir, 'package.json'),
        JSON.stringify({ name: 'dash' }),
      );
      process.chdir(parent);
      const rc = await runCli([
        '--only',
        'copy',
        '--lang',
        'en',
        '--json',
        '--',
        '-dash-target',
      ]);
      expect(rc).toBe(0);
    } finally {
      process.chdir(prevCwd);
      rmSync(parent, { recursive: true, force: true });
    }
  });

  test('doctor 与 --only copy 在隔离目录执行且英文模式零 CJK', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'taut-cli-test-'));
    try {
      writeFileSync(join(dir, 'package.json'), JSON.stringify({ name: 't' }));
      const chunks: string[] = [];
      const origWrite = process.stdout.write.bind(process.stdout);
      process.stdout.write = ((chunk: string | Uint8Array): boolean => {
        chunks.push(String(chunk));
        return true;
      }) as typeof process.stdout.write;
      try {
        expect(await runCli(['doctor', dir, '--lang', 'en', '--json'])).toBe(0);
        expect(
          await runCli([dir, '--only', 'copy', '--lang', 'en', '--json']),
        ).toBe(0);
      } finally {
        process.stdout.write = origWrite;
      }
      const combined = chunks.join('');
      expect(/[\u4E00-\u9FFF]/.test(combined)).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);
});

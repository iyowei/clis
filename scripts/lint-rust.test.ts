/**
 * Rust Workspace 门禁脚本 (`scripts/lint-rust.ts`) 单元测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { rmSync } from 'node:fs';

import { makeTmpRoot } from './lib/tmp-root.ts';
import { parseRustMode, runRustCheck } from './lint-rust.ts';

const tmpDirs: string[] = [];

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('scripts/lint-rust.ts', () => {
  test('parseRustMode 正确解析全部模式并拒绝未知参数', () => {
    expect(parseRustMode([])).toBe('check');
    expect(parseRustMode(['--check'])).toBe('check');
    expect(parseRustMode(['--lint'])).toBe('lint');
    expect(parseRustMode(['--format'])).toBe('format');
    expect(parseRustMode(['--fix'])).toBe('format');
    expect(parseRustMode(['--format-check'])).toBe('format-check');
    expect(parseRustMode(['--test'])).toBe('test');
    expect(() => parseRustMode(['--nope'])).toThrow(/未知参数/);
  });

  test('无 Cargo.toml 时 (如脚手架生成的新仓) 优雅跳过并返回 ok', () => {
    const emptyRepo = makeTmpRoot('lint-rust-empty-');
    tmpDirs.push(emptyRepo);
    const res = runRustCheck({ mode: 'check', repoRoot: emptyRepo });
    expect(res.ok).toBe(true);
    expect(res.skipped).toBe(true);
  });
});

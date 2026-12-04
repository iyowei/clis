/**
 * 原生 C11 格式化与静态分析脚本 (`scripts/lint-native-c.ts`) 单元测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { makeTmpRoot } from './lib/tmp-root.ts';
import {
  collectNativeCFiles,
  parseNativeCMode,
  runNativeCCheck,
} from './lint-native-c.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const tmpDirs: string[] = [];

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('scripts/lint-native-c.ts', () => {
  test('parseNativeCMode 正确解析全部模式并拒绝未知参数', () => {
    expect(parseNativeCMode([])).toBe('check');
    expect(parseNativeCMode(['--check'])).toBe('check');
    expect(parseNativeCMode(['--lint'])).toBe('lint');
    expect(parseNativeCMode(['--format'])).toBe('format');
    expect(parseNativeCMode(['--fix'])).toBe('format');
    expect(parseNativeCMode(['--format-check'])).toBe('format-check');
    expect(() => parseNativeCMode(['--nope'])).toThrow(/未知参数/);
  });

  test('无 packages/fan/native 目录时 (如脚手架生成的新仓) 优雅跳过并返回 ok', () => {
    const emptyRepo = makeTmpRoot('lint-native-c-empty-');
    tmpDirs.push(emptyRepo);
    const res = runNativeCCheck({ mode: 'check', repoRoot: emptyRepo });
    expect(res.ok).toBe(true);
    expect(res.skipped).toBe(true);
  });

  test('collectNativeCFiles 收集 .c/.h 及 tests/ 且排除 bin/ 产物', () => {
    const root = makeTmpRoot('lint-native-c-files-');
    tmpDirs.push(root);
    const nativeDir = join(root, 'packages/fan/native');
    mkdirSync(join(nativeDir, 'tests'), { recursive: true });
    mkdirSync(join(nativeDir, 'bin'), { recursive: true });
    writeFileSync(join(nativeDir, 'a.c'), 'int a(void) { return 0; }\n');
    writeFileSync(join(nativeDir, 'a.h'), 'int a(void);\n');
    writeFileSync(
      join(nativeDir, 'tests/t.c'),
      'int main(void) { return 0; }\n',
    );
    writeFileSync(join(nativeDir, 'bin/ignored.c'), 'ignored\n');

    const files = collectNativeCFiles(nativeDir);
    expect(
      files.formatTargets.map((p) => p.slice(nativeDir.length + 1)),
    ).toEqual(['a.c', 'a.h', join('tests', 't.c')]);
    expect(
      files.analyzeTargets.map((p) => p.slice(nativeDir.length + 1)),
    ).toEqual(['a.c']);
  });

  test('非 macOS 平台 (linux / win32) 跳过 AppleSMC 原生 C11 检查并返回 ok', () => {
    for (const platform of ['linux', 'win32'] as const) {
      const res = runNativeCCheck({
        mode: 'check',
        repoRoot: REPO_ROOT,
        platform,
      });
      expect(res.ok).toBe(true);
      expect(res.skipped).toBe(true);
    }
  });

  test.skipIf(process.platform !== 'darwin')(
    '当前仓库原生 C11 源码通过 clang-format 与 clang --analyze 双重检查',
    () => {
      const res = runNativeCCheck({ mode: 'check', repoRoot: REPO_ROOT });
      expect(res.ok, res.messages.join('\n')).toBe(true);
      expect(res.skipped).toBe(false);
    },
    120_000,
  );
});

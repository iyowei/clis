/**
 * R22 `@iyowei/sweep` Win32 ADS `.git` 绕过、祖先非法段与 `\\?\GLOBAL\` 设备别名根回归 (`R22-NB01`/`NB02`):
 * - `hasGitPathSegment` 剥离 Win32 `:stream` ADS 后缀防 `.git::$INDEX_ALLOCATION` 绕过；
 * - `hasNodeModulesLeaf` / `hasSafeTargetLeaf` 对所有非根路径段统一校验 `isWinUnsafeSegment`；
 * - `isFilesystemRootBody` / `parseV2ConfigObject` / `createDefaultConfig` / `createSweeper` 全面拦截 `\\?\GLOBAL\...` 别名根。
 */
import { describe, expect, test } from 'bun:test';

import { parseV2ConfigObject } from './config-validate.ts';
import { prepareReviewRoots, resolveTargetRootSync } from './delete-review.ts';
import {
  WIN32_STYLE,
  createDefaultConfig,
  createSweeper,
  hasNodeModulesLeaf,
  hasSafeTargetLeaf,
  isFilesystemRootBody,
} from './index.ts';

describe('R22 sweep Win32 ADS / 非法祖先段与 GLOBAL 扩展根纵深护栏', () => {
  test('R22-NB01: 拦截 .git::$INDEX_ALLOCATION 等 ADS 伪装及任意祖先段 DOS 设备名/尾点', () => {
    const blockedNodeModules = [
      'C:\\ws\\repo\\.git::$INDEX_ALLOCATION\\node_modules',
      'C:\\ws\\repo\\.GIT:stream\\node_modules',
      'C:\\ws\\repo\\.git .:$DATA\\node_modules',
      'C:.git\\node_modules',
      'C:.GIT\\node_modules',
      'C:\\ws\\CON\\node_modules',
      'C:\\ws\\nul.txt\\node_modules',
      'C:\\ws\\proj.\\node_modules',
      'C:\\ws\\proj \\node_modules',
      'C:\\ws\\proj\\node_modules:$DATA',
    ];
    for (const target of blockedNodeModules) {
      expect(hasNodeModulesLeaf(target, WIN32_STYLE)).toBe(false);
      expect(hasSafeTargetLeaf(target, WIN32_STYLE)).toBe(false);
    }

    const blockedGeneral = [
      'C:\\ws\\repo\\.git::$INDEX_ALLOCATION\\objects',
      'C:\\ws\\CON\\build',
      'C:\\ws\\foo.\\build',
      'C:\\ws\\foo:bar\\dist',
    ];
    for (const target of blockedGeneral) {
      expect(hasSafeTargetLeaf(target, WIN32_STYLE)).toBe(false);
    }

    // 正常合法 Win32 路径仍放行
    expect(hasNodeModulesLeaf('C:\\ws\\proj\\node_modules', WIN32_STYLE)).toBe(
      true,
    );
    expect(hasSafeTargetLeaf('C:\\ws\\proj\\dist', WIN32_STYLE)).toBe(true);
  });

  test('R22-NB02: 全面识别并拦截 \\\\?\\GLOBAL\\... 与 //?/GLOBAL/... 扩展设备别名根', () => {
    const globalRoots = [
      '\\\\?\\GLOBAL\\C:\\',
      '\\\\?\\GLOBAL\\C:',
      '\\\\?\\GLOBAL\\UNC\\server\\share\\',
      '\\\\?\\GLOBAL\\UNC\\server\\share',
      '//?/GLOBAL/C:/',
      '\\\\?\\GLOBAL\\GLOBAL\\C:\\',
      '\\\\?\\GLOBAL\\GLOBALROOT\\Device\\HarddiskVolume1',
      '\\\\.\\GLOBAL\\GLOBALROOT\\Device\\HarddiskVolume1',
      '\\\\?\\GLOBAL\\',
      '\\\\?\\GLOBAL',
    ];
    for (const root of globalRoots) {
      expect(isFilesystemRootBody(root, WIN32_STYLE)).toBe(true);
      const parsed = parseV2ConfigObject(
        { version: 2, roots: [root] },
        '/Users/demo',
        [],
      );
      expect(parsed.ok).toBe(false);
      expect(() => createDefaultConfig({ roots: [root] })).toThrow();
      expect(() =>
        createSweeper({ roots: [root], style: WIN32_STYLE }),
      ).toThrow();
    }

    // 带实际子目录的扩展路径不是文件系统根本体
    expect(
      isFilesystemRootBody('\\\\?\\GLOBAL\\C:\\workspace', WIN32_STYLE),
    ).toBe(false);

    // R23-B04: 写侧 delete-review 必须拒绝 Win32 设备前缀根与盘符相对根
    const unsafeRoots = prepareReviewRoots(
      [
        {
          configured: '\\\\?\\C:\\symlink_dir\\ws',
          real: '\\\\?\\C:\\symlink_dir\\ws',
        },
        { configured: 'C:symlink_dir\\ws', real: 'C:symlink_dir\\ws' },
      ],
      WIN32_STYLE,
    );
    expect(
      resolveTargetRootSync(
        '\\\\?\\C:\\symlink_dir\\ws\\node_modules',
        unsafeRoots,
        WIN32_STYLE,
      ).kind,
    ).toBe('aborted');
    expect(
      resolveTargetRootSync(
        'C:symlink_dir\\ws\\node_modules',
        unsafeRoots,
        WIN32_STYLE,
      ).kind,
    ).toBe('aborted');
    expect(
      resolveTargetRootSync('C:.git\\node_modules', unsafeRoots, WIN32_STYLE)
        .kind,
    ).toBe('aborted');
  });
});

import { describe, expect, test } from 'bun:test';

import {
  mkdir,
  mkdtemp,
  realpath,
  rm,
  symlink,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, parse } from 'node:path';

import { createDefaultConfig } from './config.ts';
import {
  POSIX_STYLE,
  WIN32_STYLE,
  hasSafeTargetLeaf,
  isFilesystemRootBody,
  validateTargets,
} from './guard.ts';
import { createScanner } from './scan.ts';
import { createSweeper } from './sweep.ts';

describe('R19 sweep 全平台 .GIT、根预检与配置防线', () => {
  test('R19-B03: POSIX/macOS APFS 上 .GIT/.Git 均被扫描器跳过且被安全闸拒绝', async () => {
    expect(hasSafeTargetLeaf('/proj/.GIT', POSIX_STYLE)).toBe(false);
    expect(hasSafeTargetLeaf('/proj/.Git', POSIX_STYLE)).toBe(false);
    expect(hasSafeTargetLeaf('C:\\proj\\.GIT', WIN32_STYLE)).toBe(false);

    const root = await realpath(
      await mkdtemp(join(tmpdir(), 'sweep-r19-git-')),
    );
    try {
      const repo = join(root, 'repo');
      const upperGit = join(repo, '.GIT');
      const keepDir = join(repo, '.Gkeep');
      await mkdir(upperGit, { recursive: true });
      await mkdir(keepDir, { recursive: true });
      await writeFile(join(upperGit, 'HEAD'), 'ref: refs/heads/main\n', 'utf8');
      await writeFile(join(keepDir, 'a.txt'), 'ok\n', 'utf8');

      const scanner = createScanner();
      const scanRes = await scanner.scan({
        roots: [root],
        exclude: [],
        include: [],
        presets: {},
        rules: [
          {
            name: 'g-dot',
            kind: 'dir',
            match: '.G*',
            action: 'trash',
          },
        ],
      });
      expect(scanRes.hits.map((h) => h.target)).toEqual([keepDir]);

      const validation = await validateTargets([upperGit], {
        roots: [root],
        allowGeneralTargets: true,
      });
      expect(validation.accepted).toEqual([]);
      expect(validation.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });

  test('R19-B04: Win32 尾随空白与点盘根被 isFilesystemRootBody 与 createSweeper 拒收', () => {
    for (const rootLike of [
      'C:\\ ',
      'C:\\.',
      'C:\\...',
      'C:/ . ',
      'C:\\foo\\..',
      'C:\\foo\\.. ',
      '\\\\srv\\share\\ ',
    ]) {
      expect(isFilesystemRootBody(rootLike, WIN32_STYLE)).toBe(true);
    }
    expect(isFilesystemRootBody('C:\\projects', WIN32_STYLE)).toBe(false);
    expect(() =>
      createSweeper({ roots: ['C:\\ '], style: WIN32_STYLE }),
    ).toThrow(/文件系统根目录/);
  });

  test('R19-B04: createScanner.scan 拒收文件系统根目录与指向 / 的符号链接根', async () => {
    const scanner = createScanner();
    const nativeRoot =
      process.platform === 'win32' ? parse(process.cwd()).root : '/';
    const directRes = await scanner.scan({
      roots: [nativeRoot],
      exclude: [],
      include: [],
      presets: { node: {} },
      rules: [],
    });
    expect(directRes.hits).toEqual([]);
    expect(
      directRes.warnings.some((w) => w.code === 'SCAN_ROOT_UNAVAILABLE'),
    ).toBe(true);

    if (process.platform !== 'win32') {
      const box = await realpath(
        await mkdtemp(join(tmpdir(), 'sweep-r19-symroot-')),
      );
      try {
        const symRoot = join(box, 'sym-to-root');
        await symlink('/', symRoot);
        const symRes = await scanner.scan({
          roots: [symRoot],
          exclude: [],
          include: [],
          presets: { node: {} },
          rules: [],
        });
        expect(symRes.hits).toEqual([]);
        expect(
          symRes.warnings.some((w) => w.code === 'SCAN_ROOT_UNAVAILABLE'),
        ).toBe(true);
      } finally {
        await rm(box, { recursive: true, force: true });
      }
    }
  });

  test('R19-B05: createDefaultConfig 拒收显式或默认文件系统根目录', () => {
    expect(() => createDefaultConfig({ homedir: '/' })).toThrow();
    expect(() => createDefaultConfig({ homedir: 'C:\\' })).toThrow();
    expect(() => createDefaultConfig({ roots: ['/'] })).toThrow(
      /文件系统根目录/,
    );
    expect(() =>
      createDefaultConfig({ roots: ['C:\\ '], locale: 'en' }),
    ).toThrow(/filesystem root/);
  });
});

import { describe, expect, test } from 'bun:test';

import type { Stats } from 'node:fs';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { parseV2ConfigObject } from './config-validate.ts';
import { DEFAULT_EXCLUDE, createDefaultConfig } from './config.ts';
import { resolveTargetRootSync } from './delete-review.ts';
import {
  POSIX_STYLE,
  WIN32_STYLE,
  hasSafeTargetLeaf,
  isFilesystemRootBody,
  validateTargets,
} from './guard.ts';
import { createScanner } from './scan.ts';
import { trashLinuxXdg } from './trash-linux.ts';

describe('R20 sweep NTFS/UNC/Worktree 与大小写/NFC 守卫', () => {
  test('R20-B03: 拦截 Win32 NTFS 尾随空格/点、ADS (:) 与 .. 信任根逃逸, 拦截 \\\\?\\UNC\\srv\\share\\ 与当前盘根 \\', () => {
    for (const bad of [
      'C:\\ws\\sub\\proj\\.git.',
      'C:\\ws\\sub\\proj\\.git ',
      'C:\\ws\\sub\\proj\\.GIT.',
      'C:\\ws\\sub\\proj\\.. ',
      'C:\\ws\\sub\\proj\\. ',
      'C:\\ws\\sub\\proj\\...',
      'C:\\ws\\sub\\proj\\.git::$DATA',
      '/root/proj/.GIT/objects',
    ]) {
      const style = bad.startsWith('/') ? POSIX_STYLE : WIN32_STYLE;
      expect(hasSafeTargetLeaf(bad, style)).toBe(false);
    }

    const roots = [{ configured: 'C:\\ws\\sub', real: 'C:\\ws\\sub' }];
    expect(
      resolveTargetRootSync(
        'C:\\ws\\sub\\a\\.. \\.. \\outside\\node_modules',
        roots,
        WIN32_STYLE,
        false,
      ).kind,
    ).toBe('aborted');
    expect(
      resolveTargetRootSync(
        'C:\\ws\\sub\\proj\\.git::$DATA',
        roots,
        WIN32_STYLE,
        true,
      ).kind,
    ).toBe('aborted');

    // 扩展 UNC 根与当前盘根
    for (const rootLike of [
      '\\\\?\\UNC\\srv\\share',
      '\\\\?\\UNC\\srv\\share\\',
      '//?/UNC/srv/share/',
      '\\\\?\\C:\\',
      '\\',
      '\\.',
      '\\a\\..',
    ]) {
      expect(isFilesystemRootBody(rootLike, WIN32_STYLE)).toBe(true);
    }

    expect(() => createDefaultConfig({ roots: ['\\'] })).toThrow(
      /文件系统根目录/,
    );
    expect(() =>
      createDefaultConfig({ roots: ['\\\\?\\UNC\\srv\\share\\'] }),
    ).toThrow(/文件系统根目录/);
    expect(
      parseV2ConfigObject(
        { version: 2, roots: ['\\'] },
        '/Users/demo',
        DEFAULT_EXCLUDE,
      ).ok,
    ).toBe(false);
    if (process.platform !== 'win32') {
      expect(
        parseV2ConfigObject(
          { version: 2, roots: ['//Users/alice'] },
          '/Users/demo',
          DEFAULT_EXCLUDE,
        ).ok,
      ).toBe(true);
    }
  });

  test('R20-B04: 扫描器跳过 Git worktree .git/.GIT 常规文件, WIN32_STYLE 排除护栏折叠大小写且 NFC 归一', async () => {
    const root = await realpath(
      await mkdtemp(join(tmpdir(), 'sweep-r20-scan-')),
    );
    try {
      const wt = join(root, 'wt');
      await mkdir(wt, { recursive: true });
      await writeFile(
        join(wt, '.git'),
        'gitdir: ../.git/worktrees/wt\n',
        'utf8',
      );
      await writeFile(join(wt, '.gkeep'), 'ok\n', 'utf8');

      // 大写 $RECYCLE.BIN / APPDATA / .GRADLE 与 NFD 目录 cafe\u0301
      const recycleNm = join(root, '$RECYCLE.BIN', 'app', 'node_modules');
      const appDataNm = join(root, 'APPDATA', 'tool', 'node_modules');
      const gradleNm = join(root, '.GRADLE', 'caches', 'node_modules');
      const nfdNm = join(root, 'cafe\u0301', 'node_modules');
      for (const dir of [recycleNm, appDataNm, gradleNm, nfdNm]) {
        await mkdir(dir, { recursive: true });
        await writeFile(join(dir, '..', 'package.json'), '{}\n', 'utf8');
      }

      const scanner = createScanner();
      // 1. worktree .git 常规文件绝不命中文件通配规则
      const wtRes = await scanner.scan({
        roots: [wt],
        exclude: [],
        include: [],
        presets: {},
        rules: [
          { name: 'gfiles', kind: 'file', match: '.g*', action: 'trash' },
        ],
      });
      expect(wtRes.hits.map((h) => h.target)).toEqual([join(wt, '.gkeep')]);

      // 2. WIN32_STYLE 折叠 DEFAULT_EXCLUDE + NFC 归一 cafe\u0301 vs caf\u00e9
      const winScan = await scanner.scan({
        roots: [root],
        exclude: [...DEFAULT_EXCLUDE, 'caf\u00e9'],
        include: [],
        presets: { node: {} },
        rules: [],
        style: WIN32_STYLE,
      });
      expect(winScan.hits).toEqual([]);

      // 3. validateTargets 纵深拒绝 .GIT 子树路径
      const upperSub = join(root, 'repo', '.GIT', 'objects');
      await mkdir(upperSub, { recursive: true });
      const val = await validateTargets([upperSub], {
        roots: [root],
        allowGeneralTargets: true,
      });
      expect(val.accepted).toEqual([]);
      expect(val.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });

  test('R20-NB02: Linux XDG EXDEV 跨挂载回收站保留 POSIX 字面反斜杠不篡改 Path=', async () => {
    const written = new Map<string, string>();
    const fakeStat = (dev: number, mode = 0o040755): Stats =>
      ({
        dev,
        isSymbolicLink: () => false,
        isDirectory: () => true,
        mode,
        uid: 1000,
      }) as unknown as Stats;

    const target = '/mnt/data/foo\\bar/node_modules';
    const outcome = await trashLinuxXdg(target, {
      env: { XDG_DATA_HOME: '/home/u/.local/share' },
      homedir: () => '/home/u',
      now: () => new Date('2026-01-01T00:00:00Z'),
      getuid: () => 1000,
      lstat: (async (p: string) => {
        if (String(p).includes('/info/') || String(p).includes('/files/')) {
          const e = new Error('ENOENT') as NodeJS.ErrnoException;
          e.code = 'ENOENT';
          throw e;
        }
        if (String(p) === '/mnt/data' || String(p).startsWith('/mnt/data/')) {
          return fakeStat(999, 0o041777);
        }
        return fakeStat(1);
      }) as unknown as Parameters<typeof trashLinuxXdg>[1]['lstat'],
      mkdir: async () => undefined,
      writeFile: (async (p: string, data: string) => {
        written.set(String(p), String(data));
      }) as unknown as Parameters<typeof trashLinuxXdg>[1]['writeFile'],
      unlink: async () => undefined,
      rename: async (src, dest) => {
        if (String(dest).startsWith('/home/u/')) {
          const e = new Error('EXDEV') as NodeJS.ErrnoException;
          e.code = 'EXDEV';
          throw e;
        }
        expect(String(src)).toBe(target);
      },
    });
    expect(outcome.ok).toBe(true);
    const infoText = [...written.values()].join('\n');
    expect(infoText).toContain('Path=foo%5Cbar/node_modules');
  });
});

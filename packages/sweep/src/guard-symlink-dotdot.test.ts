/**
 * 删除安全不变量 ⑤ 防 `symlink/..` 词法消去逃逸回归测试 (R2-B02)。
 */
import { describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { loadConfig } from './config.ts';
import { prepareReviewRoots, reviewPathOnDisk } from './delete-review.ts';
import { isSweepError } from './errors.ts';
import {
  POSIX_STYLE,
  WIN32_STYLE,
  anchorChainPaths,
  nativeStyle,
  validateTargets,
} from './guard.ts';

describe('anchorChainPaths 防 symlink/.. 词法逃逸', () => {
  test('POSIX 与 Win32 风格均保留 .. 之前的路径段供 lstat 核验', () => {
    expect(anchorChainPaths('/base/a/link/../real_dir', POSIX_STYLE)).toEqual([
      '/base',
      '/base/a',
      '/base/a/link',
      '/base/a/real_dir',
    ]);

    expect(
      anchorChainPaths('C:\\base\\a\\link\\..\\real_dir', WIN32_STYLE),
    ).toEqual([
      'C:\\base',
      'C:\\base\\a',
      'C:\\base\\a\\link',
      'C:\\base\\a\\real_dir',
    ]);

    expect(anchorChainPaths('/base/a/link/..', POSIX_STYLE)).toEqual([
      '/base',
      '/base/a',
      '/base/a/link',
    ]);
  });

  test('真实磁盘: root 经 symlink/.. 指向根外目录时, validateTargets 与 reviewPathOnDisk 均硬拦截', async () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-dotdot-')));
    try {
      const aDir = join(base, 'a');
      const victimParent = join(base, 'victim');
      const victimNested = join(victimParent, 'nested');
      const victimTargetDir = join(victimParent, 'real_dir');
      const victimNm = join(victimTargetDir, 'node_modules');
      mkdirSync(aDir, { recursive: true });
      mkdirSync(victimNested, { recursive: true });
      mkdirSync(victimNm, { recursive: true });

      const linkPath = join(aDir, 'link');
      symlinkSync(
        victimNested,
        linkPath,
        process.platform === 'win32' ? 'junction' : 'dir',
      );

      const attackRoot = `${linkPath}/../real_dir`;
      const result = await validateTargets([victimNm], {
        roots: [attackRoot],
        home: null,
      });
      expect(result.accepted).toEqual([]);
      expect(result.rejected).toHaveLength(1);
      if (process.platform === 'win32') {
        // Win32 API 词法先消去 junction\.. 致 attackRoot 不存在, 同样拒绝但可能归类为 GUARD_OUTSIDE_ROOTS
        expect(['GUARD_ROOT_ANCHOR_SYMLINK', 'GUARD_OUTSIDE_ROOTS']).toContain(
          result.rejected[0]?.code ?? '',
        );
      } else {
        expect(result.rejected[0]?.code).toBe('GUARD_ROOT_ANCHOR_SYMLINK');
        expect(result.rejected[0]?.details?.symlink).toBe(linkPath);
      }

      const reviewRoots = prepareReviewRoots(
        [{ configured: attackRoot, real: victimTargetDir }],
        nativeStyle(),
      );
      const review = await reviewPathOnDisk(
        victimNm,
        reviewRoots[0]!,
        nativeStyle(),
      );
      expect(review.kind).toBe('aborted');
      if (review.kind === 'aborted') {
        expect(review.aborted.code).toBe('REVIEW_HEAD_SYMLINK');
        expect(review.aborted.path).toBe(linkPath);
      }
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('R12-B03: loadConfig 传入相对路径指向目录时 isLeaf 必须精确命中并报错', async () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'sweep-rel-cfg-')));
    const subdir = join(base, 'subdir');
    mkdirSync(subdir, { recursive: true });
    const prevCwd = process.cwd();
    try {
      process.chdir(base);
      try {
        await loadConfig('./subdir');
        expect.unreachable();
      } catch (err) {
        expect(isSweepError(err)).toBe(true);
        if (isSweepError(err)) {
          expect(err.code).toBe('CONFIG_READ_FAILED');
        }
      }
    } finally {
      process.chdir(prevCwd);
      rmSync(base, { recursive: true, force: true });
    }
  });
});

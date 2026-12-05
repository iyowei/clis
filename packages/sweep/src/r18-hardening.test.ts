import { describe, expect, test } from 'bun:test';

import type { Stats } from 'node:fs';
import { lstat, mkdir, mkdtemp, rm, unlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, parse } from 'node:path';

import { parseV2ConfigObject } from './config-validate.ts';
import { DEFAULT_EXCLUDE } from './config.ts';
import { resolveTargetRootSync } from './delete-review.ts';
import { inspectConfigPathChain } from './guard-device.ts';
import {
  POSIX_STYLE,
  WIN32_STYLE,
  anchorChainPaths,
  hasSafeTargetLeaf,
  validateTargets,
} from './guard.ts';
import { validateRuleMatch } from './rules.ts';
import { createSweeper } from './sweep.ts';
import { trashLinuxXdg } from './trash-linux.ts';

describe('R18 sweep 安全与边界加固', () => {
  test('R18-B01: createSweeper 拒绝文件系统根目录 (/, /foo/.., C:\\, \\\\srv\\share)', () => {
    expect(() => createSweeper({ roots: ['/'], style: POSIX_STYLE })).toThrow(
      /文件系统根目录/,
    );
    expect(() =>
      createSweeper({ roots: ['/tmp/..'], style: POSIX_STYLE, locale: 'en' }),
    ).toThrow(/filesystem root/);
    expect(() =>
      createSweeper({ roots: ['C:\\'], style: WIN32_STYLE }),
    ).toThrow(/文件系统根目录/);
    expect(() => createSweeper({ roots: ['C:/'], style: WIN32_STYLE })).toThrow(
      /文件系统根目录/,
    );
    expect(() =>
      createSweeper({ roots: ['\\\\srv\\share'], style: WIN32_STYLE }),
    ).toThrow(/文件系统根目录/);
  });

  test('R18-B01: parseV2ConfigObject 拒绝配置中 roots 为文件系统根或默认根为 /', () => {
    const rPosix = parseV2ConfigObject(
      { version: 2, roots: ['/'] },
      '/Users/demo',
      DEFAULT_EXCLUDE,
    );
    expect(rPosix.ok).toBe(false);

    const rWin = parseV2ConfigObject(
      { version: 2, roots: ['C:\\'] },
      'C:\\Users\\demo',
      DEFAULT_EXCLUDE,
      'en',
    );
    expect(rWin.ok).toBe(false);
    if (!rWin.ok) expect(rWin.failure.message).toContain('filesystem root');

    const rDefaultRoot = parseV2ConfigObject(
      { version: 2 },
      '/',
      DEFAULT_EXCLUDE,
    );
    expect(rDefaultRoot.ok).toBe(false);
  });

  test('R18-B01: validateTargets 与 resolveTargetRootSync 纵深拒绝文件系统根作为信任根', async () => {
    const syncRes = resolveTargetRootSync(
      '/Users/demo/proj/node_modules',
      [{ configured: '/', real: '/' }],
      POSIX_STYLE,
      false,
      'en',
    );
    expect(syncRes.kind).toBe('aborted');

    const tmp = await mkdtemp(join(tmpdir(), 'sweep-r18-root-'));
    try {
      const target = join(tmp, 'node_modules');
      await mkdir(target, { recursive: true });
      const fsRoot = process.platform === 'win32' ? parse(target).root : '/';
      const res = await validateTargets([target], {
        roots: [fsRoot],
      });
      expect(res.accepted).toEqual([]);
      expect(res.rejected[0]?.code).toBe('GUARD_OUTSIDE_ROOTS');
    } finally {
      await rm(tmp, { recursive: true, force: true });
    }
  });

  test('R18-B05: Win32 大小写不敏感路径与规则校验拦截 .GIT 变体', () => {
    expect(hasSafeTargetLeaf('C:\\repo\\.GIT', WIN32_STYLE)).toBe(false);
    expect(hasSafeTargetLeaf('C:\\repo\\.Git', WIN32_STYLE)).toBe(false);
    expect(validateRuleMatch('.GIT')).not.toBeNull();
    expect(validateRuleMatch('.Git', 'en')).not.toBeNull();
    const syncRes = resolveTargetRootSync(
      'C:\\repo\\.GIT',
      [{ configured: 'C:\\repo', real: 'C:\\repo' }],
      WIN32_STYLE,
      true,
    );
    expect(syncRes.kind).toBe('aborted');
  });

  test('R18-NB01: 拦截 Win32 设备命名空间前缀 (\\\\?\\ / \\\\.\\ / //?/)', async () => {
    expect(() =>
      createSweeper({
        roots: ['\\\\?\\C:\\Users\\demo'],
        style: WIN32_STYLE,
      }),
    ).toThrow();
    expect(() =>
      createSweeper({
        roots: ['\\\\.\\C:\\Users\\demo'],
        style: WIN32_STYLE,
      }),
    ).toThrow();
    expect(() =>
      createSweeper({
        roots: ['//?/C:/Users/demo'],
        style: WIN32_STYLE,
      }),
    ).toThrow();

    expect(anchorChainPaths('\\\\.\\CON', WIN32_STYLE)).toEqual(['\\\\.\\CON']);
    const reason = await inspectConfigPathChain(
      '\\\\.\\CON',
      anchorChainPaths('\\\\.\\CON', WIN32_STYLE),
      true,
      'en',
    );
    expect(reason).toContain('Win32 device namespace');

    const emptyChainReason = await inspectConfigPathChain(
      'C:\\cfg.json',
      [],
      true,
      'en',
    );
    expect(emptyChainReason).not.toBeNull();
  });

  test('R18-NB08: Linux XDG 回收站目标本体为挂载点时不在普通父目录创建残留 .Trash-<uid>', async () => {
    const tmp = await mkdtemp(join(tmpdir(), 'sweep-r18-mnt-'));
    try {
      const parentDir = join(tmp, 'proj');
      const targetDir = join(parentDir, 'mnt-cache');
      const xdgData = join(tmp, 'xdg');
      await mkdir(targetDir, { recursive: true });
      await mkdir(xdgData, { recursive: true });

      const fakeStat = (dev: number): Stats =>
        ({
          dev,
          isSymbolicLink: () => false,
          isDirectory: () => true,
          mode: 0o040755,
          uid: 1000,
        }) as unknown as Stats;

      let mkdirInParent = false;
      const outcome = await trashLinuxXdg(targetDir, {
        env: { XDG_DATA_HOME: xdgData },
        homedir: () => tmp,
        now: () => new Date('2026-01-01T00:00:00Z'),
        getuid: () => 1000,
        lstat: (async (p: Parameters<typeof lstat>[0]) =>
          String(p) === targetDir
            ? fakeStat(2048)
            : fakeStat(1)) as typeof lstat,
        mkdir: (async (
          p: Parameters<typeof mkdir>[0],
          opts?: Parameters<typeof mkdir>[1],
        ) => {
          if (String(p).startsWith(parentDir)) mkdirInParent = true;
          return await mkdir(p, opts);
        }) as typeof mkdir,
        writeFile,
        unlink,
        rename: async () => {
          const err = new Error('EXDEV') as NodeJS.ErrnoException;
          err.code = 'EXDEV';
          throw err;
        },
      });
      expect(outcome.ok).toBe(false);
      expect(mkdirInParent).toBe(false);
    } finally {
      await rm(tmp, { recursive: true, force: true });
    }
  });
});

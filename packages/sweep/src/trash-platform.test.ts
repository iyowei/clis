/**
 * 跨平台回收站深水区与配置迁移原子性加固测试:
 * - Linux Freedesktop Trash 1.0 `$topdir/.Trash/$uid` & `$topdir/.Trash-$uid` 跨挂载点 EXDEV 恢复与软链防线;
 * - Windows 深层子路径 >= 260 字符前置拦截、失败权限回滚及 Windows 真机回收站实测 (`windows-latest`);
 * - migrate 旧源路径符号链接拦截与目标配置原子写盘验证。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { type Stats, existsSync } from 'node:fs';
import {
  chmod,
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  realpath,
  rename,
  rm,
  symlink,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, sep } from 'node:path';

import { resolveConfigPath } from './config.ts';
import { applyMigration, detectMigration } from './migrate.ts';
import { type TrashDeps, WIN32_TRASH_MAX_PATH, moveToTrash } from './trash.ts';

const dirs: string[] = [];

async function makeTempDir(): Promise<string> {
  const raw = await mkdtemp(join(tmpdir(), 'sweep-platform-hardening-'));
  const real = await realpath(raw);
  dirs.push(real);
  return real;
}

afterEach(async () => {
  await Promise.all(
    dirs.map((dir) => rm(dir, { recursive: true, force: true })),
  );
  dirs.length = 0;
}, 30_000);

describe('Linux 跨挂载点 $topdir 回收站与防线', () => {
  test('EXDEV 跨挂载点恢复: 自动定位 $topdir 并落盘至 $topdir/.Trash-$uid (记录相对 Path)', async () => {
    const root = await makeTempDir();
    const xdgDataHome = join(root, 'xdg-home');
    const mountTop = join(root, 'mnt-data');
    const victim = join(mountTop, 'work', 'build.log');
    await mkdir(join(mountTop, 'work'), { recursive: true });
    await writeFile(victim, 'disk-data', 'utf8');

    const fixedDate = new Date(2026, 10, 21, 9, 8, 7);
    const outcome = await moveToTrash(victim, {
      platform: 'linux',
      env: { XDG_DATA_HOME: xdgDataHome },
      homedir: () => root,
      now: () => fixedDate,
      getuid: () => 1000,
      lstat: (async (p: unknown) => {
        const st = await lstat(String(p));
        const s = String(p);
        const onDataDisk = s === mountTop || s.startsWith(`${mountTop}${sep}`);
        return Object.assign(Object.create(Object.getPrototypeOf(st)), st, {
          dev: onDataDisk ? 2048 : 1,
          uid: 1000,
        });
      }) as unknown as NonNullable<TrashDeps['lstat']>,
      rename: async (from, to) => {
        if (String(to).startsWith(xdgDataHome)) {
          throw Object.assign(new Error('cross-device link'), {
            code: 'EXDEV',
          });
        }
        await rename(from, to);
      },
    });

    expect(outcome).toEqual({
      ok: true,
      target: victim,
      backend: 'linux-xdg-trash-topdir',
    });
    expect(existsSync(victim)).toBe(false);
    const topTrash = join(mountTop, '.Trash-1000');
    expect(await readFile(join(topTrash, 'files', 'build.log'), 'utf8')).toBe(
      'disk-data',
    );
    expect(
      await readFile(join(topTrash, 'info', 'build.log.trashinfo'), 'utf8'),
    ).toBe(
      '[Trash Info]\nPath=work/build.log\nDeletionDate=2026-11-21T09:08:07\n',
    );
  });

  test('EXDEV 优先使用带 sticky bit 的 $topdir/.Trash/$uid, 拒绝软链 .Trash-$uid', async () => {
    const root = await makeTempDir();
    const xdgDataHome = join(root, 'xdg-home');
    const mountTop = join(root, 'mnt-shared');
    const sharedTrash = join(mountTop, '.Trash');
    const victim = join(mountTop, 'cache.bin');
    await mkdir(sharedTrash, { recursive: true });
    await writeFile(victim, 'shared-ok', 'utf8');

    const okSticky = await moveToTrash(victim, {
      platform: 'linux',
      env: { XDG_DATA_HOME: xdgDataHome },
      homedir: () => root,
      getuid: () => 501,
      lstat: (async (p: unknown) => {
        const st = await lstat(String(p));
        const s = String(p);
        const onDataDisk = s === mountTop || s.startsWith(`${mountTop}${sep}`);
        return Object.assign(Object.create(Object.getPrototypeOf(st)), st, {
          dev: onDataDisk ? 4096 : 1,
          mode: s === sharedTrash ? 0o41777 : st.mode,
          uid: 501,
        });
      }) as unknown as NonNullable<TrashDeps['lstat']>,
      rename: async (from, to) => {
        if (String(to).startsWith(xdgDataHome)) {
          throw Object.assign(new Error('cross-device'), { code: 'EXDEV' });
        }
        await rename(from, to);
      },
    });
    expect(okSticky).toEqual({
      ok: true,
      target: victim,
      backend: 'linux-xdg-trash-topdir',
    });
    expect(
      await readFile(join(sharedTrash, '501', 'files', 'cache.bin'), 'utf8'),
    ).toBe('shared-ok');

    const evilMount = join(root, 'mnt-evil');
    const decoy = join(root, 'decoy');
    await mkdir(evilMount, { recursive: true });
    await mkdir(decoy, { recursive: true });
    await symlink(decoy, join(evilMount, '.Trash-501'), 'dir');
    const survivor = join(evilMount, 'keep.txt');
    await writeFile(survivor, 'safe', 'utf8');

    const blocked = await moveToTrash(survivor, {
      platform: 'linux',
      env: { XDG_DATA_HOME: xdgDataHome },
      homedir: () => root,
      getuid: () => 501,
      lstat: (async (p: unknown) => {
        const st = await lstat(String(p));
        const s = String(p);
        const onDataDisk =
          s === evilMount || s.startsWith(`${evilMount}${sep}`);
        return Object.assign(Object.create(Object.getPrototypeOf(st)), st, {
          dev: onDataDisk ? 8192 : 1,
          uid: s.startsWith(xdgDataHome) ? 501 : st.uid,
        });
      }) as unknown as NonNullable<TrashDeps['lstat']>,
      rename: async () => {
        throw Object.assign(new Error('cross-device'), { code: 'EXDEV' });
      },
    });
    expect(blocked).toMatchObject({
      ok: false,
      code: 'TRASH_FAILED',
      errno: 'EXDEV',
    });
    expect(await readFile(survivor, 'utf8')).toBe('safe');

    // 他人属主的 .Trash-$uid 同样拒绝 (防多用户卷劫持)
    const foreignMount = join(root, 'mnt-foreign');
    await mkdir(join(foreignMount, '.Trash-501'), { recursive: true });
    const foreignFile = join(foreignMount, 'owned-by-me.txt');
    await writeFile(foreignFile, 'intact', 'utf8');
    const foreignBlocked = await moveToTrash(foreignFile, {
      platform: 'linux',
      env: { XDG_DATA_HOME: xdgDataHome },
      homedir: () => root,
      getuid: () => 501,
      lstat: (async (p: unknown) => {
        const st = await lstat(String(p));
        const s = String(p);
        const onDataDisk =
          s === foreignMount || s.startsWith(`${foreignMount}${sep}`);
        return Object.assign(Object.create(Object.getPrototypeOf(st)), st, {
          dev: onDataDisk ? 16384 : 1,
          uid: s.endsWith('.Trash-501') ? 999 : 501,
        });
      }) as unknown as NonNullable<TrashDeps['lstat']>,
      rename: async () => {
        throw Object.assign(new Error('cross-device'), { code: 'EXDEV' });
      },
    });
    expect(foreignBlocked).toMatchObject({
      ok: false,
      code: 'TRASH_FAILED',
      errno: 'EXDEV',
    });
    expect(await readFile(foreignFile, 'utf8')).toBe('intact');
  });
});

describe('Windows 深层路径预检、权限回滚与真机回收站', () => {
  test('深层子路径 >= 260 字符前置拦截, 零 chmod 且零调用 PowerShell', async () => {
    const rootTarget = 'C:\\ws\\proj\\node_modules';
    const deepName = 'x'.repeat(WIN32_TRASH_MAX_PATH - rootTarget.length);
    let chmodCalled = false;
    let execCalled = false;
    const makeStat = (isDir: boolean): Stats =>
      ({
        isDirectory: () => isDir,
        isFile: () => !isDir,
        isSymbolicLink: () => false,
        mode: isDir ? 0o40555 : 0o100444,
      }) as Stats;

    const blocked = await moveToTrash(rootTarget, {
      platform: 'win32',
      env: { SystemRoot: 'C:\\Windows' },
      existsSync: () => true,
      lstat: (async () => makeStat(true)) as unknown as NonNullable<
        TrashDeps['lstat']
      >,
      readdir: (async () => [
        { name: deepName, isSymbolicLink: () => false },
      ]) as unknown as NonNullable<TrashDeps['readdir']>,
      chmod: async () => {
        chmodCalled = true;
      },
      execFile: async () => {
        execCalled = true;
        return { code: 0, stdout: '', stderr: '' };
      },
    });
    expect(blocked).toMatchObject({
      ok: false,
      target: rootTarget,
      code: 'TRASH_FAILED',
      errno: 'ENAMETOOLONG',
    });
    expect(chmodCalled).toBe(false);
    expect(execCalled).toBe(false);
  });

  test('PowerShell 回收站失败时回滚此前放宽的只读权限', async () => {
    const fileTarget = 'C:\\ws\\readonly.log';
    const chmodLog: Array<{ path: string; mode: number }> = [];
    const failed = await moveToTrash(fileTarget, {
      platform: 'win32',
      env: { SystemRoot: 'C:\\Windows' },
      existsSync: () => true,
      lstat: (async () => ({
        isDirectory: () => false,
        isFile: () => true,
        isSymbolicLink: () => false,
        mode: 0o100444,
      })) as unknown as NonNullable<TrashDeps['lstat']>,
      chmod: async (p, mode) => {
        chmodLog.push({ path: String(p), mode: Number(mode) });
      },
      execFile: async () => ({ code: 1, stdout: '', stderr: 'recycle denied' }),
    });
    expect(failed).toMatchObject({ ok: false, code: 'TRASH_FAILED' });
    expect(chmodLog).toEqual([
      { path: fileTarget, mode: 0o666 },
      { path: fileTarget, mode: 0o444 },
    ]);
  });

  test.skipIf(process.platform !== 'win32')(
    'Windows 真机回收站实测: 普通文件与含只读子文件的目录可成功移入回收站',
    async () => {
      const root = await makeTempDir();
      const singleFile = join(root, 'real-trash.log');
      const nestedDir = join(root, 'real-trash-dir');
      const roChild = join(nestedDir, 'locked.txt');
      await writeFile(singleFile, 'win-trash-file', 'utf8');
      await mkdir(nestedDir, { recursive: true });
      await writeFile(roChild, 'win-trash-ro', 'utf8');
      await chmod(roChild, 0o444);

      const fileRes = await moveToTrash(singleFile);
      expect(fileRes).toEqual({
        ok: true,
        target: singleFile,
        backend: 'win32-powershell-vb',
      });
      expect(existsSync(singleFile)).toBe(false);

      const dirRes = await moveToTrash(nestedDir);
      expect(dirRes).toEqual({
        ok: true,
        target: nestedDir,
        backend: 'win32-powershell-vb',
      });
      expect(existsSync(nestedDir)).toBe(false);
    },
    150_000,
  );
});

describe('migrate 旧源路径符号链接拦截与原子落盘', () => {
  test('旧源路径为符号链接时 detectMigration 报 unsupported 且原子写不残留 .tmp 文件', async () => {
    const home = await makeTempDir();
    const realLegacy = join(home, 'external-v1.json');
    await writeFile(realLegacy, JSON.stringify({ roots: ['/work/a'] }), 'utf8');
    const legacyDir = join(home, '.config', 'sweep-node-modules');
    await mkdir(legacyDir, { recursive: true });
    await symlink(realLegacy, join(legacyDir, 'config.json'));

    const resolved = resolveConfigPath({
      platform: 'darwin',
      homedir: home,
      env: {},
    });
    const detected = await detectMigration(resolved, {
      platform: 'darwin',
      homedir: home,
      env: {},
    });
    expect(detected.state).toBe('unsupported');
    if (detected.state === 'unsupported') {
      expect(detected.reason).toContain('符号链接');
    }

    const inPlace = join(home, 'atomic', 'config.json');
    await mkdir(join(home, 'atomic'), { recursive: true });
    await writeFile(
      inPlace,
      JSON.stringify({ roots: ['/work/atomic'] }),
      'utf8',
    );
    const plan = await detectMigration(
      { path: inPlace, source: 'flag' },
      { homedir: home },
    );
    expect(plan.state).toBe('migratable');
    if (plan.state === 'migratable') {
      await applyMigration(plan, {
        now: () => new Date(2026, 10, 20, 9, 8, 7),
      });
      const files = await readdir(join(home, 'atomic'));
      expect(files.some((f) => f.includes('.tmp.'))).toBe(false);
    }
  });
});

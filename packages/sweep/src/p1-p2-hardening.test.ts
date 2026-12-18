/**
 * P1/P2 安全与健壮性加固回归 (guard / migrate / trash-linux / size-du / scan APFS / 嵌套根 / config):
 * - general 模式拒绝符号链接原始目标与跨叶名 realpath 重定向;
 * - 迁移备份与临时配置显式 0600;
 * - Linux 主 XDG 回收站 files/info 非软链 + 当前 uid 属主校验;
 * - du 子进程超时/取消击杀降级;
 * - macOS APFS 大小写变体 `.GRADLE`/`.NPM`/`.TRASH` 排除与 home `.GRADLE` 保护;
 * - 嵌套根父子命中去除与删除串行化;
 * - Win32 盘符相对根 (`C:` / `C:foo`) 配置校验拦截。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import {
  chmod,
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  realpath,
  rename,
  rm,
  stat,
  symlink,
  unlink,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { parseV2ConfigObject } from './config-validate.ts';
import { DEFAULT_EXCLUDE } from './config.ts';
import { removeTargets } from './delete.ts';
import { nativeStyle, validateTargets } from './guard.ts';
import { applyMigration, detectMigration } from './migrate.ts';
import { createParallelScanner } from './scan-parallel.ts';
import { createDuSizer } from './size-du.ts';
import { createSweeper } from './sweep.ts';
import { trashLinuxXdg } from './trash-linux.ts';

const dirs: string[] = [];

async function makeTempDir(prefix: string): Promise<string> {
  const raw = await mkdtemp(join(tmpdir(), prefix));
  const real = await realpath(raw);
  dirs.push(real);
  return real;
}

afterEach(async () => {
  await Promise.all(
    dirs.map((dir) => rm(dir, { recursive: true, force: true })),
  );
  dirs.length = 0;
}, 20_000);

describe('P1 guard general 模式跨叶名重定向与实体形态复核', () => {
  test('符号链接原始目标与跨叶名 realpath 重定向均被拒', async () => {
    const root = await makeTempDir('sweep-p1-guard-');
    const originalTarget = join(root, 'proj', 'node_modules');
    const victimBuild = join(root, 'victim', 'build');
    const realNodeModules = join(root, 'real', 'node_modules');
    await mkdir(join(root, 'proj'), { recursive: true });
    await mkdir(victimBuild, { recursive: true });
    await mkdir(realNodeModules, { recursive: true });

    // 原始末段 node_modules 被换成指向 build 的软链 (跨叶名)
    await symlink(victimBuild, originalTarget, 'dir');
    const crossLeaf = await validateTargets([originalTarget], {
      roots: [root],
      home: null,
      allowGeneralTargets: true,
      allowedLeaf: (leaf) => leaf === 'node_modules' || leaf === 'build',
    });
    expect(crossLeaf.accepted).toEqual([]);
    expect(crossLeaf.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');

    // 同叶名软链指向根内另一目录: 原始 lstat 为符号链接 (other) 按 TOCTOU 拒绝
    await rm(originalTarget, { force: true });
    await symlink(realNodeModules, originalTarget, 'dir');
    const sameLeaf = await validateTargets([originalTarget], {
      roots: [root],
      home: null,
      allowGeneralTargets: true,
      allowedLeaf: (leaf) => leaf === 'node_modules',
    });
    expect(sameLeaf.accepted).toEqual([]);
    expect(sameLeaf.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');
  });

  test('expectedKinds 与原始 lstat 实体类型不符时拒绝', async () => {
    const root = await makeTempDir('sweep-p1-kind-');
    const target = join(root, 'app', 'artifact');
    await mkdir(join(root, 'app'), { recursive: true });
    await writeFile(target, 'file-not-dir', 'utf8');
    const expectedKinds = new Map<string, 'dir' | 'file'>([[target, 'dir']]);
    const result = await validateTargets([target], {
      roots: [root],
      home: null,
      allowGeneralTargets: true,
      expectedKinds: expectedKinds as never,
    });
    expect(result.accepted).toEqual([]);
    expect(result.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');
  });

  test('sweeper TOCTOU: 符号链接替换目标与跨叶名重定向均整批拒绝且不删真实目标', async () => {
    const root = await makeTempDir('sweep-p1-sweep-toctou-');
    const original = join(root, 'alpha', 'node_modules');
    const realParent = join(root, 'real-dir');
    const realTarget = join(realParent, 'node_modules');
    await mkdir(join(root, 'alpha'), { recursive: true });
    await writeFile(join(root, 'alpha', 'package.json'), '{}\n', 'utf8');
    await mkdir(original, { recursive: true });
    const sweeper = createSweeper({ roots: [root], exclude: [] });
    const report = await sweeper.run({
      onProgress: (event) => {
        if (
          event.kind === 'phase' &&
          event.phase === 'plan' &&
          event.status === 'done'
        ) {
          mkdirSync(realParent, { recursive: true });
          renameSync(original, realTarget);
          symlinkSync(realTarget, original, 'dir');
        }
      },
    });
    expect(report.status).toBe('rejected');
    expect(report.removal).toBeUndefined();
    expect(report.validation?.mappings).toEqual([]);
    expect(report.validation?.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');
    expect(existsSync(realTarget)).toBe(true);
  });

  test('sweeper TOCTOU: 根内 foo.log 被换成指向 victim.log 的软链时拒绝', async () => {
    const root = await makeTempDir('sweep-p1-sweep-leaf-');
    const original = join(root, 'alpha', 'foo.log');
    const victim = join(root, 'victim.log');
    await mkdir(join(root, 'alpha'), { recursive: true });
    writeFileSync(original, 'original-data', 'utf8');
    const sweeper = createSweeper({
      roots: [root],
      exclude: [],
      presets: {},
      rules: [{ name: 'logs', kind: 'file', match: '*.log', action: 'delete' }],
    });
    const report = await sweeper.run({
      onProgress: (event) => {
        if (
          event.kind === 'phase' &&
          event.phase === 'plan' &&
          event.status === 'done'
        ) {
          rmSync(original, { force: true });
          writeFileSync(victim, 'victim-data', 'utf8');
          symlinkSync(victim, original, 'file');
        }
      },
    });
    expect(report.status).toBe('rejected');
    expect(report.removal).toBeUndefined();
    expect(report.validation?.rejected[0]?.code).toBe('GUARD_INVALID_LEAF');
    expect(existsSync(victim)).toBe(true);
  });
});

describe('P1 migrate 权限位与 Linux XDG 回收站防线', () => {
  test.skipIf(process.platform === 'win32')(
    'applyMigration 备份与新配置显式 0600',
    async () => {
      const home = await makeTempDir('sweep-p1-migrate-');
      const configPath = join(home, '.config', 'sweep', 'config.json');
      await mkdir(join(home, '.config', 'sweep'), { recursive: true });
      await writeFile(
        configPath,
        `${JSON.stringify({ roots: [home] }, null, 2)}\n`,
        'utf8',
      );
      const detected = await detectMigration(
        { path: configPath, source: 'flag' },
        { homedir: home },
      );
      expect(detected.state).toBe('migratable');
      if (detected.state !== 'migratable') return;
      const applied = await applyMigration(detected, {
        now: () => new Date(2026, 10, 20, 9, 8, 7),
      });
      const backupMode = (await stat(applied.backupPath)).mode % 0o1000;
      const targetMode = (await stat(configPath)).mode % 0o1000;
      expect(backupMode).toBe(0o600);
      expect(targetMode).toBe(0o600);
    },
  );

  test.skipIf(process.platform === 'win32')(
    'Linux 主 XDG 回收站拒绝符号链接 files 目录并保留原文件',
    async () => {
      const root = await makeTempDir('sweep-p1-trash-symlink-');
      const xdgDataHome = join(root, 'xdg-data');
      const trashRoot = join(xdgDataHome, 'Trash');
      const decoy = join(root, 'decoy');
      const victim = join(root, 'precious.log');
      await mkdir(trashRoot, { recursive: true });
      await mkdir(decoy, { recursive: true });
      await symlink(decoy, join(trashRoot, 'files'), 'dir');
      await writeFile(victim, 'must-survive', 'utf8');

      const outcome = await trashLinuxXdg(victim, {
        env: { XDG_DATA_HOME: xdgDataHome },
        homedir: () => root,
        now: () => new Date(2026, 10, 20, 14, 30, 5),
        getuid: () => process.getuid?.() ?? -1,
        mkdir,
        writeFile,
        unlink,
        lstat,
        rename,
      });
      expect(outcome).toMatchObject({ ok: false, code: 'TRASH_FAILED' });
      expect(await readFile(victim, 'utf8')).toBe('must-survive');
    },
  );

  test('Linux 主 XDG 回收站拒绝他属主 files 目录并保留原文件', async () => {
    const root = await makeTempDir('sweep-p1-trash-uid-');
    const xdgDataHome = join(root, 'xdg-data');
    const victim = join(root, 'precious.log');
    await writeFile(victim, 'must-survive', 'utf8');

    const outcome = await trashLinuxXdg(victim, {
      env: { XDG_DATA_HOME: xdgDataHome },
      homedir: () => root,
      now: () => new Date(2026, 10, 20, 14, 30, 5),
      getuid: () => 501,
      mkdir,
      writeFile,
      unlink,
      rename,
      lstat: (async (p: Parameters<typeof lstat>[0]) => {
        const st = await lstat(p);
        const s = String(p);
        return Object.assign(Object.create(Object.getPrototypeOf(st)), st, {
          uid: s.startsWith(xdgDataHome) ? 999 : st.uid,
        });
      }) as typeof lstat,
    });
    expect(outcome).toMatchObject({
      ok: false,
      code: 'TRASH_FAILED',
      errno: 'EPERM',
    });
    expect(await readFile(victim, 'utf8')).toBe('must-survive');
  });
});

describe('P1 du 子进程超时与取消击杀', () => {
  const canRunShell = process.platform !== 'win32';

  async function makeSlowDu(): Promise<string> {
    const dir = await makeTempDir('sweep-p1-du-');
    const bin = join(dir, 'du');
    await writeFile(bin, '#!/bin/sh\nexec sleep 5\n');
    await chmod(bin, 0o755);
    return bin;
  }

  test.skipIf(!canRunShell)(
    'du 超时击杀慢子进程并整批降级',
    async () => {
      const bin = await makeSlowDu();
      const started = Date.now();
      const result = await createDuSizer(bin, 128 * 1024, {
        timeoutMs: 120,
        killGraceMs: 40,
      }).measure(['/w/slow/node_modules'], { locale: 'en' });
      expect(Date.now() - started).toBeLessThan(4_000);
      expect(result.entries).toEqual([]);
      expect(result.unmeasured.map((item) => item.target)).toEqual([
        '/w/slow/node_modules',
      ]);
      expect(result.warnings[0]?.code).toBe('SIZE_DU_UNAVAILABLE');
    },
    20_000,
  );

  test.skipIf(!canRunShell)(
    'du 取消信号击杀子进程并抛 CANCELLED',
    async () => {
      const bin = await makeSlowDu();
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), 100);
      const started = Date.now();
      try {
        await expect(
          createDuSizer(bin, 128 * 1024, {
            timeoutMs: 10_000,
            killGraceMs: 40,
          }).measure(['/w/slow/node_modules'], {
            signal: controller.signal,
            locale: 'en',
          }),
        ).rejects.toMatchObject({ code: 'CANCELLED' });
      } finally {
        clearTimeout(timer);
      }
      expect(Date.now() - started).toBeLessThan(4_000);
    },
    20_000,
  );
});

describe('P2 扫描 APFS 大小写排除与嵌套根父子目标', () => {
  test.skipIf(process.platform !== 'darwin')(
    'macOS APFS: .GRADLE/.NPM/.TRASH 命中默认排除, home .GRADLE 不被规则命中',
    async () => {
      const root = await makeTempDir('sweep-p2-apfs-');
      const fakeHome = join(root, 'home');
      await mkdir(fakeHome, { recursive: true });
      for (const dir of [
        join(fakeHome, '.NPM', 'tool', 'node_modules'),
        join(fakeHome, '.TRASH', 'bin', 'node_modules'),
        join(fakeHome, '.GRADLE', 'caches', 'node_modules'),
      ]) {
        await mkdir(dir, { recursive: true });
        await writeFile(join(dir, '..', 'package.json'), '{}\n', 'utf8');
      }
      await writeFile(join(fakeHome, 'build.gradle'), '// bait\n', 'utf8');

      const scanner = createParallelScanner();
      const defaultScan = await scanner.scan({
        roots: [fakeHome],
        home: fakeHome,
        exclude: [...DEFAULT_EXCLUDE],
        excludeExplicit: false,
        include: [],
        presets: { node: {}, java: {} },
        rules: [{ name: 'grad', kind: 'dir', match: '.G*', action: 'delete' }],
      });
      expect(defaultScan.hits).toEqual([]);

      const explicitScan = await scanner.scan({
        roots: [fakeHome],
        home: fakeHome,
        exclude: [],
        excludeExplicit: true,
        include: [],
        presets: {},
        rules: [{ name: 'grad', kind: 'dir', match: '.G*', action: 'delete' }],
      });
      expect(
        explicitScan.hits.some((hit) => hit.target.endsWith('.GRADLE')),
      ).toBe(false);
    },
  );

  test('嵌套根父子命中只保留外层目标, 且 removeTargets 嵌套目标串行无失败', async () => {
    const root = await makeTempDir('sweep-p2-nested-');
    const parent = join(root, 'proj', 'node_modules');
    const innerRoot = join(parent, 'pkg');
    const childTarget = join(innerRoot, 'sub', 'node_modules');
    await mkdir(childTarget, { recursive: true });
    await writeFile(join(root, 'proj', 'package.json'), '{}\n', 'utf8');
    await writeFile(join(innerRoot, 'sub', 'package.json'), '{}\n', 'utf8');

    const scan = await createParallelScanner().scan({
      roots: [root, innerRoot],
      exclude: [],
      include: [],
      presets: { node: {} },
    });
    expect(scan.hits.map((hit) => hit.target)).toEqual([parent]);

    const removal = await removeTargets([parent, childTarget], {
      roots: [{ configured: root, real: root }],
      allowGeneralTargets: true,
      style: nativeStyle(),
    });
    expect(removal.failed).toEqual([]);
    expect(removal.removed.length + removal.missing.length).toBe(2);
    await expect(lstat(parent)).rejects.toThrow();
  });
});

describe('P2 Win32 drive-relative 根拦截', () => {
  test('parseV2ConfigObject 拒绝 C: / C:foo 盘符相对根, 放行 C:\\Users\\demo', () => {
    for (const bad of ['C:', 'C:foo', 'c:bar']) {
      const explicit = parseV2ConfigObject(
        { version: 2, roots: [bad] },
        '/Users/demo',
        DEFAULT_EXCLUDE,
        'en',
      );
      expect(explicit.ok, bad).toBe(false);
      const fallback = parseV2ConfigObject(
        { version: 2 },
        bad,
        DEFAULT_EXCLUDE,
        'en',
      );
      expect(fallback.ok, bad).toBe(false);
    }
    const good = parseV2ConfigObject(
      { version: 2, roots: ['C:\\Users\\demo'] },
      '/Users/demo',
      DEFAULT_EXCLUDE,
    );
    expect(good.ok).toBe(true);
  });
});

/**
 * `runSelfUpdate` 源码软链态端到端状态机与红蓝边界闭环测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readlinkSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';

import { type PackageMeta, runSelfUpdate } from './update.ts';

const IS_WIN = process.platform === 'win32';
const DIR_SYMLINK_TYPE: 'junction' | undefined = IS_WIN
  ? 'junction'
  : undefined;
const BIN_EXT = IS_WIN ? '.cmd' : '';
const BUN_EXE = IS_WIN ? 'bun.exe' : 'bun';

function captureIo(): {
  io: { out: (l: string) => void; err: (l: string) => void };
  out: string[];
  err: string[];
} {
  const out: string[] = [];
  const err: string[] = [];
  return {
    io: { out: (l) => out.push(l), err: (l) => err.push(l) },
    out,
    err,
  };
}

function tryFileSymlink(target: string, linkPath: string): boolean {
  try {
    symlinkSync(target, linkPath);
    return true;
  } catch (err) {
    if (IS_WIN && (err as NodeJS.ErrnoException).code === 'EPERM') return false;
    throw err;
  }
}

function setupRepoAndLinks(): {
  root: string;
  repoPkg: string;
  localBinDir: string;
  localLink: string;
  bunHome: string;
  bunBinDir: string;
  bunPkgLink: string;
  bunBinLink: string;
  hasFileSymlinks: boolean;
  meta: PackageMeta;
} {
  const root = mkdtempSync(join(tmpdir(), 'cli-updater-flow-'));
  const repoPkg = join(root, 'repo', 'packages', 'fan-cli');
  const localBinDir = join(root, 'local-bin');
  const bunHome = join(root, 'bun-home');
  const bunBinDir = join(bunHome, 'bin');
  const bunGlobalPkgParent = join(
    bunHome,
    'install',
    'global',
    'node_modules',
    '@iyowei',
  );

  mkdirSync(join(repoPkg, 'src'), { recursive: true });
  mkdirSync(join(repoPkg, 'bin'), { recursive: true });
  mkdirSync(localBinDir, { recursive: true });
  mkdirSync(bunBinDir, { recursive: true });
  mkdirSync(bunGlobalPkgParent, { recursive: true });

  writeFileSync(join(repoPkg, 'src', 'cli.ts'), '// entry\n');
  const repoBin = join(repoPkg, 'bin', `fan${BIN_EXT}`);
  writeFileSync(repoBin, IS_WIN ? '@echo off\n' : '#!/bin/sh\n');
  writeFileSync(
    join(repoPkg, 'package.json'),
    JSON.stringify({ name: '@iyowei/fan-cli', version: '1.5.0' }),
  );
  const bunExePath = join(bunBinDir, BUN_EXE);
  writeFileSync(bunExePath, IS_WIN ? 'stub-bun' : '#!/bin/sh\n');
  if (!IS_WIN) {
    chmodSync(repoBin, 0o755);
    chmodSync(bunExePath, 0o755);
  }

  const bunPkgLink = join(bunGlobalPkgParent, 'fan-cli');
  symlinkSync(repoPkg, bunPkgLink, DIR_SYMLINK_TYPE);

  const localLink = join(localBinDir, `fan${BIN_EXT}`);
  const bunBinLink = join(bunBinDir, `fan${BIN_EXT}`);
  const okLocal = tryFileSymlink(repoBin, localLink);
  const okBunBin = tryFileSymlink(
    IS_WIN
      ? join(bunGlobalPkgParent, 'fan-cli', 'bin', `fan${BIN_EXT}`)
      : '../install/global/node_modules/@iyowei/fan-cli/bin/fan',
    bunBinLink,
  );

  return {
    root,
    repoPkg,
    localBinDir,
    localLink,
    bunHome,
    bunBinDir,
    bunPkgLink,
    bunBinLink,
    hasFileSymlinks: okLocal && okBunBin,
    meta: {
      name: '@iyowei/fan-cli',
      version: '1.5.0',
      isPrivate: false,
      rawPackageRoot: repoPkg,
      packageRoot: repoPkg,
    },
  };
}

describe('runSelfUpdate 源码软链态真机闭环与回滚', () => {
  test('~/.local/bin 与 bun link 混合态切换全局最新版, 同路径重装不误报 PATH 缺失', async () => {
    const fx = setupRepoAndLinks();
    if (!fx.hasFileSymlinks) {
      rmSync(fx.root, { recursive: true, force: true });
      return;
    }

    try {
      const env: NodeJS.ProcessEnv = {
        PATH: [fx.localBinDir, fx.bunBinDir].join(delimiter),
        BUN_INSTALL: fx.bunHome,
      };
      const { io, out, err } = captureIo();
      const code = await runSelfUpdate({
        binName: 'fan',
        meta: fx.meta,
        argv: [],
        io,
        deps: {
          platform: process.platform,
          env,
          homeDir: fx.root,
          fetchLatest: async (_pkg, reg) => ({
            ok: true,
            version: '1.5.1',
            registry: reg,
          }),
          execPlan: (plan) => {
            expect(plan.displayCommand).toContain(
              'bun add -g @iyowei/fan-cli@1.5.1',
            );
            expect(existsSync(fx.bunPkgLink)).toBe(false);
            expect(existsSync(fx.bunBinLink)).toBe(false);
            expect(lstatSync(fx.localLink).isSymbolicLink()).toBe(true);

            const globalBinDir = join(
              fx.bunHome,
              'install',
              'global',
              'node_modules',
              '@iyowei',
              'fan-cli',
              'bin',
            );
            mkdirSync(globalBinDir, { recursive: true });
            const target = join(globalBinDir, `fan${BIN_EXT}`);
            writeFileSync(target, IS_WIN ? '@echo off\n' : '#!/bin/sh\n');
            if (!IS_WIN) chmodSync(target, 0o755);
            tryFileSymlink(target, fx.bunBinLink);
            return { status: 0, durationMs: 25 };
          },
        },
      });

      expect(code).toBe(0);
      expect(err).toEqual([]);
      expect(existsSync(fx.localLink)).toBe(false);
      expect(existsSync(fx.bunBinLink)).toBe(true);
      expect(existsSync(join(fx.repoPkg, 'src', 'cli.ts'))).toBe(true);
      expect(readFileSync(join(fx.repoPkg, 'package.json'), 'utf8')).toContain(
        '"1.5.0"',
      );
      const joined = out.join('\n');
      expect(joined).toContain('本地源码软链态');
      expect(joined).toContain('已卸载源码软链');
      expect(joined).not.toContain('未找到 fan');
      expect(joined).not.toContain('版本阴影');
      expect(joined).not.toContain('原安装目录');
      if (!IS_WIN) expect(joined).toContain('hash -r');
    } finally {
      rmSync(fx.root, { recursive: true, force: true });
    }
  });

  test('--check 严格只读; 安装失败自动回滚预卸载的 bun link 软链', async () => {
    const fx = setupRepoAndLinks();
    if (!fx.hasFileSymlinks) {
      rmSync(fx.root, { recursive: true, force: true });
      return;
    }
    try {
      const env: NodeJS.ProcessEnv = {
        PATH: [fx.localBinDir, fx.bunBinDir].join(delimiter),
        BUN_INSTALL: fx.bunHome,
      };
      const checkIo = captureIo();
      const checkCode = await runSelfUpdate({
        binName: 'fan',
        meta: fx.meta,
        argv: ['--check'],
        io: checkIo.io,
        deps: {
          platform: process.platform,
          env,
          homeDir: fx.root,
          fetchLatest: async (_pkg, reg) => ({
            ok: true,
            version: '1.5.1',
            registry: reg,
          }),
          execPlan: () => {
            throw new Error('must not run during --check');
          },
        },
      });
      expect(checkCode).toBe(0);
      expect(lstatSync(fx.localLink).isSymbolicLink()).toBe(true);
      expect(lstatSync(fx.bunPkgLink).isSymbolicLink()).toBe(true);

      let sawPreUnlink = false;
      const failIo = captureIo();
      const failCode = await runSelfUpdate({
        binName: 'fan',
        meta: fx.meta,
        argv: [],
        io: failIo.io,
        deps: {
          platform: process.platform,
          env,
          homeDir: fx.root,
          fetchLatest: async (_pkg, reg) => ({
            ok: true,
            version: '1.5.1',
            registry: reg,
          }),
          execPlan: () => {
            sawPreUnlink =
              !existsSync(fx.bunPkgLink) && !existsSync(fx.bunBinLink);
            return { status: 1, capturedOutput: 'simulated failure' };
          },
        },
      });
      expect(failCode).toBe(1);
      expect(sawPreUnlink).toBe(true);
      expect(lstatSync(fx.localLink).isSymbolicLink()).toBe(true);
      expect(lstatSync(fx.bunPkgLink).isSymbolicLink()).toBe(true);
      expect(lstatSync(fx.bunBinLink).isSymbolicLink()).toBe(true);
      expect(readlinkSync(fx.bunPkgLink)).toBe(fx.repoPkg);
    } finally {
      rmSync(fx.root, { recursive: true, force: true });
    }
  });
});

describe('runSelfUpdate 源码软链态状态机边界对照', () => {
  test('同版本 (1.5.1 === 1.5.1) 与 ephemeral + --pm 同版本放行切换; local > remote 无 --force 拒绝降级', async () => {
    const repoPkg = '/Users/dev/clis/packages/fan-cli';
    const localLink = '/Users/dev/.local/bin/fan';

    let upgraded1 = false;
    const removed1: string[] = [];
    const r1 = captureIo();
    const c1 = await runSelfUpdate({
      binName: 'fan',
      meta: {
        name: '@iyowei/fan-cli',
        version: '1.5.1',
        isPrivate: false,
        rawPackageRoot: repoPkg,
        packageRoot: repoPkg,
      },
      argv: [],
      io: r1.io,
      deps: {
        platform: 'darwin',
        homeDir: '/Users/dev',
        env: { PATH: '/Users/dev/.local/bin:/Users/dev/.bun/bin' },
        pathExists: (p) => p === `${repoPkg}/src/cli.ts`,
        isFile: (p) =>
          p === '/Users/dev/.bun/bin/bun' ||
          p === '/Users/dev/.bun/bin/fan' ||
          (!removed1.includes(p) && p === localLink),
        isSymlink: (p) => !removed1.includes(p) && p === localLink,
        readlink: () => `${repoPkg}/bin/fan`,
        realpath: (p) => (p === localLink ? `${repoPkg}/bin/fan` : p),
        unlink: (p) => {
          removed1.push(p);
        },
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.5.1',
          registry: reg,
        }),
        execPlan: () => {
          upgraded1 = true;
          return { status: 0 };
        },
      },
    });
    expect(c1).toBe(0);
    expect(upgraded1).toBe(true);
    expect(removed1).toEqual([localLink]);

    let upgraded2 = false;
    const removed2: string[] = [];
    const r2 = captureIo();
    const c2 = await runSelfUpdate({
      binName: 'fan',
      meta: {
        name: '@iyowei/fan-cli',
        version: '1.6.0-dev',
        isPrivate: false,
        rawPackageRoot: repoPkg,
        packageRoot: repoPkg,
      },
      argv: [],
      io: r2.io,
      deps: {
        platform: 'darwin',
        homeDir: '/Users/dev',
        env: { PATH: '/Users/dev/.local/bin:/Users/dev/.bun/bin' },
        pathExists: (p) => p === `${repoPkg}/src/cli.ts`,
        isFile: (p) => p === '/Users/dev/.bun/bin/bun' || p === localLink,
        isSymlink: (p) => p === localLink,
        readlink: () => `${repoPkg}/bin/fan`,
        realpath: (p) => (p === localLink ? `${repoPkg}/bin/fan` : p),
        unlink: (p) => {
          removed2.push(p);
        },
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.5.1',
          registry: reg,
        }),
        execPlan: () => {
          upgraded2 = true;
          return { status: 0 };
        },
      },
    });
    expect(c2).toBe(0);
    expect(upgraded2).toBe(false);
    expect(removed2).toEqual([]);
    expect(r2.out.join('\n')).toContain('高于远端已发布版本');
    expect(r2.out.join('\n')).toContain('--force');

    let upgraded3 = false;
    const r3 = captureIo();
    const c3 = await runSelfUpdate({
      binName: 'fan',
      meta: {
        name: '@iyowei/fan-cli',
        version: '1.5.1',
        isPrivate: false,
        rawPackageRoot:
          '/tmp/bunx-501-@iyowei/fan-cli@1.5.1/node_modules/@iyowei/fan-cli',
        packageRoot:
          '/tmp/bunx-501-@iyowei/fan-cli@1.5.1/node_modules/@iyowei/fan-cli',
      },
      argv: ['--pm', 'bun'],
      io: r3.io,
      deps: {
        platform: 'darwin',
        homeDir: '/Users/dev',
        env: { PATH: '/Users/dev/.bun/bin' },
        pathExists: () => false,
        isFile: (p) => p === '/Users/dev/.bun/bin/bun',
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.5.1',
          registry: reg,
        }),
        execPlan: () => {
          upgraded3 = true;
          return { status: 0 };
        },
      },
    });
    expect(c3).toBe(0);
    expect(upgraded3).toBe(true);
    expect(r3.out.join('\n')).toContain('跨安装器迁移');
  });
});

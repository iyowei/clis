/**
 * 同包管理器原地升级 (bun -> bun 等) 零 PATH 误报阴影与遗留源码软链自动清理回归单测。
 */
import { describe, expect, test } from 'bun:test';

import { type PackageMeta, type UpdateIO, runSelfUpdate } from './update.ts';

function captureIo(): { io: UpdateIO; out: string[]; err: string[] } {
  const out: string[] = [];
  const err: string[] = [];
  return {
    io: {
      out: (line) => out.push(line),
      err: (line) => err.push(line),
    },
    out,
    err,
  };
}

describe('runSelfUpdate 同包管理器原地升级与遗留源码软链自动清理', () => {
  test('bun -> bun 原地升级后 PATH 指向已升级目录时零阴影误报, 遗留源码软链自动清理', async () => {
    const bunPkgRoot =
      '/Users/dev/.bun/install/global/node_modules/@iyowei/fan-cli';
    const bunBin = '/Users/dev/.bun/bin/fan';
    const shadowLink = '/Users/dev/.local/bin/fan';
    const repoPkg = '/Users/dev/clis/packages/fan-cli';
    let currentDiskVersion = '1.6.0';
    const unlinked: string[] = [];

    const fanBunMeta: PackageMeta = {
      name: '@iyowei/fan-cli',
      version: '1.6.0',
      isPrivate: false,
      rawPackageRoot: bunPkgRoot,
      packageRoot: bunPkgRoot,
    };

    // 1. --check 只读模式不删遗留源码软链
    const { io: checkIo, out: checkOut } = captureIo();
    const checkCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanBunMeta,
      argv: ['--check'],
      io: checkIo,
      deps: {
        platform: 'darwin',
        env: {
          BUN_INSTALL: '/Users/dev/.bun',
          PATH: '/Users/dev/.bun/bin:/Users/dev/.local/bin',
        },
        pathExists: (p) => p === `${repoPkg}/src/cli.ts`,
        isFile: (p) => p === '/Users/dev/.bun/bin/bun' || p === bunBin,
        isSymlink: (p) => p === shadowLink,
        realpath: (p) => {
          if (p === bunBin) return `${bunPkgRoot}/bin/fan.mjs`;
          if (p === shadowLink) return `${repoPkg}/bin/fan`;
          return p;
        },
        unlink: (p) => {
          unlinked.push(p);
        },
        readText: () => null,
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.8.0',
          registry: reg,
        }),
      },
    });
    expect(checkCode).toBe(0);
    expect(unlinked).toEqual([]);
    expect(checkOut.join('\n')).toContain('自动清理');

    // 2. 实际升级 (bun -> bun): 自动清理遗留源码软链, 原目录版本升至 1.8.0 时零「仍指向旧路径」误报
    const { io: upIo, out: upOut } = captureIo();
    const upCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanBunMeta,
      argv: [],
      io: upIo,
      deps: {
        platform: 'darwin',
        env: {
          BUN_INSTALL: '/Users/dev/.bun',
          PATH: '/Users/dev/.bun/bin:/Users/dev/.local/bin',
        },
        pathExists: (p) => p === `${repoPkg}/src/cli.ts`,
        isFile: (p) => p === '/Users/dev/.bun/bin/bun' || p === bunBin,
        isSymlink: (p) => p === shadowLink && !unlinked.includes(p),
        realpath: (p) => {
          if (p === bunBin) return `${bunPkgRoot}/bin/fan.mjs`;
          if (p === shadowLink) return `${repoPkg}/bin/fan`;
          return p;
        },
        unlink: (p) => {
          unlinked.push(p);
        },
        readText: (p) =>
          p === `${bunPkgRoot}/package.json`
            ? JSON.stringify({
                name: '@iyowei/fan-cli',
                version: currentDiskVersion,
              })
            : null,
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.8.0',
          registry: reg,
        }),
        execPlan: () => {
          currentDiskVersion = '1.8.0';
          return { status: 0, durationMs: 120 };
        },
      },
    });
    expect(upCode).toBe(0);
    expect(unlinked).toEqual([shadowLink]);
    const upText = upOut.join('\n');
    expect(upText).toContain('已自动清理遗留源码软链');
    expect(upText).not.toContain('仍指向旧路径');
    expect(upText).not.toContain('原安装目录');

    // 3. 原地升级若磁盘版本未变化 (如写到了另一份前缀), 仍准确报出旧路径告警
    const { io: staleIo, out: staleOut } = captureIo();
    const staleCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanBunMeta,
      argv: [],
      io: staleIo,
      deps: {
        platform: 'darwin',
        env: {
          BUN_INSTALL: '/Users/dev/.bun',
          PATH: '/Users/dev/.bun/bin',
        },
        pathExists: () => false,
        isFile: (p) => p === '/Users/dev/.bun/bin/bun' || p === bunBin,
        isSymlink: () => false,
        realpath: (p) => (p === bunBin ? `${bunPkgRoot}/bin/fan.mjs` : p),
        readText: (p) =>
          p === `${bunPkgRoot}/package.json`
            ? JSON.stringify({ name: '@iyowei/fan-cli', version: '1.6.0' })
            : null,
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.8.0',
          registry: reg,
        }),
        execPlan: () => ({ status: 0, durationMs: 120 }),
      },
    });
    expect(staleCode).toBe(0);
    expect(staleOut.join('\n')).toContain('仍指向旧路径');
  });
});

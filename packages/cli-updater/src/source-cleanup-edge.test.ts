/**
 * `runSelfUpdate` 源码软链态双副本遮蔽、私有包 404 防护与 `--pm` 跨态校验单测。
 */
import { describe, expect, test } from 'bun:test';

import { runSelfUpdate } from './update.ts';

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

describe('runSelfUpdate 源码软链态双副本遮蔽与私有包防护', () => {
  test('--pm npm 被 PATH 前位旧 bun 全局版遮蔽时精准告警; isPrivate 404 + --force 不误删软链', async () => {
    const repoPkg = '/Users/dev/clis/packages/fan-cli';
    const localLink = '/Users/dev/.local/bin/fan';
    const bunBinFan = '/Users/dev/.bun/bin/fan';
    const removed: string[] = [];
    const shadowIo = captureIo();
    const shadowCode = await runSelfUpdate({
      binName: 'fan',
      meta: {
        name: '@iyowei/fan-cli',
        version: '1.5.0',
        isPrivate: false,
        rawPackageRoot: repoPkg,
        packageRoot: repoPkg,
      },
      argv: ['--pm', 'npm'],
      io: shadowIo.io,
      deps: {
        platform: 'darwin',
        homeDir: '/Users/dev',
        env: {
          PATH: '/Users/dev/.local/bin:/Users/dev/.bun/bin:/opt/homebrew/bin',
        },
        pathExists: (p) => p === `${repoPkg}/src/cli.ts`,
        isFile: (p) =>
          p === '/opt/homebrew/bin/npm' ||
          p === bunBinFan ||
          (!removed.includes(p) && p === localLink),
        isSymlink: (p) => !removed.includes(p) && p === localLink,
        readlink: () => `${repoPkg}/bin/fan`,
        realpath: (p) => {
          if (p === localLink) return `${repoPkg}/bin/fan`;
          if (p === bunBinFan) {
            return '/Users/dev/.bun/install/global/node_modules/@iyowei/fan-cli/bin/fan.mjs';
          }
          return p;
        },
        unlink: (p) => {
          removed.push(p);
        },
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.5.1',
          registry: reg,
        }),
        execPlan: () => ({ status: 0 }),
      },
    });
    expect(shadowCode).toBe(0);
    expect(shadowIo.out.join('\n')).toContain('仍指向旧路径');
    expect(shadowIo.out.join('\n')).toContain(bunBinFan);

    let privRemoved = false;
    let privExec = false;
    const privIo = captureIo();
    const sweepPkg = '/Users/dev/clis/packages/sweep-cli';
    const sweepLink = '/Users/dev/.local/bin/sweep';
    const privCode = await runSelfUpdate({
      binName: 'sweep',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: true,
        rawPackageRoot: sweepPkg,
        packageRoot: sweepPkg,
      },
      argv: ['--pm', 'bun', '--force'],
      io: privIo.io,
      deps: {
        platform: 'darwin',
        homeDir: '/Users/dev',
        env: { PATH: '/Users/dev/.local/bin:/Users/dev/.bun/bin' },
        pathExists: (p) => p === `${sweepPkg}/src/cli.ts`,
        isFile: (p) => p === '/Users/dev/.bun/bin/bun' || p === sweepLink,
        isSymlink: (p) => p === sweepLink,
        readlink: () => `${sweepPkg}/bin/sweep`,
        realpath: (p) => (p === sweepLink ? `${sweepPkg}/bin/sweep` : p),
        unlink: () => {
          privRemoved = true;
        },
        fetchLatest: async (_pkg, reg) => ({
          ok: false,
          code: 'not-found',
          status: 404,
          message: `404 ${reg}`,
        }),
        execPlan: () => {
          privExec = true;
          return { status: 0 };
        },
      },
    });
    expect(privCode).toBe(1);
    expect(privRemoved).toBe(false);
    expect(privExec).toBe(false);
    expect(privIo.err.join('\n')).toContain('HTTP 404');
  });
});

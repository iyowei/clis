/**
 * Homebrew 安装态 (`homebrew` origin) 原生自更新、异常回退与 PATH 遮蔽复核单元测试。
 */
import { describe, expect, test } from 'bun:test';

import { HOMEBREW_RECEIPT_FILE } from './detect.ts';
import { type CommandSpec } from './executor.ts';
import { type PackageMeta, type UpdateIO, runSelfUpdate } from './update.ts';

function captureIo(): { io: UpdateIO; out: string[]; err: string[] } {
  const out: string[] = [];
  const err: string[] = [];
  return {
    io: { out: (l) => out.push(l), err: (l) => err.push(l) },
    out,
    err,
  };
}

const fanHomebrewMeta: PackageMeta = {
  name: '@iyowei/fan-cli',
  version: '1.9.0',
  isPrivate: false,
  rawPackageRoot: '/opt/homebrew/opt/fan/libexec',
  packageRoot: '/opt/homebrew/Cellar/fan/1.9.0/libexec',
};

const tapReceipt = JSON.stringify({
  homebrew_version: '4.4.0',
  source: { tap: 'iyowei/tap' },
});

const readTapOnly = (p: string): string | null =>
  p.endsWith(`/${HOMEBREW_RECEIPT_FILE}`) ? tapReceipt : null;

describe('runSelfUpdate Homebrew 检查与原生升级', () => {
  test('--check (中英双语 & --json) 零副作用汇报 brew upgrade / brew reinstall 指令', async () => {
    let executed: CommandSpec | null = null;
    const zh = captureIo();
    const zhCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--check', '--lang', 'zh'],
      io: zh.io,
      deps: {
        platform: 'darwin',
        env: {},
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
        execPlan: (plan) => {
          executed = plan;
          return { status: 0 };
        },
      },
    });
    expect(zhCode).toBe(0);
    expect(executed).toBeNull();
    expect(zh.out.join('\n')).toContain('Homebrew 安装 (iyowei/tap/fan)');
    expect(zh.out.join('\n')).toContain('brew upgrade iyowei/tap/fan');

    const en = captureIo();
    const enCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--check', '--force', '--lang', 'en'],
      io: en.io,
      deps: {
        platform: 'darwin',
        env: {},
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.9.0',
          registry: r,
        }),
      },
    });
    expect(enCode).toBe(0);
    expect(en.out.join('\n')).toContain('Homebrew (iyowei/tap/fan)');
    expect(en.out.join('\n')).toContain('brew reinstall iyowei/tap/fan');

    const js = captureIo();
    const jsonCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--check'],
      json: true,
      io: js.io,
      deps: {
        platform: 'darwin',
        env: {},
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
      },
    });
    expect(jsonCode).toBe(0);
    expect(JSON.parse(js.out.join('\n'))).toMatchObject({
      ok: true,
      checkOnly: true,
      origin: 'homebrew',
      homebrewFormula: 'iyowei/tap/fan',
      packageManager: null,
      currentVersion: '1.9.0',
      latestVersion: '1.10.0',
      updateAvailable: true,
    });
  });

  test('发现新版本优先调用 <prefix>/bin/brew upgrade 并复核 opt/<formula>/libexec/package.json', async () => {
    let executed: CommandSpec | null = null;
    const { io, out, err } = captureIo();
    const code = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--lang', 'zh'],
      io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/usr/bin:/bin' },
        isFile: (p) => p === '/opt/homebrew/bin/brew',
        pathExists: () => false,
        readText: (p) => {
          if (p.endsWith(`/${HOMEBREW_RECEIPT_FILE}`)) return tapReceipt;
          if (p === '/opt/homebrew/opt/fan/libexec/package.json') {
            return JSON.stringify({
              name: '@iyowei/fan-cli',
              version: '1.10.0',
            });
          }
          return null;
        },
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
        execPlan: (plan) => {
          executed = plan;
          return { status: 0 };
        },
      },
    });
    expect(code).toBe(0);
    expect(err).toEqual([]);
    expect(executed!.command).toBe('/opt/homebrew/bin/brew');
    expect(executed!.args).toEqual(['upgrade', 'iyowei/tap/fan']);
    expect(out.join('\n')).toContain(
      '已通过 Homebrew 更新 @iyowei/fan-cli 至 v1.10.0',
    );
  });

  test('brew upgrade 退出 0 但 Tap 未同步至新版本时发出诚实告警并引导 brew update', async () => {
    const { io, out } = captureIo();
    const code = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--lang', 'zh'],
      io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/opt/homebrew/bin:/usr/bin' },
        isFile: (p) => p === '/opt/homebrew/bin/brew',
        pathExists: () => false,
        readText: (p) => {
          if (p.endsWith(`/${HOMEBREW_RECEIPT_FILE}`)) return tapReceipt;
          if (p === '/opt/homebrew/opt/fan/libexec/package.json') {
            return JSON.stringify({
              name: '@iyowei/fan-cli',
              version: '1.9.0',
            });
          }
          return null;
        },
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
        execPlan: () => ({ status: 0 }),
      },
    });
    expect(code).toBe(0);
    expect(out.join('\n')).toContain('当前生效版本仍为 v1.9.0');
    expect(out.join('\n')).toContain(
      'brew update && brew upgrade iyowei/tap/fan',
    );
  });

  test('已是最新版本加 --force 执行 brew reinstall', async () => {
    let executed: CommandSpec | null = null;
    const { io, out } = captureIo();
    const code = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--force', '--lang', 'en'],
      io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/opt/homebrew/bin' },
        isFile: (p) => p === '/opt/homebrew/bin/brew',
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.9.0',
          registry: r,
        }),
        execPlan: (plan) => {
          executed = plan;
          return { status: 0 };
        },
      },
    });
    expect(code).toBe(0);
    expect(executed!.args).toEqual(['reinstall', 'iyowei/tap/fan']);
    expect(out.join('\n')).toContain(
      'Reinstalled @iyowei/fan-cli (v1.9.0) via Homebrew',
    );
  });
});

describe('runSelfUpdate Homebrew 故障回退与 PATH 遮蔽防护', () => {
  test('远端查询失败时普通模式给 brew upgrade 手动指引; --force 离线模式直跑 brew upgrade', async () => {
    const fail = captureIo();
    const failCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: [],
      io: fail.io,
      deps: {
        platform: 'darwin',
        env: {},
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async () => ({
          ok: false,
          code: 'network',
          message: 'timeout',
        }),
      },
    });
    expect(failCode).toBe(1);
    expect(fail.err.join('\n')).toContain('brew upgrade iyowei/tap/fan');

    let executed: CommandSpec | null = null;
    const forced = captureIo();
    const forceCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--force'],
      io: forced.io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/opt/homebrew/bin' },
        isFile: (p) => p === '/opt/homebrew/bin/brew',
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async () => ({
          ok: false,
          code: 'network',
          message: 'timeout',
        }),
        execPlan: (plan) => {
          executed = plan;
          return { status: 0 };
        },
      },
    });
    expect(forceCode).toBe(0);
    expect(executed!.args).toEqual(['upgrade', 'iyowei/tap/fan']);
    expect(forced.out.join('\n')).toContain('强制重装模式 (--force)');
  });

  test('找不到 brew 或 brew 非零退出时报错并附带手动命令与尾部输出', async () => {
    const missing = captureIo();
    const missCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: [],
      io: missing.io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/usr/bin' },
        isFile: () => false,
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
      },
    });
    expect(missCode).toBe(1);
    expect(missing.err.join('\n')).toContain('未找到 brew');
    expect(missing.err.join('\n')).toContain('brew upgrade iyowei/tap/fan');

    const failed = captureIo();
    const errCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: [],
      io: failed.io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/opt/homebrew/bin' },
        isFile: (p) => p === '/opt/homebrew/bin/brew',
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
        execPlanAsync: async () => ({
          status: 1,
          capturedOutput: 'Error: Failed to download resource "fan"\n',
        }),
      },
    });
    expect(errCode).toBe(1);
    expect(failed.err.join('\n')).toContain('Homebrew 更新失败');
    expect(failed.err.join('\n')).toContain(
      'Failed to download resource "fan"',
    );
    expect(failed.err.join('\n')).toContain('brew upgrade iyowei/tap/fan');
  });

  test('Homebrew 来源叠加 --pm bun 触发跨安装器警告与 PATH 遮蔽复核; 非 Homebrew 靠前副本同样告警', async () => {
    let executed: CommandSpec | null = null;
    const cross = captureIo();
    const crossCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: ['--pm', 'bun'],
      io: cross.io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/opt/homebrew/bin:/Users/dev/.bun/bin' },
        isFile: (p) =>
          p === '/Users/dev/.bun/bin/bun' || p === '/opt/homebrew/bin/fan',
        realpath: (p) =>
          p === '/opt/homebrew/bin/fan'
            ? '/opt/homebrew/Cellar/fan/1.9.0/bin/fan'
            : p,
        pathExists: () => false,
        readText: readTapOnly,
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
        execPlan: (plan) => {
          executed = plan;
          return { status: 0 };
        },
      },
    });
    expect(crossCode).toBe(0);
    expect(executed!.displayCommand).toBe('bun add -g @iyowei/fan-cli@1.10.0');
    expect(cross.out.join('\n')).toContain(
      '当前命令实际由 Homebrew 安装 (iyowei/tap/fan)',
    );
    expect(cross.out.join('\n')).toContain(
      '仍指向旧路径 (/opt/homebrew/bin/fan)',
    );

    const shadow = captureIo();
    const shadowCode = await runSelfUpdate({
      binName: 'fan',
      meta: fanHomebrewMeta,
      argv: [],
      io: shadow.io,
      deps: {
        platform: 'darwin',
        env: { PATH: '/Users/dev/.bun/bin:/opt/homebrew/bin' },
        isFile: (p) =>
          p === '/opt/homebrew/bin/brew' || p === '/Users/dev/.bun/bin/fan',
        realpath: (p) => p,
        pathExists: () => false,
        readText: (p) => {
          if (p.endsWith(`/${HOMEBREW_RECEIPT_FILE}`)) return tapReceipt;
          if (p === '/opt/homebrew/opt/fan/libexec/package.json') {
            return JSON.stringify({
              name: '@iyowei/fan-cli',
              version: '1.10.0',
            });
          }
          return null;
        },
        fetchLatest: async (_p, r) => ({
          ok: true,
          version: '1.10.0',
          registry: r,
        }),
        execPlan: () => ({ status: 0 }),
      },
    });
    expect(shadowCode).toBe(0);
    expect(shadow.out.join('\n')).toContain('/Users/dev/.bun/bin/fan');
    expect(shadow.out.join('\n')).toContain('可能遮蔽 Homebrew 安装目录');
  });
});

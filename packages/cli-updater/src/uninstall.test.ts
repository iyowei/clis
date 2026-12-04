/**
 * `@iyowei/cli-updater` 自卸载引擎单元测试 (全链路注入, 零宿主机副作用):
 * 覆盖参数解析、双语帮助 <= 80 列、各渠道卸载计划 (Homebrew / 5 大包管理器 / 一键脚本)、
 * 确认闸门、默认彻底清理、`--keep-config` / 自定义 `keepFlags` / `--dry-run` / `--json` 与残影复查。
 */
import { describe, expect, test } from 'bun:test';

import { displayWidth } from '@iyowei/cli-tty';

import { STANDALONE_MARKER_FILE } from './detect.ts';
import { type PackageMeta, runSelfUninstall } from './index.ts';
import { formatUninstallHelp, parseUninstallArgs } from './uninstall-args.ts';
import {
  buildHomebrewUninstallPlan,
  buildPmUninstallPlan,
  computeStandaloneCleanupTargets,
  isSafeRemovableConfigDir,
} from './uninstall-plan.ts';

function makeMeta(pkgRoot: string, name = '@iyowei/fan-cli'): PackageMeta {
  return {
    name,
    version: '1.10.0',
    isPrivate: false,
    rawPackageRoot: pkgRoot,
    packageRoot: pkgRoot,
  };
}

const SAMPLE_KEEP_FLAGS = [
  {
    key: 'service',
    flag: '--keep-service',
    descZh: '保留本工具自注册的系统服务',
    descEn: 'Keep tool-registered system service',
  },
] as const;

describe('parseUninstallArgs 与 formatUninstallHelp', () => {
  test('解析全部通用旗标并按调用方声明的 keepFlags 放行或拒绝自定义保留旗标', () => {
    const ok = parseUninstallArgs(
      [
        '--dry-run',
        '-y',
        '--keep-config',
        '--keep-service',
        '--pm=bun',
        '--json',
        '--lang',
        'en',
      ],
      'zh',
      { binName: 'demo', keepFlags: SAMPLE_KEEP_FLAGS },
    );
    expect(ok).toEqual({
      ok: true,
      options: {
        yes: true,
        dryRun: true,
        keepConfig: true,
        keptFlags: ['service'],
        verbose: false,
        pm: 'bun',
        lang: 'en',
        json: true,
        help: false,
      },
    });

    const rejected = parseUninstallArgs(['--keep-service', '--json'], 'zh', {
      binName: 'sweep',
    });
    expect(rejected.ok).toBe(false);
    if (!rejected.ok) {
      expect(rejected.json).toBe(true);
      expect(rejected.message).toContain('--keep-service');
    }
  });

  test('中英文帮助 (含/不含自定义 keepFlags) 全行宽 <= 80 列且无 ANSI', () => {
    for (const locale of ['zh', 'en'] as const) {
      for (const withCustom of [false, true]) {
        const text = formatUninstallHelp('demo', '@demo/cli', false, locale, {
          docsUrl: 'https://github.com/example/clis',
          keepFlags: withCustom ? SAMPLE_KEEP_FLAGS : [],
        });
        expect(text).not.toContain('\u001b[');
        expect(text).toMatch(/退出码|Exit Codes/);
        if (withCustom) expect(text).toContain('--keep-service');
        else expect(text).not.toContain('--keep-service');
        for (const line of text.split('\n')) {
          expect(
            displayWidth(line),
            `${locale}/custom=${withCustom} 超宽: ${line}`,
          ).toBeLessThanOrEqual(80);
        }
      }
    }
  });
});

describe('uninstall-plan 纯函数计划与安全护栏', () => {
  test('五大全局包管理器与 Homebrew 卸载命令精确构造, Yarn Berry 拦截', () => {
    const fakeEnv = { PATH: '/usr/local/bin' };
    const allFiles = () => true;
    expect(
      buildPmUninstallPlan({
        pm: 'bun',
        packageName: '@iyowei/fan-cli',
        platform: 'darwin',
        env: fakeEnv,
        isFile: allFiles,
      }),
    ).toMatchObject({
      ok: true,
      plan: {
        displayCommand: 'bun remove -g @iyowei/fan-cli',
        args: ['remove', '-g', '@iyowei/fan-cli'],
      },
    });
    expect(
      buildPmUninstallPlan({
        pm: 'npm',
        packageName: '@iyowei/sweep-cli',
        platform: 'darwin',
        env: fakeEnv,
        isFile: allFiles,
      }),
    ).toMatchObject({
      ok: true,
      plan: { displayCommand: 'npm uninstall -g @iyowei/sweep-cli' },
    });
    expect(
      buildPmUninstallPlan({
        pm: 'yarn',
        packageName: '@iyowei/codd-cli',
        platform: 'darwin',
        env: fakeEnv,
        isFile: allFiles,
        yarnVersion: '4.1.0',
      }).ok,
    ).toBe(false);

    const brew = buildHomebrewUninstallPlan({
      origin: {
        kind: 'homebrew',
        prefix: '/opt/homebrew',
        kegDir: '/opt/homebrew/Cellar/fan/1.10.0',
        formula: 'fan',
        tap: 'iyowei/tap',
        formulaRef: 'iyowei/tap/fan',
        reason: 'Homebrew Cellar',
        packageRoot: '/opt/homebrew/Cellar/fan/1.10.0/libexec',
      },
      platform: 'darwin',
      env: fakeEnv,
      isFile: (p) => p === '/opt/homebrew/bin/brew',
    });
    expect(brew).toMatchObject({
      ok: true,
      plan: {
        command: '/opt/homebrew/bin/brew',
        args: ['uninstall', 'iyowei/tap/fan'],
        displayCommand: 'brew uninstall iyowei/tap/fan',
      },
    });
  });

  test('一键脚本末项回收 runtime, 存在同源其他工具时保留; 配置目录防误删根目录/家目录', () => {
    const origin = {
      kind: 'standalone' as const,
      tool: 'fan',
      packageName: '@iyowei/fan-cli',
      dataDir: '/Users/demo/.local/share/clis',
      appDir: '/Users/demo/.local/share/clis/apps/fan',
      runtimeDir: '/Users/demo/.local/share/clis/runtime',
      binPath: '/Users/demo/.local/bin/fan',
      reason: 'standalone',
      packageRoot: '/Users/demo/.local/share/clis/apps/fan',
    };
    const lastTool = computeStandaloneCleanupTargets(
      origin,
      () => ['fan'],
      (p) => p === origin.runtimeDir,
    );
    expect(lastTool.willRemoveRuntime).toBe(true);

    const sharedTool = computeStandaloneCleanupTargets(
      origin,
      () => ['fan', 'sweep'],
      (p) => p === origin.runtimeDir,
    );
    expect(sharedTool.willRemoveRuntime).toBe(false);

    expect(isSafeRemovableConfigDir('/', 'fan', '/Users/demo')).toBe(false);
    expect(isSafeRemovableConfigDir('/Users/demo', 'fan', '/Users/demo')).toBe(
      false,
    );
    expect(
      isSafeRemovableConfigDir('/Users/demo/.config/fan', 'fan', '/Users/demo'),
    ).toBe(true);
  });
});

describe('runSelfUninstall 端到端编排与闸门', () => {
  test('源码检出、非 TTY 缺 --yes 与 --dry-run --json 严格按契约执行', async () => {
    const err1: string[] = [];
    const code1 = await runSelfUninstall({
      binName: 'fan',
      meta: makeMeta('/Users/demo/clis/packages/fan-cli'),
      argv: ['--yes', '--json'],
      io: { out: () => {}, err: (l) => err1.push(l) },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        env: { HOME: '/Users/demo', PATH: '/usr/bin' },
        pathExists: (p) => p === '/Users/demo/clis/packages/fan-cli/src/cli.ts',
      },
    });
    expect(code1).toBe(1);
    expect(JSON.parse(err1.join('\n'))).toMatchObject({
      ok: false,
      error: { code: 'UNSUPPORTED_ORIGIN' },
    });

    const err2: string[] = [];
    const code2 = await runSelfUninstall({
      binName: 'fan',
      meta: makeMeta(
        '/Users/demo/.bun/install/global/node_modules/@iyowei/fan-cli',
      ),
      argv: ['--json'],
      io: { out: () => {}, err: (l) => err2.push(l) },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        interactive: false,
        env: { HOME: '/Users/demo', PATH: '/Users/demo/.bun/bin' },
        isFile: (p) => p === '/Users/demo/.bun/bin/bun',
        pathExists: () => false,
      },
    });
    expect(code2).toBe(1);
    expect(JSON.parse(err2.join('\n'))).toMatchObject({
      ok: false,
      error: { code: 'CONFIRMATION_REQUIRED' },
    });

    const out3: string[] = [];
    const code3 = await runSelfUninstall({
      binName: 'fan',
      meta: makeMeta(
        '/Users/demo/.bun/install/global/node_modules/@iyowei/fan-cli',
      ),
      argv: ['--dry-run', '--json'],
      io: { out: (l) => out3.push(l), err: () => {} },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        env: { HOME: '/Users/demo', PATH: '/Users/demo/.bun/bin' },
        isFile: (p) => p === '/Users/demo/.bun/bin/bun',
        pathExists: (p) => p === '/Users/demo/.config/fan',
      },
    });
    expect(code3).toBe(0);
    expect(JSON.parse(out3.join('\n'))).toMatchObject({
      ok: true,
      dryRun: true,
      origin: 'global',
      willRemoveConfig: true,
      packageAction: {
        kind: 'global',
        pm: 'bun',
        command: 'bun remove -g @iyowei/fan-cli',
      },
    });
  });
});

describe('runSelfUninstall 执行链路与钩子保护', () => {
  test('默认彻底清理先执行守护钩子、再卸本体、再清配置目录并复查 PATH 残影', async () => {
    const order: string[] = [];
    const removedDirs: string[] = [];
    const out: string[] = [];

    const code = await runSelfUninstall({
      binName: 'fan',
      meta: makeMeta('/opt/homebrew/Cellar/fan/1.10.0/libexec'),
      argv: ['--yes', '--json'],
      hooks: {
        keepFlags: SAMPLE_KEEP_FLAGS,
        inspect: ({ keptFlags }) =>
          keptFlags.has('service')
            ? []
            : [
                {
                  id: 'service',
                  label: 'System Service',
                  requiresElevation: true,
                },
              ],
        cleanup: ({ keptFlags }) => {
          order.push(`hook:${keptFlags.has('service')}`);
          return { removed: ['Uninstalled System Service'] };
        },
      },
      io: { out: (l) => out.push(l), err: () => {} },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        env: {
          HOME: '/Users/demo',
          PATH: '/opt/homebrew/bin:/Users/demo/.bun/bin',
        },
        readText: (p) =>
          p.endsWith('INSTALL_RECEIPT.json')
            ? JSON.stringify({ source: { tap: 'iyowei/tap' } })
            : null,
        isFile: (p) =>
          p === '/opt/homebrew/bin/brew' || p === '/Users/demo/.bun/bin/fan',
        pathExists: (p) => p === '/Users/demo/.config/fan',
        rmDirRecursive: (p) => {
          order.push(`rm:${p}`);
          removedDirs.push(p);
        },
        execPlan: (plan) => {
          order.push(`exec:${plan.displayCommand}`);
          return { status: 0 };
        },
      },
    });

    expect(code).toBe(0);
    expect(order).toEqual([
      'hook:false',
      'exec:brew uninstall iyowei/tap/fan',
      'rm:/Users/demo/.config/fan',
    ]);
    expect(removedDirs).toEqual(['/Users/demo/.config/fan']);
    const payload = JSON.parse(out.join('\n')) as Record<string, unknown>;
    expect(payload).toMatchObject({
      ok: true,
      uninstalled: true,
      origin: 'homebrew',
      removedConfigDir: '/Users/demo/.config/fan',
      keptConfig: false,
      keptFlags: [],
      remainingBinsInPath: ['/Users/demo/.bun/bin/fan'],
    });
  });

  test('一键脚本卸载、--keep-config 保留配置与钩子失败中止保护', async () => {
    const removed: string[] = [];
    const marker = JSON.stringify({
      schemaVersion: 1,
      method: 'script',
      tool: 'sweep',
      packageName: '@iyowei/sweep-cli',
      dataDir: '/Users/demo/.local/share/clis',
      appDir: '/Users/demo/.local/share/clis/apps/sweep',
      runtimeDir: '/Users/demo/.local/share/clis/runtime',
      binPath: '/Users/demo/.local/bin/sweep',
    });

    const out: string[] = [];
    const code = await runSelfUninstall({
      binName: 'sweep',
      meta: makeMeta(
        '/Users/demo/.local/share/clis/apps/sweep',
        '@iyowei/sweep-cli',
      ),
      argv: ['--yes', '--keep-config', '--json'],
      io: { out: (l) => out.push(l), err: () => {} },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        env: { HOME: '/Users/demo', PATH: '/usr/bin' },
        readText: (p) => (p.endsWith(STANDALONE_MARKER_FILE) ? marker : null),
        pathExists: (p) =>
          p === '/Users/demo/.local/bin/sweep' ||
          p === '/Users/demo/.local/share/clis/apps/sweep' ||
          p === '/Users/demo/.local/share/clis/runtime' ||
          p === '/Users/demo/.config/sweep',
        listDir: () => ['sweep'],
        rmFile: (p) => removed.push(`file:${p}`),
        rmDirRecursive: (p) => removed.push(`dir:${p}`),
        rmEmptyDir: () => {},
        isFile: () => false,
      },
    });
    expect(code).toBe(0);
    expect(removed).toEqual([
      'dir:/Users/demo/.local/share/clis/apps/sweep',
      'file:/Users/demo/.local/bin/sweep',
      'dir:/Users/demo/.local/share/clis/runtime',
    ]);
    expect(JSON.parse(out.join('\n'))).toMatchObject({
      ok: true,
      keptConfig: true,
      removedConfigDir: null,
    });

    let pkgRan = false;
    const errHook: string[] = [];
    const hookFail = await runSelfUninstall({
      binName: 'fan',
      meta: makeMeta(
        '/Users/demo/.bun/install/global/node_modules/@iyowei/fan-cli',
      ),
      argv: ['--yes', '--json'],
      hooks: {
        cleanup: () => {
          throw new Error('sudo denied');
        },
      },
      io: { out: () => {}, err: (l) => errHook.push(l) },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        env: { HOME: '/Users/demo', PATH: '/Users/demo/.bun/bin' },
        isFile: (p) => p === '/Users/demo/.bun/bin/bun',
        pathExists: () => false,
        execPlan: () => {
          pkgRan = true;
          return { status: 0 };
        },
      },
    });
    expect(hookFail).toBe(1);
    expect(pkgRan).toBe(false);
    expect(JSON.parse(errHook.join('\n'))).toMatchObject({
      ok: false,
      error: { code: 'UNINSTALL_HOOK_FAILED' },
    });

    const partialErr: string[] = [];
    const partialCode = await runSelfUninstall({
      binName: 'fan',
      meta: makeMeta(
        '/Users/demo/.bun/install/global/node_modules/@iyowei/fan-cli',
      ),
      argv: ['--yes', '--json'],
      hooks: {
        cleanup: () => ({ removed: ['Uninstalled System Service'] }),
      },
      io: { out: () => {}, err: (l) => partialErr.push(l) },
      deps: {
        platform: 'darwin',
        homeDir: '/Users/demo',
        env: { HOME: '/Users/demo', PATH: '/Users/demo/.bun/bin' },
        isFile: (p) => p === '/Users/demo/.bun/bin/bun',
        pathExists: () => false,
        execPlan: () => ({ status: 1, stderr: 'EACCES permission denied' }),
      },
    });
    expect(partialCode).toBe(1);
    const parsedPartial = JSON.parse(partialErr.join('\n')) as {
      error: { code: string; message: string };
    };
    expect(parsedPartial.error.code).toBe('UNINSTALL_FAILED');
    expect(parsedPartial.error.message).toContain('Uninstalled System Service');
  });
});

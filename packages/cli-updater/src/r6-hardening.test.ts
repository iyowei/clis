/**
 * `@iyowei/cli-updater` 第 6 轮红军审计安全与状态机回归测试 (R6-B01 / R6-B03 / R6-B04)。
 */
import { describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveEnvHomeDir } from './source-link-ops.ts';
import { parseStandaloneInstallMarker } from './standalone-marker.ts';
import {
  isRealPathHomeOrDirectChild,
  isSafeStandaloneBinDir,
  isSafeStandaloneDataDir,
  stripWinExtendedPrefix,
} from './standalone-safety.ts';
import {
  createDefaultUninstallFsOps,
  executeStandaloneUninstall,
  removeToolConfigDir,
} from './uninstall-exec.ts';
import {
  isSafeRemovableConfigDir,
  resolveToolConfigPreview,
} from './uninstall-plan.ts';
import { isSafeScheduledBinPath } from './uninstall-win32-cleanup.ts';
import { runSelfUninstall } from './uninstall.ts';
import { resolveOrigin } from './update-helpers.ts';

describe('R6-B01: 独立脚本安装标记拓扑、设备路径与同步自卸载失败状态机', () => {
  test('拦截混斜杠/三斜杠设备前缀、正斜杠 UNC 尾点、保留根 dataDir 与越界 runtimeDir', () => {
    const badMarkers = [
      {
        dataDir: '/\\?\\C:\\clis',
        appDir: '/\\?\\C:\\clis\\apps\\codd',
        runtimeDir: '/\\?\\C:\\clis\\runtime',
        binPath: '/\\?\\C:\\clis\\bin\\codd.cmd',
      },
      {
        dataDir: '///?/C:/clis',
        appDir: '///?/C:/clis/apps/codd',
        runtimeDir: '///?/C:/clis/runtime',
        binPath: '///?/C:/clis/bin/codd.cmd',
      },
      {
        dataDir: '//srv/share/clis.',
        appDir: '//srv/share/clis./apps/codd',
        runtimeDir: '//srv/share/clis./runtime',
        binPath: '//srv/share/clis./bin/codd.cmd',
      },
      {
        dataDir: 'C:\\',
        appDir: 'C:\\Users\\victim\\AppData\\Local\\clis\\apps\\codd',
        runtimeDir: 'C:\\Users\\victim\\Documents',
        binPath: 'C:\\Users\\victim\\AppData\\Local\\clis\\bin\\codd.cmd',
      },
      {
        dataDir: '/Users/victim',
        appDir: '/Users/victim/.local/share/clis/apps/codd',
        runtimeDir: '/Users/victim/Documents',
        binPath: '/Users/victim/.local/bin/codd',
      },
      {
        dataDir: '/Users/victim/.local/share/clis',
        appDir: '/Users/victim/.local/share/clis/apps/codd',
        runtimeDir: '/Users/victim/.local/share/clis/not-runtime',
        binPath: '/Users/victim/.local/bin/codd',
      },
      {
        dataDir: '/Users/victim/.local/share/clis',
        appDir: '/Users/victim/.local/share/clis/apps/codd',
        runtimeDir: '/Users/victim/.local/share/clis/runtime',
        binPath: '/usr/bin/codd',
      },
    ];
    for (const entry of badMarkers) {
      const raw = JSON.stringify({
        schemaVersion: 1,
        method: 'script',
        tool: 'codd',
        packageName: '@iyowei/codd-cli',
        ...entry,
      });
      expect(parseStandaloneInstallMarker(raw), entry.dataDir).toBeNull();
    }
  });

  test('appDir 删除遇 EACCES/EBUSY 时禁止删除 runtimeDir 与配置目录且返回退出码 1', async () => {
    const removed: string[] = [];
    const origin = {
      kind: 'standalone' as const,
      tool: 'demo',
      packageName: '@iyowei/demo-cli',
      dataDir: '/Users/tester/.local/share/clis',
      appDir: '/Users/tester/.local/share/clis/apps/demo',
      runtimeDir: '/Users/tester/.local/share/clis/runtime',
      binPath: '/Users/tester/.local/bin/demo',
      reason: 'standalone',
      packageRoot: '/Users/tester/.local/share/clis/apps/demo',
    };
    const markerJson = JSON.stringify({
      schemaVersion: 1,
      method: 'script',
      tool: origin.tool,
      packageName: origin.packageName,
      dataDir: origin.dataDir,
      appDir: origin.appDir,
      runtimeDir: origin.runtimeDir,
      binPath: origin.binPath,
    });
    const rmFile = (p: string): void => {
      removed.push(`file:${p}`);
    };
    const rmDirRecursive = (p: string): void => {
      if (p === origin.appDir) {
        throw Object.assign(new Error('permission denied'), { code: 'EACCES' });
      }
      removed.push(`dir:${p}`);
    };
    const fsOps = createDefaultUninstallFsOps({
      pathExists: () => true,
      listDir: () => ['demo'],
      isSymlink: () => false,
      rmFile,
      rmDirRecursive,
      rmEmptyDir: () => {},
    });

    const execRes = executeStandaloneUninstall(origin, fsOps, 'en', {
      platform: 'linux',
      env: {},
    });
    expect(execRes.coreFailed).toBe(true);
    // R7-B03: appDir 删除失败时不得删除 binPath 或 runtimeDir
    expect(removed).toEqual([]);

    // R7-B03: Win32 .cmd 入口自卸载且 appDir 失败时不得调度延迟删 .cmd
    let winScheduled = false;
    const winOrigin = {
      kind: 'standalone' as const,
      tool: 'demo',
      packageName: '@iyowei/demo-cli',
      dataDir: 'C:\\Users\\tester\\AppData\\Local\\clis',
      appDir: 'C:\\Users\\tester\\AppData\\Local\\clis\\apps\\demo',
      runtimeDir: 'C:\\Users\\tester\\AppData\\Local\\clis\\runtime',
      binPath: 'C:\\Users\\tester\\AppData\\Local\\clis\\bin\\demo.cmd',
      reason: 'standalone',
      packageRoot: 'C:\\Users\\tester\\AppData\\Local\\clis\\apps\\demo',
    };
    const winRes = executeStandaloneUninstall(
      winOrigin,
      createDefaultUninstallFsOps({
        pathExists: () => true,
        listDir: () => ['demo'],
        isSymlink: () => false,
        rmFile: () => {
          throw new Error('must not remove binPath');
        },
        rmDirRecursive: () => {
          throw Object.assign(new Error('busy'), { code: 'EBUSY' });
        },
        rmEmptyDir: () => {},
      }),
      'en',
      {
        platform: 'win32',
        env: { CLIS_ENTRY_ARGV1: winOrigin.binPath },
        scheduleDelayedCleanup: () => {
          winScheduled = true;
          return true;
        },
      },
    );
    expect(winRes.coreFailed).toBe(true);
    expect(winScheduled).toBe(false);
    expect(winRes.scheduledPaths).toEqual([]);

    const stderr: string[] = [];
    const code = await runSelfUninstall({
      binName: 'demo',
      toolName: 'demo',
      entryMetaUrl:
        'file:///Users/tester/.local/share/clis/apps/demo/dist/cli.js',
      meta: {
        name: '@iyowei/demo-cli',
        version: '1.0.0',
        isPrivate: false,
        packageRoot: origin.appDir,
        rawPackageRoot: origin.appDir,
      },
      argv: ['--yes'],
      json: true,
      locale: 'en',
      io: { out: () => {}, err: (line) => stderr.push(line) },
      deps: {
        platform: 'linux',
        env: { HOME: '/Users/tester' },
        homeDir: '/Users/tester',
        pathExists: (p) =>
          p === origin.appDir ||
          p === origin.runtimeDir ||
          p === origin.binPath ||
          p === '/Users/tester/.config/demo',
        readText: (p) => (p.endsWith('.clis-install.json') ? markerJson : null),
        listDir: () => ['demo'],
        isSymlink: () => false,
        rmFile,
        rmDirRecursive,
        rmEmptyDir: () => {},
        probeRoots: () => ({}),
      },
    });
    expect(code).toBe(1);
    expect(removed).not.toContain('dir:/Users/tester/.config/demo');
    const parsed = JSON.parse(stderr.join('\n')) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(parsed.ok).toBe(false);
    expect(parsed.error.code).toBe('UNINSTALL_FAILED');
    expect(parsed.error.message).not.toMatch(/[\u4E00-\u9FFF]/);
  });
});

describe('R6-B03 / R6-B04: UNKNOWN_ORIGIN 零中文泄漏与 Win32 家目录 fail-closed', () => {
  test('UNKNOWN_ORIGIN 英文错误消息与 JSON 载荷不含 CJK 字符', async () => {
    const stderr: string[] = [];
    const code = await runSelfUninstall({
      binName: 'sweep',
      toolName: 'sweep',
      entryMetaUrl: 'file:///tmp/unpacked/dist/cli.js',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: false,
        packageRoot: '/tmp/unpacked',
        rawPackageRoot: '/tmp/unpacked',
      },
      argv: ['--dry-run'],
      json: true,
      locale: 'en',
      io: { out: () => {}, err: (line) => stderr.push(line) },
      deps: {
        platform: 'linux',
        env: { HOME: '/tmp/home' },
        homeDir: '/tmp/home',
        pathExists: () => false,
        readText: () => null,
        probeRoots: () => ({}),
      },
    });
    expect(code).toBe(1);
    const parsed = JSON.parse(stderr.join('\n')) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(parsed.ok).toBe(false);
    expect(parsed.error.code).toBe('UNKNOWN_ORIGIN');
    expect(parsed.error.message).not.toMatch(/[\u4E00-\u9FFF]/);
  });

  test('Win32 显式空 USERPROFILE 即使存在 HOMEDRIVE/HOMEPATH 也拒不穿透', () => {
    expect(
      resolveEnvHomeDir(
        { USERPROFILE: '', HOMEDRIVE: 'C:', HOMEPATH: '\\Users\\alice' },
        'win32',
      ),
    ).toBe('');
    expect(
      resolveEnvHomeDir(
        {
          USERPROFILE: 'rel\\dir',
          HOMEDRIVE: 'C:',
          HOMEPATH: '\\Users\\alice',
        },
        'win32',
      ),
    ).toBe('');
    expect(resolveEnvHomeDir({ HOMEDRIVE: 'C:' }, 'win32')).toBe('');
  });

  test('R7-B04 / R8-B02 / R8-B03: removeToolConfigDir 拦截用户家目录父根、控制符、跨平台 C:/ 错配与软链祖先', () => {
    for (const bad of [
      '/sweep',
      '/etc/sweep',
      '/Users/sweep',
      '/home/sweep',
      '/Users/alice/sweep',
      '/home/alice/sweep',
      '/private//tmp/homes/sweep',
      '/Users/alice/.config/sweep ',
      '/srv/myhome/sweep',
      '/tmp/sweep',
      '/private/var/sweep',
      'C:\\Windows\\sweep',
      'C:\\Users\\sweep',
      'C:\\Users\\alice\\sweep',
      '\\\\?\\C:\\Windows\\sweep',
      '//?/C:/Windows/sweep',
      '/Users/alice/.config/sweep\n',
    ]) {
      const testHome = bad.startsWith('/srv/') ? '/srv/myhome' : '/Users/alice';
      expect(isSafeRemovableConfigDir(bad, 'sweep', testHome), bad).toBe(false);
    }
    const symFs = createDefaultUninstallFsOps({
      pathExists: () => true,
      listDir: () => [],
      isSymlink: (p) => p === '/Users/tester/.config',
      rmFile: () => {},
      rmDirRecursive: () => {
        throw new Error('must not delete through symlink');
      },
      rmEmptyDir: () => {},
    });
    expect(() =>
      removeToolConfigDir({
        configDir: '/Users/tester/.config/sweep',
        toolName: 'sweep',
        homeDir: '/Users/tester',
        platform: 'darwin',
        fsOps: symFs,
      }),
    ).toThrow(/symlink/i);
    expect(() =>
      removeToolConfigDir({
        configDir: 'C:/sub/sweep',
        toolName: 'sweep',
        platform: 'linux',
        fsOps: symFs,
      }),
    ).toThrow(/mismatched/i);
  });

  test('R10-B01 / R10-B04 / NB-1: 阻断 configDir 为 $HOME 严格祖先、/System/* 与 /private/etc 保留根及 --dry-run 预览同步', () => {
    expect(
      isSafeRemovableConfigDir('/srv/codd', 'codd', '/srv/codd/alice'),
    ).toBe(false);
    expect(
      isSafeRemovableConfigDir(
        'C:\\work\\codd',
        'codd',
        'C:\\work\\codd\\alice',
      ),
    ).toBe(false);
    const tmpBase = mkdtempSync(join(tmpdir(), 'cli-updater-r10-'));
    try {
      const cfgAncestor = join(tmpBase, 'codd');
      const nestedHome = join(cfgAncestor, 'alice');
      mkdirSync(nestedHome, { recursive: true });
      expect(isRealPathHomeOrDirectChild(cfgAncestor, nestedHome)).toBe(true);
    } finally {
      rmSync(tmpBase, { recursive: true, force: true });
    }
    expect(isSafeStandaloneDataDir('/System/Volumes/Data')).toBe(false);
    expect(isSafeStandaloneBinDir('/private/etc/codd')).toBe(false);
    expect(isSafeStandaloneBinDir('/private/var/codd')).toBe(false);
    const preview = resolveToolConfigPreview({
      toolName: 'codd',
      env: { HOME: '/srv/codd/alice', XDG_CONFIG_HOME: '/srv' },
      platform: 'linux',
      pathExists: () => true,
    });
    expect(preview.configDir).toBe('/srv/codd');
    expect(preview.configExists).toBe(false);

    // R11-B04 / R11-B08 / NB-2: 未落盘 $HOME 严格祖先、小写 \\?\unc\、盘根 .cmd、软链预览与 CLIS_ENTRY_ARGV1
    const r11Tmp = mkdtempSync(join(tmpdir(), 'cli-updater-r11-'));
    try {
      const cfgAnc = join(r11Tmp, 'codd');
      mkdirSync(cfgAnc, { recursive: true });
      expect(
        isRealPathHomeOrDirectChild(cfgAnc, join(cfgAnc, 'ghost-home')),
      ).toBe(true);
    } finally {
      rmSync(r11Tmp, { recursive: true, force: true });
    }
    expect(stripWinExtendedPrefix('\\\\?\\unc\\srv\\share')).toBe(
      '\\\\srv\\share',
    );
    expect(isSafeScheduledBinPath('C:\\codd.cmd')).toBe(false);
    expect(
      resolveToolConfigPreview({
        toolName: 'codd',
        env: { HOME: '/Users/alice', XDG_CONFIG_HOME: '/Users/alice/.config' },
        platform: 'linux',
        pathExists: () => true,
        isSymlink: (p) => p === '/Users/alice/.config/codd',
      }).configExists,
    ).toBe(false);
    const originViaEnv = resolveOrigin(
      {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        rawPackageRoot: '/opt/custom/pkg',
        packageRoot: '/opt/custom/pkg',
      },
      {
        env: {
          CLIS_ENTRY_ARGV1: '/Users/alice/.volta/bin/sweep',
          VOLTA_HOME: '/Users/alice/.volta',
        },
        pathExists: () => false,
        platform: 'darwin',
      },
    );
    expect(originViaEnv.kind).toBe('global');
  });
});

describe('R12-B07 / R13-B03 / NB-2: 悬空软链、跨分支 .. 与 Win32 binDir 统一守卫', () => {
  test('外部悬空软链、跨分支 /nonexistent/.. 与 C:\\Users\\sweep.cmd 均被安全拦截', () => {
    const r12Tmp = mkdtempSync(join(tmpdir(), 'cli-updater-r12-'));
    try {
      const cfgDir = join(r12Tmp, 'codd');
      mkdirSync(cfgDir, { recursive: true });
      expect(
        isRealPathHomeOrDirectChild(cfgDir, `${r12Tmp}/nonexistent/../codd`),
      ).toBe(true);
      if (process.platform !== 'win32') {
        const ext = join(r12Tmp, 'ext');
        mkdirSync(ext, { recursive: true });
        const dangling = join(ext, 'home-link');
        symlinkSync('../codd/ghost-user', dangling);
        expect(isRealPathHomeOrDirectChild(cfgDir, dangling)).toBe(true);
        const branchLink = join(ext, 'branch-link');
        symlinkSync(cfgDir, branchLink);
        expect(
          isRealPathHomeOrDirectChild(cfgDir, `/nonexistent/..${branchLink}`),
        ).toBe(true);
      }
    } finally {
      rmSync(r12Tmp, { recursive: true, force: true });
    }
    expect(isSafeScheduledBinPath('C:\\Users\\alice\\sweep.cmd')).toBe(true);
    expect(isSafeScheduledBinPath('C:\\Users\\sweep.cmd')).toBe(false);
    expect(isSafeStandaloneBinDir('C:\\Users\\sweep.cmd')).toBe(false);
  });
});

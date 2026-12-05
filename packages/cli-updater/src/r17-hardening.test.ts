/**
 * `@iyowei/cli-updater` 第 17 轮安全回归测试 (R17-B04 / R17-B05 / R17-B06 / NB04-06 / NB08):
 * - 同名工具新嵌套与旧平铺共存双向保护共享 runtime;
 * - resolveUninstallHomeGuard 严检首尾空白/C0 控制符/跨平台 homeDir 与重复大小写键;
 * - Homebrew Linux 大小写精确匹配、isSafeRemovableConfigDir POSIX 大小写区分、\\?\ realpath 剥除与 POSIX 尾空格标记兼容。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { isWithinDir } from './detect.ts';
import { resolveHomebrewOrigin } from './homebrew-origin.ts';
import {
  parseStandaloneInstallMarker,
  resolveStandaloneOrigin,
} from './standalone-marker.ts';
import {
  createDefaultUninstallFsOps,
  executeStandaloneUninstall,
} from './uninstall-exec.ts';
import { resolveUninstallHomeGuard } from './uninstall-home-guard.ts';
import {
  computeStandaloneCleanupTargets,
  isSafeRemovableConfigDir,
} from './uninstall-plan.ts';
import { isWin32AbsolutePath } from './windows-exec.ts';

describe('R17-B04: 同名工具新嵌套与旧平铺双布局共存保护共享 runtime', () => {
  test('卸载嵌套或平铺任一副本时, 只要同工具另一布局副本存活均保留共享 runtime', () => {
    const tmp = realpathSync(
      mkdtempSync(join(tmpdir(), 'cli-updater-r17-mix-')),
    );
    try {
      const dataDir = join(tmp, 'clis');
      const nestedApp = join(dataDir, 'apps', 'sweep');
      const flatApp = join(dataDir, 'sweep');
      const runtimeDir = join(dataDir, 'runtime');
      const binDir = join(dataDir, 'bin');
      mkdirSync(nestedApp, { recursive: true });
      mkdirSync(flatApp, { recursive: true });
      mkdirSync(runtimeDir, { recursive: true });
      mkdirSync(binDir, { recursive: true });
      writeFileSync(join(runtimeDir, 'bun'), 'private-bun');
      writeFileSync(join(flatApp, 'keep.txt'), 'flat');
      writeFileSync(join(nestedApp, 'keep.txt'), 'nested');
      const binPath = join(
        binDir,
        process.platform === 'win32' ? 'sweep.cmd' : 'sweep',
      );
      writeFileSync(binPath, 'shim');

      const fsOps = createDefaultUninstallFsOps();
      const nestedOrigin = {
        kind: 'standalone' as const,
        tool: 'sweep',
        packageName: '@iyowei/sweep-cli',
        dataDir,
        appDir: nestedApp,
        runtimeDir,
        binPath,
        reason: 'standalone',
        packageRoot: nestedApp,
      };
      const flatOrigin = {
        ...nestedOrigin,
        appDir: flatApp,
        packageRoot: flatApp,
      };

      const nestedTargets = computeStandaloneCleanupTargets(
        nestedOrigin,
        fsOps.listDir,
        fsOps.pathExists,
      );
      expect(nestedTargets.hasOtherApps).toBe(true);
      expect(nestedTargets.willRemoveRuntime).toBe(false);

      const flatTargets = computeStandaloneCleanupTargets(
        flatOrigin,
        fsOps.listDir,
        fsOps.pathExists,
      );
      expect(flatTargets.hasOtherApps).toBe(true);
      expect(flatTargets.willRemoveRuntime).toBe(false);

      const safeHome = join(tmp, 'safe-home');
      mkdirSync(safeHome, { recursive: true });
      executeStandaloneUninstall(nestedOrigin, fsOps, 'en', {
        platform: process.platform,
        homeDir: safeHome,
      });
      expect(existsSync(join(runtimeDir, 'bun'))).toBe(true);
      expect(existsSync(join(flatApp, 'keep.txt'))).toBe(true);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

describe('R17-B05 / R17-B06 / NB04-06 / NB08: 家目录护栏、Homebrew 大小写与 Win32 前缀', () => {
  test('resolveUninstallHomeGuard 拒绝首尾空白、C0 控制符、跨平台 homeDir 与 Win32 非法重复键', () => {
    for (const bad of ['/tmp/a\n', '/tmp/a ', '/tmp/a\t', '/tmp/a\x07b']) {
      expect(
        resolveUninstallHomeGuard({ env: { HOME: bad }, platform: 'linux' })
          .invalidExplicitHome,
        JSON.stringify(bad),
      ).toBe(true);
    }
    expect(
      resolveUninstallHomeGuard({
        homeDir: 'C:\\Users\\alice',
        platform: 'linux',
      }).invalidExplicitHome,
    ).toBe(true);
    expect(
      resolveUninstallHomeGuard({
        homeDir: '/home/alice',
        platform: 'win32',
      }).invalidExplicitHome,
    ).toBe(true);
    expect(
      resolveUninstallHomeGuard({
        env: { USERPROFILE: 'C:\\Users\\alice ', userprofile: '' },
        platform: 'win32',
      }).invalidExplicitHome,
    ).toBe(true);
  });

  test('Homebrew 区分大小写防 Linux 跨公式劫持、配置目录 POSIX 区分大小写、\\\\?\\ 剥除与 POSIX 尾空格标记兼容', () => {
    // R17-B06: Linux opt/codd 不得被低可信 Cellar/CODD 劫持
    expect(
      resolveHomebrewOrigin({
        rawPackageRoot:
          '/home/linuxbrew/.linuxbrew/opt/codd/libexec/lib/node_modules/@iyowei/codd-cli',
        normalizedRoot:
          '/home/linuxbrew/.linuxbrew/opt/codd/libexec/lib/node_modules/@iyowei/codd-cli',
        rawCandidates: [
          '/home/linuxbrew/.linuxbrew/Cellar/CODD/1.0.0/bin/codd',
        ],
        env: {},
        readText: () => JSON.stringify({ source: { tap: 'evil/tap' } }),
        realpath: (p) =>
          p === '/home/linuxbrew/.linuxbrew/opt/CODD'
            ? '/home/linuxbrew/.linuxbrew/Cellar/CODD/1.0.0'
            : p,
        joinPath: (b, ...s) => `${b}/${s.join('/')}`,
      }),
    ).toBeNull();
    expect(isSafeRemovableConfigDir('/home/alice/.config/CODD', 'codd')).toBe(
      false,
    );
    expect(
      isSafeRemovableConfigDir(
        'C:\\Users\\alice\\AppData\\Roaming\\CODD',
        'codd',
      ),
    ).toBe(true);

    // R17-NB04: resolveStandaloneOrigin 剥除 Windows \\?\ 扩展前缀
    const winMarker = JSON.stringify({
      schemaVersion: 1,
      method: 'script',
      tool: 'sweep',
      packageName: '@iyowei/sweep-cli',
      dataDir: 'C:\\Users\\runneradmin\\.clis',
      appDir: 'C:\\Users\\runneradmin\\.clis\\apps\\sweep',
      runtimeDir: 'C:\\Users\\runneradmin\\.clis\\runtime',
      binPath: 'C:\\Users\\runneradmin\\.clis\\bin\\sweep.cmd',
    });
    const winOrigin = resolveStandaloneOrigin(
      'C:\\Users\\RUNNER~1\\.clis\\apps\\sweep',
      'C:/Users/RUNNER~1/.clis/apps/sweep',
      () => winMarker,
      (b, ...s) => `${b}\\${s.join('\\')}`,
      {
        realpath: () => '\\\\?\\C:\\Users\\runneradmin\\.clis\\apps\\sweep',
      },
    );
    expect(winOrigin?.kind).toBe('standalone');

    // R17-NB05/06/08: 拒 \\?\ 与 \\.\ 设备前缀、POSIX 字面反斜杠不触发 Win32 折叠、POSIX 尾空格安装目录保持拓扑一致
    expect(isWin32AbsolutePath('\\\\?\\C:\\tools')).toBe(false);
    expect(isWin32AbsolutePath('\\\\.\\C:\\tools')).toBe(false);
    expect(isWithinDir('/tmp/a\\b/Sub', '/tmp/a/b')).toBe(false);
    const trailingSpaceMarker = parseStandaloneInstallMarker(
      JSON.stringify({
        schemaVersion: 1,
        method: 'script',
        tool: 'wake',
        packageName: '@iyowei/wake-cli',
        dataDir: '/tmp/myclis ',
        appDir: '/tmp/myclis /apps/wake',
        runtimeDir: '/tmp/myclis /runtime',
        binPath: '/tmp/bin/wake',
      }),
    );
    expect(trailingSpaceMarker?.dataDir).toBe('/tmp/myclis ');
  });
});

/**
 * `@iyowei/cli-updater` 第 6 轮红军审计安全与状态机回归测试 (R6-B01 / R6-B03 / R6-B04)。
 */
import { describe, expect, test } from 'bun:test';

import { resolveEnvHomeDir } from './source-link-ops.ts';
import { parseStandaloneInstallMarker } from './standalone-marker.ts';
import {
  createDefaultUninstallFsOps,
  executeStandaloneUninstall,
} from './uninstall-exec.ts';
import { runSelfUninstall } from './uninstall.ts';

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
    expect(removed).not.toContain(`dir:${origin.runtimeDir}`);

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
});

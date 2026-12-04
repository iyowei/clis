/**
 * `@iyowei/cli-updater` 供应链安全与防误删回归测试 (R2-B01 / R2-B04)。
 */
import { describe, expect, test } from 'bun:test';

import {
  fetchWithoutHttpsDowngrade,
  isAllowedTarballUrl,
  resolveRegistry,
  resolveRegistryAuthToken,
} from './registry.ts';
import { isValidRegistryUrl } from './semver.ts';
import { resolveStandaloneOrigin } from './standalone-marker.ts';
import { fetchTarballMetadata } from './tarball.ts';
import {
  computeStandaloneCleanupTargets,
  isSafeRemovableConfigDir,
  resolveToolConfigDir,
} from './uninstall-plan.ts';
import {
  isRunningWindowsBatchShim,
  isSafeScheduledDataDir,
  isSafeScheduledRuntimeDir,
} from './uninstall-win32-cleanup.ts';
import { buildWindowsBatchCommandLine } from './windows-exec.ts';

describe('配置目录防相对路径误删 (R2-B01)', () => {
  test('isSafeRemovableConfigDir 严禁任何相对路径 (如 .config/<tool>)', () => {
    expect(isSafeRemovableConfigDir('.config/sweep', 'sweep')).toBe(false);
    expect(isSafeRemovableConfigDir('./.config/sweep', 'sweep')).toBe(false);
    expect(isSafeRemovableConfigDir('sweep', 'sweep')).toBe(false);
    expect(isSafeRemovableConfigDir('/tmp/home/.config/sweep', 'sweep')).toBe(
      true,
    );
    expect(
      isSafeRemovableConfigDir(
        'C:\\Users\\demo\\AppData\\Roaming\\sweep',
        'sweep',
      ),
    ).toBe(true);
  });

  test('HOME 为空串时 resolveToolConfigDir 仍返回绝对路径且不退化为 cwd/.config', () => {
    const dir = resolveToolConfigDir({
      toolName: 'sweep',
      platform: 'linux',
      env: { HOME: '' },
    });
    if (dir !== '') {
      expect(dir.startsWith('/') || /^[A-Za-z]:[/\\]/.test(dir)).toBe(true);
    }
    expect(dir.startsWith('.config')).toBe(false);
  });

  test('resolveRegistry / resolveRegistryAuthToken 在空 homeDir 与空 HOME 下绝不读相对 cwd/.npmrc', () => {
    const probedPaths: string[] = [];
    const readText = (p: string): string | null => {
      probedPaths.push(p);
      return null;
    };
    resolveRegistry({
      packageName: '@iyowei/sweep-cli',
      env: { HOME: '' },
      readText,
    });
    resolveRegistryAuthToken({
      packageName: '@iyowei/sweep-cli',
      registry: 'https://registry.npmjs.org',
      env: { HOME: '' },
      readText,
    });
    for (const p of probedPaths) {
      expect(p.startsWith('/') || /^[A-Za-z]:[/\\]/.test(p)).toBe(true);
    }
  });
});

describe('HTTPS -> HTTP 防降级重定向保护 (R2-B04)', () => {
  test('逐跳重定向阻断 https -> http 及 https -> http -> https 中间降级跳', async () => {
    const visited: string[] = [];
    const mockFetch = async (input: string | URL) => {
      const url = String(input);
      visited.push(url);
      if (url === 'https://registry.example.com/pkg') {
        return new Response(null, {
          status: 302,
          headers: { location: 'http://mitm.example.com/hop' },
        });
      }
      return new Response(null, {
        status: 302,
        headers: { location: 'https://registry.example.com/final' },
      });
    };

    await expect(
      fetchWithoutHttpsDowngrade('https://registry.example.com/pkg', {
        fetchFn: mockFetch,
      }),
    ).rejects.toThrow(/downgrade/i);
    expect(visited).toEqual(['https://registry.example.com/pkg']);
  });

  test('跨源 HTTPS 重定向自动剥离 Authorization 头', async () => {
    const seenAuth: Array<string | null> = [];
    const mockFetch = async (input: string | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      seenAuth.push(headers.get('authorization'));
      if (url === 'https://registry.example.com/a') {
        return new Response(null, {
          status: 302,
          headers: { location: 'https://cdn.other.example.com/b.tgz' },
        });
      }
      return new Response('ok', { status: 200 });
    };

    const res = await fetchWithoutHttpsDowngrade(
      'https://registry.example.com/a',
      {
        headers: { authorization: 'Bearer super-secret-tok' },
        fetchFn: mockFetch,
      },
    );
    expect(res.status).toBe(200);
    expect(seenAuth).toEqual(['Bearer super-secret-tok', null]);
  });

  test('fetchTarballMetadata 拒绝 https registry 返回 http:// dist.tarball', async () => {
    expect(
      isAllowedTarballUrl(
        'http://cdn.example.com/pkg.tgz',
        'https://registry.npmjs.org',
      ),
    ).toBe(false);
    expect(
      isAllowedTarballUrl(
        'https://cdn.example.com/pkg.tgz',
        'https://registry.npmjs.org',
      ),
    ).toBe(true);

    const meta = await fetchTarballMetadata({
      packageName: '@iyowei/sweep-cli',
      registry: 'https://registry.npmjs.org',
      locale: 'en',
      fetchFn: async () =>
        new Response(
          JSON.stringify({
            version: '1.0.0',
            dist: {
              tarball: 'http://cdn.npmjs.org/sweep-cli-1.0.0.tgz',
              shasum: 'a'.repeat(40),
            },
          }),
          { status: 200 },
        ),
    });
    expect(meta.ok).toBe(false);
    if (!meta.ok) {
      expect(meta.code).toBe('invalid-response');
    }
  });
});

describe('Windows 8.3 短路径与卸载目录边界加固 (R2-B08)', () => {
  test('resolveStandaloneOrigin 与 isRunningWindowsBatchShim 通过 realpath 兼容 Windows 8.3 短路径', () => {
    const shortApp = 'C:\\Users\\RUNNER~1\\AppData\\Local\\clis\\apps\\sweep';
    const longApp = 'C:\\Users\\runneradmin\\AppData\\Local\\clis\\apps\\sweep';
    const shortBin =
      'C:\\Users\\RUNNER~1\\AppData\\Local\\clis\\bin\\sweep.cmd';
    const longBin =
      'C:\\Users\\runneradmin\\AppData\\Local\\clis\\bin\\sweep.cmd';
    const marker = JSON.stringify({
      schemaVersion: 1,
      method: 'script',
      tool: 'sweep',
      packageName: '@iyowei/sweep-cli',
      dataDir: 'C:\\Users\\RUNNER~1\\AppData\\Local\\clis',
      appDir: shortApp,
      runtimeDir: 'C:\\Users\\RUNNER~1\\AppData\\Local\\clis\\runtime',
      binPath: shortBin,
    });
    const toLong = (p: string): string => p.replace('RUNNER~1', 'runneradmin');
    const origin = resolveStandaloneOrigin(
      longApp,
      longApp.replaceAll('\\', '/'),
      () => marker,
      (base, ...segs) => `${base}\\${segs.join('\\')}`,
      { realpath: toLong },
    );
    expect(origin?.kind).toBe('standalone');

    expect(
      isRunningWindowsBatchShim(
        shortBin,
        { CLIS_ENTRY_ARGV1: longBin },
        toLong,
      ),
    ).toBe(true);
  });

  test('isSafeScheduledRuntimeDir 拦截系统保留目录子路径, computeStandaloneCleanupTargets 忽略点目录', () => {
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\Windows\\System32\\runtime',
        'C:\\Windows\\System32',
      ),
    ).toBe(false);
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\Program Files\\Vendor\\runtime',
        'C:\\Program Files\\Vendor',
      ),
    ).toBe(false);
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\ProgramData\\Acme\\runtime',
        'C:\\ProgramData\\Acme',
      ),
    ).toBe(false);

    const targets = computeStandaloneCleanupTargets(
      {
        kind: 'standalone',
        tool: 'sweep',
        packageName: '@iyowei/sweep-cli',
        dataDir: '/home/u/.local/share/clis',
        appDir: '/home/u/.local/share/clis/apps/sweep',
        runtimeDir: '/home/u/.local/share/clis/runtime',
        binPath: '/home/u/.local/bin/sweep',
        reason: 'standalone',
        packageRoot: '/home/u/.local/share/clis/apps/sweep',
      },
      () => ['sweep', '.DS_Store', '.clis-staging-123'],
      (p) => p === '/home/u/.local/share/clis/runtime',
    );
    expect(targets.hasOtherApps).toBe(false);
    expect(targets.willRemoveRuntime).toBe(true);

    // R3-B04: 拦截 6 类 Windows 延迟清理路径绕过
    for (const [rt, dd] of [
      ['\\\\?\\C:\\Windows\\runtime', '\\\\?\\C:\\Windows'],
      ['\\\\?\\C:\\runtime', '\\\\?\\C:\\'],
      ['C:\\\\Windows\\runtime', 'C:\\\\Windows'],
      ['C:\\.\\Windows\\runtime', 'C:\\.\\Windows'],
      ['C:\\Users\\.\\runtime', 'C:\\Users\\.'],
      ['C:\\PROGRA~1\\runtime', 'C:\\PROGRA~1'],
    ] as const) {
      expect(isSafeScheduledRuntimeDir(rt, dd), dd).toBe(false);
      expect(isSafeScheduledDataDir(dd), dd).toBe(false);
    }

    // R3-B04: listDir 返回 null 时 fail-closed 保留 runtime; 平铺布局识别兄弟目录
    const failClosed = computeStandaloneCleanupTargets(
      {
        kind: 'standalone',
        tool: 'sweep',
        packageName: '@iyowei/sweep-cli',
        dataDir: '/home/u/.local/share/clis',
        appDir: '/home/u/.local/share/clis/apps/sweep',
        runtimeDir: '/home/u/.local/share/clis/runtime',
        binPath: '/home/u/.local/bin/sweep',
        reason: 'standalone',
        packageRoot: '/home/u/.local/share/clis/apps/sweep',
      },
      () => null,
      () => true,
    );
    expect(failClosed.hasOtherApps).toBe(true);
    expect(failClosed.willRemoveRuntime).toBe(false);

    const flatWithSibling = computeStandaloneCleanupTargets(
      {
        kind: 'standalone',
        tool: 'sweep',
        packageName: '@iyowei/sweep-cli',
        dataDir: '/opt/clis',
        appDir: '/opt/clis/sweep',
        runtimeDir: '/opt/clis/runtime',
        binPath: '/opt/clis/bin/sweep',
        reason: 'standalone',
        packageRoot: '/opt/clis/sweep',
      },
      () => ['sweep', 'wake', 'runtime', 'bin'],
      () => true,
    );
    expect(flatWithSibling.hasOtherApps).toBe(true);
    expect(flatWithSibling.willRemoveRuntime).toBe(false);

    // R3-B07: Windows .cmd 引号保护 `=` 并拒收 `%` + 元字符二次展开逃逸; registry URL 拦截 `!^()`
    expect(
      buildWindowsBatchCommandLine('C:\\bin\\bun.cmd', [
        'install',
        '--registry=https://registry.npmjs.org',
      ]),
    ).toContain('"--registry=https://registry.npmjs.org"');
    expect(
      buildWindowsBatchCommandLine('C:\\bin\\bun.cmd', ['x%a%b&calc']),
    ).toBeNull();
    expect(isValidRegistryUrl('https://reg.example.com/%a%b)foo')).toBe(false);
    expect(isValidRegistryUrl('https://reg.example.com/!bang')).toBe(false);
  });
});

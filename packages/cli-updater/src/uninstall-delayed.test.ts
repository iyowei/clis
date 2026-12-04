/**
 * Windows 独立版自卸载延迟清理私有 `bun.exe` 单元测试:
 * 覆盖路径边界守卫、延迟调度成功 (零手动提示) 与调度失败优雅回退手动提示。
 */
import { describe, expect, test } from 'bun:test';

import { STANDALONE_MARKER_FILE } from './detect.ts';
import {
  isRunningWindowsBatchShim,
  isSafeScheduledBinPath,
  isSafeScheduledRuntimeDir,
} from './uninstall-win32-cleanup.ts';
import { runSelfUninstall } from './uninstall.ts';
import type { PackageMeta } from './update.ts';

function makeMeta(pkgRoot: string): PackageMeta {
  return {
    name: '@iyowei/sweep-cli',
    version: '1.3.0',
    isPrivate: false,
    rawPackageRoot: pkgRoot,
    packageRoot: pkgRoot,
  };
}

describe('Windows 独立版卸载私有 runtime 延迟清理', () => {
  test('isSafeScheduledRuntimeDir 严格限定 .../clis/runtime 边界并拦截危险路径', () => {
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\Users\\demo\\AppData\\Local\\clis\\runtime',
        'C:\\Users\\demo\\AppData\\Local\\clis',
      ),
    ).toBe(true);
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\Users\\demo\\AppData\\Local\\clis',
        'C:\\Users\\demo\\AppData\\Local\\clis',
      ),
    ).toBe(false);
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\Windows\\System32',
        'C:\\Users\\demo\\AppData\\Local\\clis',
      ),
    ).toBe(false);
    expect(
      isSafeScheduledRuntimeDir(
        'C:\\Users\\demo\\AppData\\Local\\clis\\runtime\nrm -rf /',
        'C:\\Users\\demo\\AppData\\Local\\clis',
      ),
    ).toBe(false);
  });

  test('win32 同步删 runtimeDir 报 EBUSY 时自动派生延迟清理, 调度失败再回退手动提示', async () => {
    const dataDir = 'C:\\Users\\demo\\AppData\\Local\\clis';
    const appDir = `${dataDir}\\apps\\sweep`;
    const runtimeDir = `${dataDir}\\runtime`;
    const binPath = `${dataDir}\\bin\\sweep.cmd`;
    const marker = JSON.stringify({
      schemaVersion: 1,
      method: 'script',
      tool: 'sweep',
      packageName: '@iyowei/sweep-cli',
      dataDir,
      appDir,
      runtimeDir,
      binPath,
    });

    const runCase = async (scheduleOk: boolean) => {
      const scheduledCalls: Array<{
        binPath?: string;
        runtimeDir?: string;
        dataDir: string;
      }> = [];
      const out: string[] = [];
      const code = await runSelfUninstall({
        binName: 'sweep',
        meta: makeMeta(appDir),
        argv: ['--yes', '--keep-config', '--json', '--lang', 'en'],
        io: { out: (l) => out.push(l), err: () => {} },
        deps: {
          platform: 'win32',
          homeDir: 'C:\\Users\\demo',
          env: {
            USERPROFILE: 'C:\\Users\\demo',
            LOCALAPPDATA: 'C:\\Users\\demo\\AppData\\Local',
            PATH: 'C:\\Windows\\System32',
          },
          readText: (p) => (p.endsWith(STANDALONE_MARKER_FILE) ? marker : null),
          pathExists: (p) => p === binPath || p === appDir || p === runtimeDir,
          listDir: () => ['sweep'],
          rmFile: () => {},
          rmDirRecursive: (p) => {
            if (p === runtimeDir) {
              throw Object.assign(new Error('EBUSY'), { code: 'EBUSY' });
            }
          },
          rmEmptyDir: () => {},
          isFile: () => false,
          scheduleDelayedCleanup: (args) => {
            scheduledCalls.push({
              ...(args.binPath !== undefined ? { binPath: args.binPath } : {}),
              ...(args.runtimeDir !== undefined
                ? { runtimeDir: args.runtimeDir }
                : {}),
              dataDir: args.dataDir,
            });
            return scheduleOk;
          },
        },
      });
      return {
        code,
        scheduledCalls,
        payload: JSON.parse(out.join('\n')) as {
          ok: boolean;
          scheduledRemovalPaths?: string[];
          warnings: string[];
        },
      };
    };

    const okCase = await runCase(true);
    expect(okCase.code).toBe(0);
    expect(okCase.scheduledCalls).toEqual([{ runtimeDir, dataDir }]);
    expect(okCase.payload.ok).toBe(true);
    expect(okCase.payload.scheduledRemovalPaths).toEqual([runtimeDir]);
    expect(okCase.payload.warnings).toEqual([]);

    const fallbackCase = await runCase(false);
    expect(fallbackCase.code).toBe(0);
    expect(fallbackCase.payload.ok).toBe(true);
    expect(fallbackCase.payload.scheduledRemovalPaths).toBeUndefined();
    expect(fallbackCase.payload.warnings.length).toBe(1);
    expect(fallbackCase.payload.warnings[0]).toContain(runtimeDir);
  });

  test('经 .cmd 包装入口自卸载时延迟清理自身 .cmd 避免 cmd.exe 找不到批处理报错, 且多工具共存不碰 runtime', async () => {
    const dataDir = 'C:\\Users\\demo\\AppData\\Local\\clis';
    const appDir = `${dataDir}\\apps\\sweep`;
    const runtimeDir = `${dataDir}\\runtime`;
    const binPath = `${dataDir}\\bin\\sweep.cmd`;
    expect(isSafeScheduledBinPath(binPath)).toBe(true);
    expect(isSafeScheduledBinPath(`${dataDir}\\bin\\..\\sweep.cmd`)).toBe(
      false,
    );
    expect(
      isRunningWindowsBatchShim(binPath, {
        CLIS_ENTRY_ARGV1: binPath.toLowerCase(),
      }),
    ).toBe(true);
    expect(isRunningWindowsBatchShim(binPath, {})).toBe(false);

    const marker = JSON.stringify({
      schemaVersion: 1,
      method: 'script',
      tool: 'sweep',
      packageName: '@iyowei/sweep-cli',
      dataDir,
      appDir,
      runtimeDir,
      binPath,
    });
    const syncRemovedFiles: string[] = [];
    const scheduledCalls: Array<{
      binPath?: string;
      runtimeDir?: string;
      dataDir: string;
    }> = [];
    const out: string[] = [];

    const code = await runSelfUninstall({
      binName: 'sweep',
      meta: makeMeta(appDir),
      argv: ['--yes', '--keep-config', '--json', '--lang', 'en'],
      io: { out: (l) => out.push(l), err: () => {} },
      deps: {
        platform: 'win32',
        homeDir: 'C:\\Users\\demo',
        env: {
          USERPROFILE: 'C:\\Users\\demo',
          LOCALAPPDATA: 'C:\\Users\\demo\\AppData\\Local',
          PATH: 'C:\\Windows\\System32',
          CLIS_ENTRY_ARGV1: binPath,
        },
        readText: (p) => (p.endsWith(STANDALONE_MARKER_FILE) ? marker : null),
        pathExists: (p) => p === binPath || p === appDir || p === runtimeDir,
        listDir: () => ['sweep', 'wake'],
        rmFile: (p) => {
          syncRemovedFiles.push(p);
        },
        rmDirRecursive: () => {},
        rmEmptyDir: () => {},
        isFile: () => false,
        scheduleDelayedCleanup: (args) => {
          scheduledCalls.push({
            ...(args.binPath !== undefined ? { binPath: args.binPath } : {}),
            ...(args.runtimeDir !== undefined
              ? { runtimeDir: args.runtimeDir }
              : {}),
            dataDir: args.dataDir,
          });
          return true;
        },
      },
    });
    expect(code).toBe(0);
    expect(syncRemovedFiles).toEqual([]);
    expect(scheduledCalls).toEqual([{ binPath, dataDir }]);
    const payload = JSON.parse(out.join('\n')) as {
      scheduledRemovalPaths?: string[];
      warnings: string[];
    };
    expect(payload.scheduledRemovalPaths).toEqual([binPath]);
    expect(payload.warnings).toEqual([]);
  });
});

describe('元数据缺失错误码对齐', () => {
  test('缺少 meta 与 entryMetaUrl 时 uninstall --json 与 update 统一返回 PACKAGE_META_FAILED', async () => {
    const errLines: string[] = [];
    const code = await runSelfUninstall({
      binName: 'sweep',
      argv: ['--yes', '--json'],
      locale: 'en',
      io: { out: () => {}, err: (l) => errLines.push(l) },
    });
    expect(code).toBe(1);
    const parsed = JSON.parse(errLines.join('\n')) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(parsed.ok).toBe(false);
    expect(parsed.error.code).toBe('PACKAGE_META_FAILED');
    expect(parsed.error.message).toContain('Failed to read package metadata');
  });
});

/**
 * `AppleSmcTransport` 跨平台分支、原生助手防漂移完整性校验、跨代 C SMC 协议矩阵与 macOS 只读真机冒烟测试。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { verifyNativeHelperIntegrity } from '../scripts/build-native.ts';
import { isFanError } from './errors.ts';
import { resolveNativeTestHarness } from './ipc.fixtures.ts';
import { resolveNativeHelperPath } from './native-helper.ts';
import { createAppleSmcTransport } from './smc-apple.ts';

const NATIVE_HARNESS = resolveNativeTestHarness();

describe('原生 fan-helper 产物完整性 (跨平台)', () => {
  test('native/*.{c,h} 源码与预编译 Universal Mach-O 二进制摘要严格匹配 meta 清单', () => {
    const verdict = verifyNativeHelperIntegrity();
    expect(verdict.ok ? '' : verdict.reason).toBe('');
    if (verdict.ok) {
      expect(verdict.meta.arches).toEqual(['arm64', 'x86_64']);
      expect(verdict.meta.binaryBytes).toBeGreaterThan(32_000);
    }
    expect(existsSync(resolveNativeHelperPath())).toBe(true);
  });
});

describe('createAppleSmcTransport (注入)', () => {
  test('非 macOS 平台拒绝并抛 UNSUPPORTED_PLATFORM', () => {
    const transport = createAppleSmcTransport({ platform: 'linux' });
    try {
      transport.readFans();
      throw new Error('Expected UNSUPPORTED_PLATFORM');
    } catch (err) {
      expect(isFanError(err)).toBe(true);
      if (isFanError(err)) expect(err.code).toBe('UNSUPPORTED_PLATFORM');
    }
    expect(transport.isMacsFanControlRunning()).toBe(false);
  });

  test('缺少原生助手时抛 SMC_UNAVAILABLE (reason=missing_helper)', () => {
    const transport = createAppleSmcTransport({
      platform: 'darwin',
      helperBin: '/nonexistent/fan-helper',
      exists: () => false,
    });
    try {
      transport.readFans();
      throw new Error('Expected SMC_UNAVAILABLE');
    } catch (err) {
      expect(isFanError(err)).toBe(true);
      if (isFanError(err)) {
        expect(err.code).toBe('SMC_UNAVAILABLE');
        expect(err.details?.reason).toBe('missing_helper');
      }
    }
  });

  test('非 root 写操作经绝对路径 sudo 调用原生 fan-helper, 读操作不走 sudo', () => {
    const calls: Array<{ cmd: string; args: string[] }> = [];
    const fakeFans = JSON.stringify([
      {
        index: 0,
        actualRpm: 3000,
        targetRpm: 3000,
        minRpm: 1350,
        maxRpm: 6250,
        mode: 'manual',
        percent: 33.7,
      },
    ]);
    const helperPath = '/stub/assets/bin/fan-helper';
    const transport = createAppleSmcTransport({
      platform: 'darwin',
      helperBin: helperPath,
      geteuid: () => 501,
      exists: () => true,
      spawnSyncFn: ((cmd: string, args: string[]) => {
        calls.push({ cmd, args: [...args] });
        return {
          pid: 1,
          output: ['', fakeFans, ''],
          stdout: fakeFans,
          stderr: '',
          status: 0,
          signal: null,
        };
      }) as never,
    });

    const read = transport.readFans();
    expect(read[0]?.actualRpm).toBe(3000);
    expect(calls[0]?.cmd).toBe(helperPath);
    expect(calls[0]?.args[0]).toBe('smc');

    const written = transport.applyWrites([
      { kind: 'manual', fanIndex: 0, targetRpm: 4000 },
    ]);
    expect(written).toHaveLength(1);
    expect(calls[1]?.cmd).toBe('/usr/bin/sudo');
    expect(calls[1]?.args[0]).toBe(helperPath);
    expect(calls[1]?.args[1]).toBe('smc');
  });

  test('支持新格式 { fans, hotspotTempC } 返回并缓存芯片温度', () => {
    const payload = JSON.stringify({
      fans: [
        {
          index: 0,
          actualRpm: 2500,
          targetRpm: 2500,
          minRpm: 1350,
          maxRpm: 6250,
          mode: 'manual',
          percent: 23.5,
        },
      ],
      hotspotTempC: 54.6,
    });
    const transport = createAppleSmcTransport({
      platform: 'darwin',
      geteuid: () => 501,
      exists: () => true,
      spawnSyncFn: (() => ({
        pid: 1,
        output: ['', payload, ''],
        stdout: payload,
        stderr: '',
        status: 0,
        signal: null,
      })) as never,
    });
    const fans = transport.readFans();
    expect(fans).toHaveLength(1);
    expect(transport.readHotspotTempC?.()).toBe(54.6);
  });

  test('只读超时 (ETIMEDOUT) 转换为结构化 SMC_UNAVAILABLE', () => {
    const transport = createAppleSmcTransport({
      platform: 'darwin',
      exists: () => true,
      readTimeoutMs: 50,
      spawnSyncFn: (() => ({
        pid: 1,
        output: ['', '', ''],
        stdout: '',
        stderr: '',
        status: null,
        signal: null,
        error: Object.assign(new Error('spawnSync ETIMEDOUT'), {
          code: 'ETIMEDOUT',
        }),
      })) as never,
    });
    try {
      transport.readFans();
      throw new Error('Expected SMC_UNAVAILABLE');
    } catch (err) {
      expect(isFanError(err)).toBe(true);
      if (isFanError(err)) expect(err.code).toBe('SMC_UNAVAILABLE');
    }
  });

  test('root 写操作与 pgrep 冲突探测均附带非交互 stdio 与超时守卫', () => {
    const optsSeen: Array<{
      cmd: string;
      stdio: unknown;
      timeout: number | undefined;
    }> = [];
    const fakeFans = JSON.stringify([
      {
        index: 0,
        actualRpm: 4000,
        targetRpm: 4000,
        minRpm: 1350,
        maxRpm: 6250,
        mode: 'manual',
        percent: 54.1,
      },
    ]);
    const helperPath = '/stub/assets/bin/fan-helper';
    const transport = createAppleSmcTransport({
      platform: 'darwin',
      helperBin: helperPath,
      geteuid: () => 0,
      exists: () => true,
      readTimeoutMs: 4321,
      writeTimeoutMs: 12_345,
      spawnSyncFn: ((
        cmd: string,
        _args: string[],
        opts: { stdio?: unknown; timeout?: number },
      ) => {
        optsSeen.push({ cmd, stdio: opts.stdio, timeout: opts.timeout });
        return {
          pid: 1,
          output: ['', fakeFans, ''],
          stdout: fakeFans,
          stderr: '',
          status: 0,
          signal: null,
        };
      }) as never,
    });

    transport.applyWrites([{ kind: 'manual', fanIndex: 0, targetRpm: 4000 }]);
    expect(transport.isMacsFanControlRunning()).toBe(true);
    expect(optsSeen[0]).toEqual({
      cmd: helperPath,
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 12_345,
    });
    expect(optsSeen[1]?.timeout).toBe(4321);
    expect(optsSeen[1]?.stdio).toBe('ignore');
  });
});

describe('原生 C SMC 跨代协议矩阵仿真 (M5 / M1-M2 / M3-M4 Ftst / Intel FS! / 无风扇)', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '兼容 F0md、F0Md (含延迟回读与拒绝报错)、M3/M4 Ftst 解锁与复位、Intel FS! 位掩码与 FNum 缺失',
    () => {
      const res = spawnSync(NATIVE_HARNESS!, ['smc-matrix'], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      const detail = [res.error?.message, res.stderr]
        .filter(Boolean)
        .join('\n');
      expect(res.status, detail).toBe(0);
      expect(res.stdout.trim()).toBe('ALL_OK');
    },
    25_000,
  );
});

describe('原生 fan-helper 自检与 AppleSMC 真机只读冒烟 (仅 macOS)', () => {
  test.skipIf(process.platform !== 'darwin')(
    '预编译 Universal Mach-O 助手通过 self-test 且支持 readFans() 只读冒烟',
    () => {
      const helper = resolveNativeHelperPath();
      const st = spawnSync(helper, ['self-test'], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      expect(st.status, st.stderr).toBe(0);
      expect(JSON.parse(st.stdout.trim())).toMatchObject({ ok: true });

      const transport = createAppleSmcTransport();
      try {
        const fans = transport.readFans();
        expect(Array.isArray(fans)).toBe(true);
        if (fans.length > 0) {
          expect(fans[0]!.maxRpm).toBeGreaterThan(fans[0]!.minRpm);
        }
      } catch (error) {
        expect(isFanError(error)).toBe(true);
        if (isFanError(error)) {
          const expectedHardwareMissing =
            error.code === 'SMC_UNAVAILABLE' ||
            (error.code === 'SMC_COMMAND_FAILED' &&
              /AppleSMC|FNum|IOServiceOpen/i.test(error.message));
          expect(expectedHardwareMissing, error.message).toBe(true);
        }
      }
    },
    20_000,
  );

  test.skipIf(process.platform !== 'darwin')(
    '从当前 native/*.c (含 main.c) 现场重编原生助手并通过 ASan/UBSan self-test 溯源验真',
    () => {
      const nativeDir = join(import.meta.dir, '..', 'native');
      const cFiles = readdirSync(nativeDir)
        .filter((f) => f.endsWith('.c'))
        .sort()
        .map((f) => join(nativeDir, f));
      const outDir = mkdtempSync(join(tmpdir(), 'fan-helper-provenance-'));
      const outBin = join(outDir, 'fan-helper-check');
      try {
        const cc = spawnSync(
          'clang',
          [
            '-std=c11',
            '-O1',
            '-g',
            '-fno-omit-frame-pointer',
            '-fsanitize=address,undefined',
            '-Wall',
            '-Wextra',
            '-Werror',
            ...cFiles,
            '-framework',
            'IOKit',
            '-framework',
            'CoreFoundation',
            '-lpthread',
            '-o',
            outBin,
          ],
          {
            encoding: 'utf8',
            stdio: ['ignore', 'pipe', 'pipe'],
            timeout: 60_000,
          },
        );
        expect(cc.status, cc.stderr).toBe(0);

        const st = spawnSync(outBin, ['self-test'], {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        });
        expect(st.status, st.stderr).toBe(0);
        expect(JSON.parse(st.stdout.trim())).toMatchObject({ ok: true });
      } finally {
        rmSync(outDir, { recursive: true, force: true });
      }
    },
    60_000,
  );
});

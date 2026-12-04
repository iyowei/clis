/**
 * `@iyowei/fan` 非交互模式 (`nonInteractive: true`) `sudo -n` 与超时防挂死回归测试。
 */
import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { installPersistDaemon } from './daemon.ts';
import { isFanError } from './errors.ts';
import { createAppleSmcTransport } from './smc-apple.ts';
import { createMacOsFanStateStore } from './state.ts';

describe('@iyowei/fan 非交互 sudo -n 防挂死回归', () => {
  test('nonInteractive 模式强制向 sudo 传入 -n + 超时且关 stdin, 立即返回 PERMISSION_DENIED 不挂死 /dev/tty', () => {
    const calls: Array<{
      cmd: string;
      args: readonly string[];
      stdio: unknown;
      timeout: unknown;
    }> = [];
    const fakeSpawn = ((
      cmd: string,
      args: readonly string[],
      opts?: { stdio?: unknown; timeout?: unknown },
    ) => {
      calls.push({ cmd, args, stdio: opts?.stdio, timeout: opts?.timeout });
      return {
        pid: 1,
        output: ['', '', 'sudo: a password is required\n'],
        stdout: '',
        stderr: 'sudo: a password is required\n',
        status: 1,
        signal: null,
      };
    }) as never;

    const dir = mkdtempSync(join(tmpdir(), 'fan-noninteractive-'));
    try {
      const statePath = join(dir, 'state.json');
      const smc = createAppleSmcTransport({
        platform: 'darwin',
        geteuid: () => 501,
        exists: () => true,
        spawnSyncFn: fakeSpawn,
        writeTimeoutMs: 15_000,
        nonInteractive: true,
        locale: 'en',
      });
      const privStore = createMacOsFanStateStore({
        platform: 'darwin',
        statePath: '/Library/Application Support/iyowei-fan/state.json',
        geteuid: () => 501,
        exists: () => true,
        spawnSyncFn: fakeSpawn,
        writeTimeoutMs: 15_000,
        nonInteractive: true,
        locale: 'en',
      });

      const runners = [
        () =>
          installPersistDaemon({
            platform: 'darwin',
            plistPath: join(dir, 'p.plist'),
            daemonScriptPath: join(dir, 'fan-helper'),
            statePath,
            geteuid: () => 501,
            exists: () => true,
            spawnSyncFn: fakeSpawn,
            writeTimeoutMs: 15_000,
            nonInteractive: true,
            locale: 'en',
          }),
        () =>
          smc.applyWrites([{ kind: 'manual', fanIndex: 0, targetRpm: 3000 }]),
        () =>
          privStore.write({
            version: 1,
            updatedAt: '2026-12-04T00:00:00Z',
            fans: { '0': { mode: 'auto' } },
          }),
      ];

      for (const fn of runners) {
        try {
          fn();
          throw new Error('Expected PERMISSION_DENIED');
        } catch (err) {
          expect(isFanError(err)).toBe(true);
          if (isFanError(err)) {
            expect(err.code).toBe('PERMISSION_DENIED');
            expect(err.details?.reason).toBe('sudo_denied');
          }
        }
      }

      expect(calls.length).toBe(3);
      for (const c of calls) {
        expect(c.cmd).toBe('/usr/bin/sudo');
        expect(c.args[0]).toBe('-n');
        expect(c.stdio).toEqual(['ignore', 'pipe', 'pipe']);
        expect(c.timeout).toBe(15_000);
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

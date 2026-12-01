/**
 * 本地守护 Unix Domain Socket IPC 正向全链路、单次 sudo 冷启动与通道降级测试:
 * - 在强制要求密码的 sudo 诱饵下, 守护就绪后 set/max/min/auto/--once/apply 全程 0 次 sudo 写入;
 * - 冷启动首次写入模拟 timestamp_timeout=0 非免密 sudo: 仅 1 次 sudo 装守护, 第 2 次即拒仍完整成功;
 * - 套接字缺失或陈旧死链时准确归类为 ipc_unavailable 并安全回退暴露 sudo_denied。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { chmodSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { createFanController } from './controller.ts';
import { FanError, isFanError } from './errors.ts';
import {
  DUAL_IPC_FANS,
  type LiveFakeDaemon,
  createIpcTestSandbox,
  resolveIpcTestPython3,
} from './ipc.fixtures.ts';
import { createMacOsDaemonIpc, isIpcUnavailableError } from './ipc.ts';
import { createAppleSmcTransport } from './smc-apple.ts';
import { createMacOsFanStateStore } from './state.ts';
import type { FanInfo, PersistDaemonStatus } from './types.ts';

const TEST_PYTHON3 = resolveIpcTestPython3();
const sandbox = createIpcTestSandbox(TEST_PYTHON3);

afterEach(() => {
  sandbox.cleanup();
}, 30_000);

function makeDaemonStatus(
  dir: string,
  statePath: string,
  socketPath: string,
): PersistDaemonStatus {
  return {
    installed: true,
    running: true,
    label: 'com.iyowei.fan',
    plistPath: join(dir, 'plist'),
    daemonScriptPath: join(dir, 'daemon.py'),
    statePath,
    socketPath,
    ipcReady: true,
    logPath: join(dir, 'fan.log'),
    state: null,
  };
}

function readFansFromDaemon(daemon: LiveFakeDaemon | null): FanInfo[] {
  if (daemon === null) return DUAL_IPC_FANS.map((f) => ({ ...f }));
  const tr = daemon.readTrace();
  return DUAL_IPC_FANS.map((f) => {
    const cur = tr.fans[String(f.index)]!;
    return {
      ...f,
      mode: cur.mode as 'auto' | 'manual',
      targetRpm: cur.target,
      actualRpm: cur.target,
    };
  });
}

describe('本地守护 Unix Socket IPC 正向全链路与免重复 sudo 验真', () => {
  test.skipIf(TEST_PYTHON3 === null)(
    '在强制要求密码的 sudo 诱饵下, 守护就绪后 set/max/min/auto/--once/apply 全程 0 次 sudo 写入',
    () => {
      const dir = sandbox.makeShortTempDir();
      const socketPath = join(dir, 'fan.sock');
      const statePath = join(dir, 'state.json');
      const daemon = sandbox.startFakeIpcDaemon({ dir, socketPath, statePath });

      const sudoCalls: string[] = [];
      const blockedSudoBin = join(dir, 'password-required-sudo');
      writeFileSync(
        blockedSudoBin,
        '#!/bin/sh\necho "sudo: a password is required" >&2\nexit 1\n',
        'utf8',
      );
      chmodSync(blockedSudoBin, 0o755);

      const transport = createAppleSmcTransport({
        platform: 'darwin',
        python3Bin: TEST_PYTHON3!,
        sudoBin: blockedSudoBin,
        geteuid: () => 501,
        spawnSyncFn: ((cmd: string, args: string[]) => {
          if (cmd === blockedSudoBin) {
            sudoCalls.push(`${cmd} ${args.join(' ')}`);
            return {
              pid: 1,
              output: ['', '', 'sudo: a password is required\n'],
              stdout: '',
              stderr: 'sudo: a password is required\n',
              status: 1,
              signal: null,
            };
          }
          const out = JSON.stringify({
            fans: readFansFromDaemon(daemon),
            hotspotTempC: 58.4,
          });
          return {
            pid: 1,
            output: ['', out, ''],
            stdout: out,
            stderr: '',
            status: 0,
            signal: null,
          };
        }) as never,
      });

      const stateStore = createMacOsFanStateStore({
        statePath,
        platform: 'darwin',
        sudoBin: blockedSudoBin,
        geteuid: () => 501,
        spawnSyncFn: (() => {
          sudoCalls.push('stateStore-sudo');
          return {
            pid: 1,
            output: ['', '', 'sudo: a password is required\n'],
            stdout: '',
            stderr: 'sudo: a password is required\n',
            status: 1,
            signal: null,
          };
        }) as never,
      });

      const ipc = createMacOsDaemonIpc({
        socketPath,
        platform: process.platform,
        python3Bin: TEST_PYTHON3!,
        requireRootSocket: false,
      });

      const fan = createFanController({
        transport,
        stateStore,
        daemonIpc: ipc,
        ensureDaemon: () => ({
          action: 'unchanged',
          status: makeDaemonStatus(dir, statePath, socketPath),
        }),
        platform: 'darwin',
      });

      const setRes = fan.set({ speed: '60%' });
      expect(setRes.didPersist).toBe(true);
      expect(setRes.hotspotTempC).toBe(58.4);
      expect(setRes.fans.every((f) => f.mode === 'manual')).toBe(true);
      expect(setRes.persisted?.fans['0']).toMatchObject({
        mode: 'manual',
        kind: 'percent',
        value: 60,
        strategy: 'floor',
      });

      expect(fan.max().fans.map((f) => f.targetRpm)).toEqual([6250, 6750]);
      expect(fan.min().fans.map((f) => f.targetRpm)).toEqual([1350, 1350]);

      const autoRes = fan.auto();
      expect(autoRes.fans.every((f) => f.mode === 'auto')).toBe(true);
      expect(autoRes.persisted?.fans['0']).toEqual({ mode: 'auto' });

      const onceRes = fan.set({ speed: '80%', persist: false });
      expect(onceRes.didPersist).toBe(false);
      expect(onceRes.fans.every((f) => f.mode === 'manual')).toBe(true);
      expect(stateStore.read()?.fans['0']).toEqual({ mode: 'auto' });
      expect(daemon.readTrace().detached).toEqual([0, 1]);

      const applyRes = fan.apply();
      expect(applyRes.fans.every((f) => f.mode === 'auto')).toBe(true);
      expect(daemon.readTrace().detached).toEqual([]);

      // 裸命令名 (如 Linux CI 上的 'python3') 须走 PATH 解析, 不被 existsSync('python3') 误拦
      const bareCmdIpc = createMacOsDaemonIpc({
        socketPath,
        platform: process.platform,
        python3Bin: 'python3',
        requireRootSocket: false,
      });
      expect(bareCmdIpc.ping()).toBe(true);

      expect(sudoCalls).toEqual([]);
    },
    30_000,
  );

  test.skipIf(TEST_PYTHON3 === null)(
    '冷启动首次写入 (模拟 timestamp_timeout=0 非免密 sudo): 全程仅 1 次 sudo 装守护, 第 2 次即阻断仍完整成功',
    () => {
      const dir = sandbox.makeShortTempDir();
      const socketPath = join(dir, 'fan.sock');
      const statePath = join(dir, 'state.json');

      let sudoInvocations = 0;
      let startedDaemon: LiveFakeDaemon | null = null;

      const ipc = createMacOsDaemonIpc({
        socketPath,
        platform: process.platform,
        python3Bin: TEST_PYTHON3!,
        requireRootSocket: false,
      });

      const fan = createFanController({
        transport: {
          readFans: () => readFansFromDaemon(startedDaemon),
          applyWrites() {
            sudoInvocations += 1;
            throw new FanError(
              'PERMISSION_DENIED',
              'sudo: a password is required',
              { details: { reason: 'sudo_denied' } },
            );
          },
          isMacsFanControlRunning: () => false,
        },
        stateStore: {
          path: statePath,
          read: () =>
            createMacOsFanStateStore({ statePath, platform: 'darwin' }).read(),
          write() {
            sudoInvocations += 1;
            throw new FanError(
              'PERMISSION_DENIED',
              'sudo: a password is required',
              { details: { reason: 'sudo_denied' } },
            );
          },
        },
        daemonIpc: ipc,
        ensureDaemon: () => {
          if (startedDaemon !== null) {
            return {
              action: 'unchanged',
              status: makeDaemonStatus(dir, statePath, socketPath),
            };
          }
          sudoInvocations += 1;
          if (sudoInvocations > 1) {
            throw new FanError(
              'PERMISSION_DENIED',
              'sudo: a password is required',
            );
          }
          startedDaemon = sandbox.startFakeIpcDaemon({
            dir,
            socketPath,
            statePath,
          });
          return {
            action: 'installed',
            status: makeDaemonStatus(dir, statePath, socketPath),
          };
        },
        platform: 'darwin',
      });

      const first = fan.max();
      expect(sudoInvocations).toBe(1);
      expect(first.daemonAction).toBe('installed');
      expect(first.didPersist).toBe(true);
      expect(first.fans.map((f) => f.targetRpm)).toEqual([6250, 6750]);

      expect(fan.set({ speed: '50%' }).didPersist).toBe(true);
      expect(fan.auto().fans.every((f) => f.mode === 'auto')).toBe(true);
      expect(fan.set({ speed: '75%', persist: false }).didPersist).toBe(false);
      expect(fan.apply().fans.every((f) => f.mode === 'auto')).toBe(true);
      expect(sudoInvocations).toBe(1);
    },
    30_000,
  );
});

describe('本地守护 IPC 缺席与死链降级守卫', () => {
  test.skipIf(TEST_PYTHON3 === null)(
    '套接字缺失或陈旧死链时准确判为 ipc_unavailable, fan auto/--once 安全回退并暴露 sudo_denied',
    () => {
      const dir = sandbox.makeShortTempDir();
      const missingSock = join(dir, 'absent.sock');
      const ipc = createMacOsDaemonIpc({
        socketPath: missingSock,
        platform: process.platform,
        python3Bin: TEST_PYTHON3!,
        requireRootSocket: false,
      });
      expect(ipc.ping()).toBe(false);

      let directFallbackHit = false;
      const fan = createFanController({
        transport: {
          readFans: () => DUAL_IPC_FANS.map((f) => ({ ...f })),
          applyWrites() {
            directFallbackHit = true;
            throw new FanError(
              'PERMISSION_DENIED',
              'sudo 提权失败: sudo: a password is required',
              { details: { reason: 'sudo_denied' } },
            );
          },
          isMacsFanControlRunning: () => false,
        },
        daemonIpc: ipc,
        ensureDaemon: false,
        platform: 'darwin',
      });

      try {
        fan.auto({ persist: false });
        throw new Error('Expected sudo_denied after fallback');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('PERMISSION_DENIED');
          expect(err.details?.reason).toBe('sudo_denied');
        }
      }
      expect(directFallbackHit).toBe(true);

      const deadDir = sandbox.makeShortTempDir();
      const deadSock = join(deadDir, 'dead.sock');
      const live = sandbox.startFakeIpcDaemon({
        dir: deadDir,
        socketPath: deadSock,
        statePath: join(deadDir, 'state.json'),
      });
      live.killHard();
      const waitBuf = new Int32Array(new SharedArrayBuffer(4));
      Atomics.wait(waitBuf, 0, 0, 150);
      const deadClient = createMacOsDaemonIpc({
        socketPath: deadSock,
        platform: process.platform,
        python3Bin: TEST_PYTHON3!,
        requireRootSocket: false,
      });
      try {
        deadClient.mutate({
          requests: [{ kind: 'auto', fanIndex: 0 }],
          persist: false,
        });
        throw new Error('Expected ipc_unavailable for stale dead socket');
      } catch (err) {
        expect(isIpcUnavailableError(err)).toBe(true);
      }
    },
    30_000,
  );
});

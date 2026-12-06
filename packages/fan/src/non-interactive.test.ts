/**
 * `@iyowei/fan` 非交互模式 (`nonInteractive: true`) `sudo -n` 与超时防挂死回归测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { createFanController } from './controller.ts';
import { installPersistDaemon } from './daemon.ts';
import { FanError, isFanError } from './errors.ts';
import { createAppleSmcTransport } from './smc-apple.ts';
import {
  createMacOsFanStateStore,
  getEnvSourcedStatePath,
  readPersistedState,
} from './state.ts';
import type {
  FanDaemonIpc,
  FanInfo,
  FanStateStore,
  FanTransport,
  FanWriteRequest,
} from './types.ts';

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

  test('state 读写拦截悬空软链与 symlink/.. 逃逸且绝不先创建写探针 (R2-B02)', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'fan-sym-guard-')));
    try {
      const aDir = join(base, 'a');
      const victimDir = join(base, 'victim');
      const victimNested = join(victimDir, 'nested');
      mkdirSync(aDir, { recursive: true });
      mkdirSync(victimNested, { recursive: true });
      const dirLink = join(aDir, 'link');
      symlinkSync(victimNested, dirLink);

      const dotdotState = `${dirLink}/../state.json`;
      const storeDotdot = createMacOsFanStateStore({
        platform: 'darwin',
        statePath: dotdotState,
        geteuid: () => 501,
        locale: 'en',
      });
      expect(() =>
        storeDotdot.write({
          version: 1,
          updatedAt: '2026-12-04T00:00:00Z',
          fans: { '0': { mode: 'auto' } },
        }),
      ).toThrow(/symlink/i);
      expect(readdirSync(victimDir).filter((n) => n !== 'nested')).toEqual([]);

      const danglingLeaf = join(aDir, 'dangling.json');
      const danglingTarget = join(victimDir, 'never-create.json');
      symlinkSync(danglingTarget, danglingLeaf);
      expect(() => readPersistedState(danglingLeaf, 'en')).toThrow(/symlink/i);
      const storeDangling = createMacOsFanStateStore({
        platform: 'darwin',
        statePath: danglingLeaf,
        geteuid: () => 501,
        locale: 'en',
      });
      expect(() =>
        storeDangling.write({
          version: 1,
          updatedAt: '2026-12-04T00:00:00Z',
          fans: { '0': { mode: 'auto' } },
        }),
      ).toThrow(/symlink/i);
      expect(existsSync(danglingTarget)).toBe(false);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('R5-B02: 局部 --fan N 更新遇 state.json PERMISSION_DENIED 必须阻断而非清空其他风扇状态', () => {
    const writes: FanWriteRequest[][] = [];
    const fans: FanInfo[] = [
      {
        index: 0,
        minRpm: 1200,
        maxRpm: 5000,
        actualRpm: 1200,
        targetRpm: 1200,
        mode: 'auto',
        percent: 0,
      },
      {
        index: 1,
        minRpm: 1200,
        maxRpm: 5000,
        actualRpm: 1200,
        targetRpm: 1200,
        mode: 'auto',
        percent: 0,
      },
    ];
    const transport: FanTransport = {
      readFans: () => fans,
      applyWrites(reqs) {
        writes.push([...reqs]);
        return fans;
      },
      isMacsFanControlRunning: () => false,
    };
    const unreadableStore: FanStateStore = {
      path: '/memory/root-only-state.json',
      read() {
        throw new FanError('PERMISSION_DENIED', 'EACCES reading state.json');
      },
      write() {
        throw new Error('Must not overwrite unreadable state for partial fan');
      },
    };
    const fan = createFanController({
      transport,
      stateStore: unreadableStore,
    });
    expect(() => fan.set({ speed: '50%', fanIndex: 0 })).toThrow(
      'EACCES reading state.json',
    );
    expect(writes).toHaveLength(0);
  });
});

describe('R10-B03: 守护在线时 untrusted_env_path fail-closed', () => {
  test('守护在线时遇 untrusted_env_path 必须 fail-closed 抛错且禁止继续调用 IPC 持久化', () => {
    const envStore = createMacOsFanStateStore({
      env: { FAN_STATE_PATH: '/private/tmp/evil/state.json' },
      platform: 'darwin',
    });
    expect(getEnvSourcedStatePath(envStore)).toBe(
      '/private/tmp/evil/state.json',
    );
    const fans: FanInfo[] = [
      {
        index: 0,
        minRpm: 1200,
        maxRpm: 5000,
        actualRpm: 1200,
        targetRpm: 1200,
        mode: 'auto',
        percent: 0,
      },
    ];
    let ipcMutateCalled = false;
    const daemonIpc: FanDaemonIpc = {
      socketPath: '/var/run/com.iyowei.fan.sock',
      ping: () => true,
      mutate: () => {
        ipcMutateCalled = true;
        return { fans, persisted: null, didPersist: true };
      },
      waitReady: () => true,
    };
    const fan = createFanController({
      transport: {
        readFans: () => fans,
        applyWrites: () => fans,
        isMacsFanControlRunning: () => false,
      },
      stateStore: envStore,
      daemonIpc,
      ensureDaemon: () => {
        throw new FanError('PERMISSION_DENIED', 'untrusted env override', {
          details: { reason: 'untrusted_env_path' },
        });
      },
    });
    expect(() => fan.set({ speed: '50%' })).toThrow(/FAN_STATE_PATH/);
    expect(ipcMutateCalled).toBe(false);
    // R11-B02: fan.auto()、单参 setBoostTemp(60) 与 ensureDaemon: false 均须在读盘/进 IPC 前 fail-closed 拒止
    expect(() => fan.auto()).toThrow(/FAN_STATE_PATH/);
    expect(() => fan.setBoostTemp({ temp: 60 })).toThrow(/FAN_STATE_PATH/);
    expect(ipcMutateCalled).toBe(false);
    const fanNoEnsure = createFanController({
      transport: {
        readFans: () => fans,
        applyWrites: () => fans,
        isMacsFanControlRunning: () => false,
      },
      stateStore: envStore,
      daemonIpc,
      ensureDaemon: false,
    });
    expect(() => fanNoEnsure.set({ speed: '50%' })).toThrow(/FAN_STATE_PATH/);
    expect(ipcMutateCalled).toBe(false);
    // R11-B07: sudo 遇 SIGINT (status=null, stderr='') 归类为 PERMISSION_DENIED 而非 DAEMON_FAILED (exit code null)
    const sigintSpawn = (() => ({
      pid: 1,
      output: ['', '', ''],
      stdout: '',
      stderr: '',
      status: null,
      signal: 'SIGINT' as const,
    })) as never;
    const tmp = mkdtempSync(join(tmpdir(), 'fan-sigint-'));
    try {
      try {
        installPersistDaemon({
          platform: 'darwin',
          plistPath: join(tmp, 'p.plist'),
          daemonScriptPath: join(tmp, 'fan-helper'),
          statePath: join(tmp, 'state.json'),
          geteuid: () => 501,
          exists: () => true,
          spawnSyncFn: sigintSpawn,
          locale: 'en',
        });
        throw new Error('Expected PERMISSION_DENIED');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('PERMISSION_DENIED');
          expect(err.details?.reason).toBe('sudo_denied');
        }
      }
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

describe('R12-B04 / R13-B05: 离线 FAN_STATE_PATH 软链与 nonexistent/.. 折叠守卫', () => {
  test('离线软链零探针、离线 apply 拒止、nonexistent/../../ro 防绕过且局部调速保留其余风扇预设', () => {
    if (process.platform === 'win32') return;
    const fans: FanInfo[] = [
      {
        index: 0,
        minRpm: 1200,
        maxRpm: 5000,
        actualRpm: 1200,
        targetRpm: 1200,
        mode: 'auto',
        percent: 0,
      },
    ];
    const symTmp = mkdtempSync(join(tmpdir(), 'fan-r12-sym-'));
    try {
      const realDir = join(symTmp, 'real-dir');
      const linkDir = join(symTmp, 'link-dir');
      mkdirSync(realDir, { recursive: true });
      symlinkSync(realDir, linkDir);
      const symEnvStore = createMacOsFanStateStore({
        env: { FAN_STATE_PATH: join(linkDir, 'state.json') },
        platform: 'darwin',
        geteuid: () => 501,
        locale: 'en',
      });
      let hwWrites = 0;
      const makeTransport = (list: FanInfo[]): FanTransport => ({
        readFans: () => list,
        applyWrites: () => {
          hwWrites += 1;
          return list;
        },
        isMacsFanControlRunning: () => false,
      });
      const offlineFan = createFanController({
        transport: makeTransport(fans),
        stateStore: symEnvStore,
        ensureDaemon: false,
      });
      expect(() => offlineFan.set({ speed: '50%' })).toThrow(/symlink/i);
      expect(hwWrites).toBe(0);
      expect(readdirSync(realDir)).toEqual([]);

      const rootStatePath = join(symTmp, 'env-state.json');
      writeFileSync(
        rootStatePath,
        JSON.stringify({
          version: 1,
          updatedAt: '2026-12-04T00:00:00.000Z',
          fans: { '0': { mode: 'auto' } },
        }),
        'utf8',
      );
      const rootEnvStore = createMacOsFanStateStore({
        env: { FAN_STATE_PATH: rootStatePath },
        platform: 'darwin',
        geteuid: () => 0,
        locale: 'en',
      });
      const offlineApplyFan = createFanController({
        transport: makeTransport(fans),
        stateStore: rootEnvStore,
        ensureDaemon: false,
      });
      expect(() => offlineApplyFan.apply()).toThrow(/FAN_STATE_PATH/);
      expect(hwWrites).toBe(0);

      const wDir = join(symTmp, 'writable');
      const roDir = join(symTmp, 'ro');
      mkdirSync(wDir, { recursive: true });
      mkdirSync(roDir, { recursive: true });
      chmodSync(roDir, 0o555);
      try {
        const roBypassStore = createMacOsFanStateStore({
          env: {
            FAN_STATE_PATH: `${wDir}/nonexistent/../../ro/state.json`,
          },
          platform: 'darwin',
          geteuid: () => 501,
          locale: 'en',
        });
        const roFan = createFanController({
          transport: makeTransport(fans),
          stateStore: roBypassStore,
          ensureDaemon: false,
        });
        expect(() => roFan.set({ speed: '50%' })).toThrow(/FAN_STATE_PATH/);
        expect(hwWrites).toBe(0);
        expect(existsSync(join(wDir, 'nonexistent'))).toBe(false);
      } finally {
        chmodSync(roDir, 0o755);
      }

      const twoFanState = join(wDir, 'two-fan.json');
      writeFileSync(
        twoFanState,
        JSON.stringify({
          version: 1,
          updatedAt: '2026-12-04T00:00:00.000Z',
          fans: {
            '0': { mode: 'manual', kind: 'percent', value: 40 },
            '1': { mode: 'manual', kind: 'percent', value: 80 },
          },
        }),
        'utf8',
      );
      const mergedStore = createMacOsFanStateStore({
        env: { FAN_STATE_PATH: `${wDir}/ghost-fan/../two-fan.json` },
        platform: 'darwin',
        geteuid: () => 501,
        locale: 'en',
      });
      const twoFans: FanInfo[] = [fans[0]!, { ...fans[0]!, index: 1 }];
      const partialFan = createFanController({
        transport: makeTransport(twoFans),
        stateStore: mergedStore,
        ensureDaemon: false,
      });
      partialFan.set({ speed: '60%', fanIndex: 0 });
      expect(existsSync(join(wDir, 'ghost-fan'))).toBe(false);
      const after = readPersistedState(twoFanState);
      expect(after?.fans['0']).toMatchObject({ mode: 'manual', value: 60 });
      expect(after?.fans['1']).toMatchObject({ mode: 'manual', value: 80 });
    } finally {
      rmSync(symTmp, { recursive: true, force: true });
    }
  });
});

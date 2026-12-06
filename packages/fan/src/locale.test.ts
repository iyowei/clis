/**
 * `@iyowei/fan` 原生双语 (`FanLocale = 'zh' | 'en'`) 契约测试:
 * 核验全部核心 API 在 `locale: 'en'` 下产出的错误、告警与状态明细均零中文残留 (`!/[\u4e00-\u9fff]/`),
 * 同时保持缺省 `'zh'` 向后兼容与全部结构化 `details` 完整。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { createFanController } from './controller.ts';
import {
  ensurePersistDaemon,
  getPersistDaemonStatus,
  installPersistDaemon,
  uninstallPersistDaemon,
} from './daemon.ts';
import { FanError, type FanErrorDetails, isFanError } from './errors.ts';
import { createMacOsDaemonIpc } from './ipc.ts';
import { formatFanErrorFromDetails } from './locale.ts';
import { createAppleSmcTransport } from './smc-apple.ts';
import { parseSpeedSpec } from './speed.ts';
import { createMacOsFanStateStore, readPersistedState } from './state.ts';
import type { FanInfo, FanStateStore, FanTransport } from './types.ts';

const CJK_RE = /[\u4e00-\u9fff]/;

const tempDirs: string[] = [];
afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'fan-locale-test-'));
  tempDirs.push(dir);
  return dir;
}

const DUAL_FANS: FanInfo[] = [
  {
    index: 0,
    actualRpm: 0,
    targetRpm: 0,
    minRpm: 1350,
    maxRpm: 6250,
    mode: 'auto',
    percent: 0,
  },
  {
    index: 1,
    actualRpm: 0,
    targetRpm: 0,
    minRpm: 1350,
    maxRpm: 6750,
    mode: 'auto',
    percent: 0,
  },
];

function makeFakeTransport(mfcRunning = false): FanTransport {
  const fans = DUAL_FANS.map((f) => ({ ...f }));
  return {
    readFans: () => fans.map((f) => ({ ...f })),
    applyWrites(reqs) {
      for (const r of reqs) {
        const fan = fans.find((f) => f.index === r.fanIndex);
        if (fan === undefined) continue;
        fan.mode = r.kind === 'auto' ? 'auto' : 'manual';
        fan.targetRpm = r.kind === 'auto' ? 0 : r.targetRpm;
        fan.actualRpm = fan.targetRpm;
      }
      return fans.map((f) => ({ ...f }));
    },
    isMacsFanControlRunning: () => mfcRunning,
  };
}

function captureFanError(fn: () => unknown): FanError {
  try {
    fn();
  } catch (err) {
    expect(isFanError(err)).toBe(true);
    return err as FanError;
  }
  throw new Error('Expected FanError to be thrown');
}

describe('@iyowei/fan locale="en" 原生英文输出与零 CJK 守卫', () => {
  test('parseSpeedSpec(raw, "en") 全部分支零中文并保留结构化 details', () => {
    const cases: Array<
      [
        (
          | string
          | { kind: 'rpm'; rpm: number }
          | { kind: 'percent'; percent: number }
        ),
        FanErrorDetails['reason'],
      ]
    > = [
      ['', 'empty_speed'],
      ['   ', 'empty_speed'],
      ['+50', 'relative_speed_unsupported'],
      ['+25%', 'relative_speed_unsupported'],
      ['abc', 'invalid_speed_format'],
      ['rpm', 'invalid_speed_format'],
      ['150%', 'invalid_percent'],
      ['-1%', 'invalid_percent'],
      [{ kind: 'percent', percent: 120 }, 'invalid_percent'],
      ['0', 'invalid_rpm'],
      ['0rpm', 'invalid_rpm'],
      ['-500', 'invalid_rpm'],
      [{ kind: 'rpm', rpm: 0 }, 'invalid_rpm'],
    ];

    for (const [input, expectedReason] of cases) {
      const errEn = captureFanError(() => parseSpeedSpec(input, 'en'));
      expect(errEn.code).toBe('INVALID_SPEED');
      expect(errEn.details?.reason).toBe(expectedReason);
      expect(errEn.message).not.toMatch(CJK_RE);
    }

    // 缺省仍向后兼容中文
    const errZh = captureFanError(() => parseSpeedSpec('0'));
    expect(errZh.message).toContain('RPM 必须为正数');
  });

  test('createFanController({ locale: "en" }) 覆盖越界、非法索引、告警、回滚与守护同步失败', () => {
    const dir = makeTempDir();
    const corruptPath = join(dir, 'corrupt.json');
    writeFileSync(corruptPath, '{broken-json', 'utf8');
    const corruptStore = createMacOsFanStateStore({
      statePath: corruptPath,
      locale: 'en',
    });

    const controller = createFanController({
      transport: makeFakeTransport(true),
      stateStore: corruptStore,
      locale: 'en',
    });

    // status: MACS_FAN_CONTROL_RUNNING + STATE_CORRUPT 告警均为原生英文
    const st = controller.status();
    expect(st.warnings.map((w) => w.code)).toEqual([
      'STATE_CORRUPT',
      'MACS_FAN_CONTROL_RUNNING',
    ]);
    for (const w of st.warnings) {
      expect(w.message).not.toMatch(CJK_RE);
    }

    // 越界 RPM
    const rangeErr = captureFanError(() => controller.set({ speed: '50' }));
    expect(rangeErr.code).toBe('INVALID_SPEED');
    expect(rangeErr.details).toMatchObject({
      reason: 'speed_out_of_range',
      received: '50',
      minRpm: 1350,
      maxRpm: 6750,
    });
    expect(rangeErr.message).not.toMatch(CJK_RE);

    // 非法风扇索引
    const idxErr = captureFanError(() => controller.status({ fanIndex: 9 }));
    expect(idxErr.code).toBe('INVALID_FAN_INDEX');
    expect(idxErr.details).toMatchObject({
      reason: 'invalid_fan_index',
      fanIndex: 9,
      maxIndex: 1,
    });
    expect(idxErr.message).not.toMatch(CJK_RE);

    // 无受控风扇
    const emptyCtrl = createFanController({
      transport: {
        readFans: () => [],
        applyWrites: () => [],
        isMacsFanControlRunning: () => false,
      },
      locale: 'en',
    });
    const noFansErr = captureFanError(() => emptyCtrl.status());
    expect(noFansErr.code).toBe('SMC_UNAVAILABLE');
    expect(noFansErr.details?.reason).toBe('no_fans');
    expect(noFansErr.message).not.toMatch(CJK_RE);

    // 跨风扇限幅告警 (FAN_CLAMPED) 为原生英文
    const clamped = controller.set({ speed: '6500', persist: false });
    const clampWarn = clamped.warnings.find((w) => w.code === 'FAN_CLAMPED');
    expect(clampWarn).toBeDefined();
    expect(clampWarn!.message).toContain('Fan 0 target clamped to 6250 RPM');
    expect(clampWarn!.message).not.toMatch(CJK_RE);

    // 写盘失败回滚 (rolled_back) 为原生英文
    const failStore: FanStateStore = {
      path: '/stub/state.json',
      read: () => null,
      write() {
        throw new FanError('DAEMON_FAILED', 'disk write failed');
      },
    };
    const rbCtrl = createFanController({
      transport: makeFakeTransport(false),
      stateStore: failStore,
      locale: 'en',
    });
    const rbErr = captureFanError(() => rbCtrl.max());
    expect(rbErr.message).toContain('hardware fan state rolled back');
    expect(rbErr.message).not.toMatch(CJK_RE);
    expect(rbErr.details?.rollbackStatus).toBe('rolled_back');

    // 守护同步失败 (无 IPC 抛 daemon_sync_failed, 带 launchctl 错误码 5 人性化英文)
    const okStore: FanStateStore = {
      path: '/stub/state.json',
      read: () => null,
      write: () => {},
    };
    const syncFailCtrl = createFanController({
      transport: makeFakeTransport(false),
      stateStore: okStore,
      locale: 'en',
      ensureDaemon: () => {
        throw new FanError(
          'DAEMON_FAILED',
          'Bootstrap failed: 5: Input/output error',
        );
      },
    });
    const syncErr = captureFanError(() => syncFailCtrl.max());
    expect(syncErr.code).toBe('DAEMON_FAILED');
    expect(syncErr.details?.reason).toBe('daemon_sync_failed');
    expect(syncErr.message).toContain('code 5');
    expect(syncErr.message).not.toMatch(CJK_RE);

    // 守护预同步失败但 IPC 存活 -> DAEMON_SYNC_FAILED 告警原生英文且带 detail
    const ipcFallbackCtrl = createFanController({
      transport: makeFakeTransport(false),
      stateStore: okStore,
      locale: 'en',
      daemonIpc: {
        socketPath: '/stub/fan.sock',
        ping: () => true,
        waitReady: () => true,
        mutate: () => ({
          fans: DUAL_FANS.map((f) => ({
            ...f,
            mode: 'manual',
            targetRpm: f.maxRpm,
            actualRpm: f.maxRpm,
            percent: 100,
          })),
          persisted: null,
          didPersist: true,
        }),
      },
      ensureDaemon: () => {
        throw new FanError(
          'DAEMON_FAILED',
          'Bootstrap failed: 5: Input/output error',
        );
      },
    });
    const fallbackReport = ipcFallbackCtrl.max();
    const syncWarn = fallbackReport.warnings.find(
      (w) => w.code === 'DAEMON_SYNC_FAILED',
    );
    expect(syncWarn).toBeDefined();
    expect(syncWarn!.message).toContain('code 5');
    expect(syncWarn!.message).not.toMatch(CJK_RE);
    expect(syncWarn!.detail).toContain('code 5');
    expect(syncWarn!.detail).not.toMatch(CJK_RE);
  });
});

describe('@iyowei/fan AppleSMC / State / Daemon / IPC locale="en" 零 CJK 守卫', () => {
  test('AppleSMC / State / Daemon / IPC 在 locale="en" 下全部错误与状态零中文', () => {
    const dir = makeTempDir();

    // AppleSMC: 非 macOS、缺助手、超时、sudo 拒绝
    const linuxSmc = createAppleSmcTransport({
      platform: 'linux',
      locale: 'en',
    });
    const platErr = captureFanError(() => linuxSmc.readFans());
    expect(platErr.code).toBe('UNSUPPORTED_PLATFORM');
    expect(platErr.message).toContain('current: linux');
    expect(platErr.message).not.toMatch(CJK_RE);

    const missingHelperSmc = createAppleSmcTransport({
      platform: 'darwin',
      helperBin: '/missing/fan-helper',
      exists: () => false,
      locale: 'en',
    });
    const mhErr = captureFanError(() => missingHelperSmc.readFans());
    expect(mhErr.details?.reason).toBe('missing_helper');
    expect(mhErr.message).not.toMatch(CJK_RE);

    const sudoDeniedSmc = createAppleSmcTransport({
      platform: 'darwin',
      geteuid: () => 501,
      exists: () => true,
      locale: 'en',
      spawnSyncFn: (() => ({
        pid: 1,
        output: ['', '', 'sudo: a password is required'],
        stdout: '',
        stderr: 'sudo: a password is required',
        status: 1,
        signal: null,
      })) as never,
    });
    const sudoErr = captureFanError(() =>
      sudoDeniedSmc.applyWrites([{ kind: 'auto', fanIndex: 0 }]),
    );
    expect(sudoErr.code).toBe('PERMISSION_DENIED');
    expect(sudoErr.details?.reason).toBe('sudo_denied');
    expect(sudoErr.message).not.toMatch(CJK_RE);

    // boost_range_invalid 英文解码: start <= 58 建议 63, start > 58 建议 min(95, start + 18)
    const lowRangeMsg = formatFanErrorFromDetails(
      {
        reason: 'boost_range_invalid',
        startTempC: 55,
        fullTempC: 58,
        minSpanC: 5,
      },
      'en',
    );
    expect(lowRangeMsg).toContain("'fan boost 55 63'");
    expect(lowRangeMsg).not.toMatch(CJK_RE);
    const highRangeMsg = formatFanErrorFromDetails(
      {
        reason: 'boost_range_invalid',
        startTempC: 60,
        fullTempC: 63,
        minSpanC: 5,
      },
      'en',
    );
    expect(highRangeMsg).toContain("'fan boost 60 78'");
    expect(highRangeMsg).not.toMatch(CJK_RE);

    // State: 损坏 JSON / 非法 schema / 符号链接
    const badJson = join(dir, 'bad.json');
    writeFileSync(badJson, '{bad', 'utf8');
    const badSchema = join(dir, 'bad-schema.json');
    writeFileSync(badSchema, '{"version":9,"fans":{}}', 'utf8');
    const realFile = join(dir, 'real.json');
    const linkFile = join(dir, 'link.json');
    writeFileSync(realFile, '{"version":1,"updatedAt":"","fans":{}}', 'utf8');
    symlinkSync(realFile, linkFile);

    for (const target of [badJson, badSchema, linkFile]) {
      const stErr = captureFanError(() => readPersistedState(target, 'en'));
      expect(stErr.code).toBe('STATE_CORRUPT');
      expect(stErr.message).not.toMatch(CJK_RE);
    }

    // Daemon: getPersistDaemonStatus stateError, 非 darwin, launchctl 错误 5 (中/英双语)
    const statusEn = getPersistDaemonStatus({
      statePath: badJson,
      plistPath: join(dir, 'no.plist'),
      daemonScriptPath: join(dir, 'no-helper'),
      launchctlBin: join(dir, 'no-launchctl'),
      locale: 'en',
    });
    expect(statusEn.stateError).toBeDefined();
    expect(statusEn.stateError).not.toMatch(CJK_RE);

    for (const run of [
      () => installPersistDaemon({ platform: 'win32', locale: 'en' }),
      () => uninstallPersistDaemon({ platform: 'linux', locale: 'en' }),
      () => ensurePersistDaemon({ platform: 'linux', locale: 'en' }),
    ]) {
      const err = captureFanError(run);
      expect(err.code).toBe('UNSUPPORTED_PLATFORM');
      expect(err.message).not.toMatch(CJK_RE);
    }

    const launchctlFailOpts = {
      platform: 'darwin' as const,
      helperBin: '/stub/fan-helper',
      geteuid: () => 0,
      exists: () => true,
      spawnSyncFn: (() => ({
        pid: 1,
        output: ['', '', 'Bootstrap failed: 5: Input/output error\n'],
        stdout: '',
        stderr: 'Bootstrap failed: 5: Input/output error\n',
        status: 5,
        signal: null,
      })) as never,
    };
    const lcEn = captureFanError(() =>
      installPersistDaemon({ ...launchctlFailOpts, locale: 'en' }),
    );
    expect(lcEn.code).toBe('DAEMON_FAILED');
    expect(lcEn.message).toContain('code 5');
    expect(lcEn.message).not.toMatch(CJK_RE);

    const lcZh = captureFanError(() =>
      installPersistDaemon({ ...launchctlFailOpts, locale: 'zh' }),
    );
    expect(lcZh.code).toBe('DAEMON_FAILED');
    expect(lcZh.message).toContain('错误码 5');

    // IPC: C 二进制返回带中文 message 与结构化 reason 时, locale="en" 原生输出英文零 CJK
    const ipcCjkSamples = [
      {
        ok: false,
        code: 'PERMISSION_DENIED',
        reason: 'ipc_untrusted',
        message: '拒绝非 root 或全局可写的 IPC 套接字: /tmp/rogue.sock',
        path: '/tmp/rogue.sock',
        detail: 'untrusted socket ownership/mode',
      },
      {
        ok: false,
        code: 'DAEMON_FAILED',
        reason: 'ipc_unavailable',
        message: 'IPC 套接字不存在: /tmp/missing.sock',
        path: '/tmp/missing.sock',
      },
      {
        ok: false,
        code: 'STATE_CORRUPT',
        reason: 'state_corrupt',
        message: '持久化状态文件损坏 (非合法 JSON): /stub/state.json',
        path: '/stub/state.json',
      },
    ];
    for (const payload of ipcCjkSamples) {
      const ipc = createMacOsDaemonIpc({
        platform: 'darwin',
        socketPath: '/stub/fan.sock',
        helperBin: '/stub/fan-helper',
        exists: () => true,
        locale: 'en',
        spawnSyncFn: (() => ({
          pid: 1,
          output: ['', JSON.stringify(payload), ''],
          stdout: JSON.stringify(payload),
          stderr: '',
          status: 0,
          signal: null,
        })) as never,
      });
      const err = captureFanError(() =>
        ipc.mutate({
          requests: [{ kind: 'auto', fanIndex: 0 }],
          persist: false,
        }),
      );
      expect(err.code).toBe(payload.code as FanError['code']);
      expect(err.details?.reason).toBe(payload.reason as never);
      expect(err.message).not.toMatch(CJK_RE);
    }
  });
});

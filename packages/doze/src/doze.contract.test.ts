import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { upsertDozeTarget } from './config-write.ts';
import { dozeTarget } from './doze.ts';
import { isDozeError } from './errors.ts';
import type { DozeDeps, DozeProgressEvent } from './types.ts';

function makeClock(start = 1_000): {
  now: () => number;
  sleep: (ms: number) => Promise<void>;
} {
  let t = start;
  return {
    now: () => t,
    sleep: async (ms: number) => {
      t += ms;
    },
  };
}

describe('@iyowei/doze 远程休眠主流程契约', () => {
  test('免配置直连 SSH 别名: 预检在线 -> 自动识别 Windows -> 下发休眠 -> 确认下线', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-contract-'));
    try {
      const cfgPath = join(tmp, 'nonexistent.json');
      const events: DozeProgressEvent[] = [];
      let tcpCount = 0;
      const deps: DozeDeps = {
        clock: makeClock(),
        network: {
          probeTcp: async () => {
            tcpCount += 1;
            // 第 1 次预检在线, 第 2 次等待仍在线, 第 3 次已下线
            return { reachable: tcpCount <= 2, latencyMs: 5 };
          },
        },
        ssh: {
          resolveEndpoint: async () => ({ hostname: '192.168.1.50', port: 22 }),
          detectOs: async () => 'windows',
          dispatchSleep: async ({ os, mode, delayMs }) => {
            expect(os).toBe('windows');
            expect(mode).toBe('sleep');
            expect(delayMs).toBe(1_500);
            return { remoteCommand: 'PowrProf.dll::SetSuspendState' };
          },
        },
      };

      const report = await dozeTarget(
        {
          target: 'win',
          configPath: cfgPath,
          onProgress: (e) => events.push(e),
        },
        deps,
      );

      expect(report.status).toBe('asleep');
      expect(report.dispatched).toBe(true);
      expect(report.os).toBe('windows');
      expect(report.host).toBe('192.168.1.50');
      expect(events.map((e) => e.phase)).toEqual([
        'precheck',
        'detect-os',
        'dispatch',
        'waiting',
      ]);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('主机已离线时短路返回 already-offline; 传入 --force 强制尝试 SSH', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-offline-'));
    try {
      let dispatched = false;
      const deps: DozeDeps = {
        clock: makeClock(),
        network: {
          probeTcp: async () => ({ reachable: false, latencyMs: 10 }),
        },
        ssh: {
          resolveEndpoint: async () => ({ hostname: '192.168.1.50', port: 22 }),
          detectOs: async () => 'windows',
          dispatchSleep: async () => {
            dispatched = true;
            return {};
          },
        },
      };

      const r1 = await dozeTarget(
        { target: 'win', configPath: join(tmp, 'none.json') },
        deps,
      );
      expect(r1.status).toBe('already-offline');
      expect(r1.dispatched).toBe(false);
      expect(dispatched).toBe(false);

      const r2 = await dozeTarget(
        {
          target: 'win',
          configPath: join(tmp, 'none.json'),
          force: true,
          wait: false,
        },
        deps,
      );
      expect(r2.status).toBe('dispatched');
      expect(dispatched).toBe(true);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('--dry-run 绝不探测网络或执行远程命令', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-dry-'));
    try {
      let networkCalled = false;
      const report = await dozeTarget(
        {
          target: 'win',
          os: 'windows',
          hibernate: true,
          delayMs: 3_000,
          dryRun: true,
          configPath: join(tmp, 'none.json'),
        },
        {
          clock: makeClock(),
          network: {
            probeTcp: async () => {
              networkCalled = true;
              return { reachable: true, latencyMs: 1 };
            },
          },
          ssh: {
            resolveEndpoint: async () => ({ hostname: '10.0.0.5', port: 22 }),
            detectOs: async () => {
              networkCalled = true;
              return 'windows';
            },
            dispatchSleep: async () => {
              networkCalled = true;
              return {};
            },
          },
        },
      );
      expect(networkCalled).toBe(false);
      expect(report.status).toBe('dry-run');
      expect(report.dispatched).toBe(false);
      expect(report.plannedCommand).toContain('hibernate=true');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

describe('@iyowei/doze 配置、ProxyJump、超时与取消契约', () => {
  test('读取可选 config.json 默认目标与覆盖参数', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-cfg-target-'));
    try {
      const cfgPath = join(tmp, 'config.json');
      upsertDozeTarget(
        cfgPath,
        'desk',
        { ssh: 'me@192.168.1.99', os: 'linux', hibernate: true, delayMs: 0 },
        { setDefault: true },
      );

      let received: { ssh: string; os: string; mode: string } | undefined;
      const report = await dozeTarget(
        { configPath: cfgPath, wait: false },
        {
          clock: makeClock(),
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 2 }),
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '192.168.1.99',
              port: 22,
            }),
            dispatchSleep: async ({ ssh, os, mode }) => {
              received = { ssh, os, mode };
              return { remoteCommand: 'systemctl hibernate' };
            },
          },
        },
      );
      expect(report.status).toBe('dispatched');
      expect(report.target).toBe('desk');
      expect(received).toEqual({
        ssh: 'me@192.168.1.99',
        os: 'linux',
        mode: 'hibernate',
      });
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('ProxyJump 场景自动跳过直连 TCP 并切换 SSH 下线确认', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-jump-'));
    try {
      let tcpCalled = false;
      let sshProbes = 0;
      const report = await dozeTarget(
        {
          target: 'win-lan',
          os: 'windows',
          configPath: join(tmp, 'none.json'),
        },
        {
          clock: makeClock(),
          network: {
            probeTcp: async () => {
              tcpCalled = true;
              return { reachable: false, latencyMs: 1 };
            },
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '192.168.50.10',
              port: 22,
              proxyJump: 'home-pi',
            }),
            dispatchSleep: async () => ({}),
            probeSshReachable: async () => {
              sshProbes += 1;
              return sshProbes < 2;
            },
          },
        },
      );
      expect(tcpCalled).toBe(false);
      expect(report.status).toBe('asleep');
      expect(report.probeMethod).toBe('ssh');
      expect(
        report.warnings.some((w) => w.code === 'PROXY_JUMP_SSH_PROBE'),
      ).toBe(true);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

describe('@iyowei/doze 超时、DNS 防误判与取消契约', () => {
  test('超时仍在线返回 timeout; 自动识别为 macOS 时 --hibernate 拒绝下发', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-timeout-'));
    try {
      const timeoutReport = await dozeTarget(
        {
          target: 'win',
          os: 'windows',
          waitTimeoutMs: 3_000,
          delayMs: 500,
          pollIntervalMs: 1_000,
          configPath: join(tmp, 'none.json'),
        },
        {
          clock: makeClock(),
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 4 }),
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '192.168.1.50',
              port: 22,
            }),
            dispatchSleep: async () => ({}),
          },
        },
      );
      expect(timeoutReport.status).toBe('timeout');

      let dispatchedMac = false;
      try {
        await dozeTarget(
          {
            target: 'mac',
            hibernate: true,
            locale: 'en',
            configPath: join(tmp, 'none.json'),
          },
          {
            clock: makeClock(),
            network: {
              probeTcp: async () => ({ reachable: true, latencyMs: 1 }),
            },
            ssh: {
              resolveEndpoint: async () => ({
                hostname: '192.168.1.20',
                port: 22,
              }),
              detectOs: async () => 'macos',
              dispatchSleep: async () => {
                dispatchedMac = true;
                return {};
              },
            },
          },
        );
        expect.unreachable();
      } catch (err) {
        expect(dispatchedMac).toBe(false);
        expect(isDozeError(err) && err.code === 'UNSUPPORTED_MODE').toBe(true);
      }
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('ENOTFOUND 拼错主机名不误判 already-offline, 非法超时与轮询间隔显式拒收', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-typo-'));
    try {
      let sshAttempted = false;
      try {
        await dozeTarget(
          {
            target: 'typo-host',
            os: 'windows',
            configPath: join(tmp, 'none.json'),
          },
          {
            clock: makeClock(),
            network: {
              probeTcp: async () => ({
                reachable: false,
                latencyMs: 2,
                reason: 'ENOTFOUND',
              }),
            },
            ssh: {
              resolveEndpoint: async () => ({
                hostname: 'typo-host',
                port: 22,
              }),
              dispatchSleep: async () => {
                sshAttempted = true;
                throw new Error('Could not resolve hostname typo-host');
              },
            },
          },
        );
        expect.unreachable();
      } catch {
        expect(sshAttempted).toBe(true);
      }

      await expect(
        dozeTarget({
          target: 'win',
          pollIntervalMs: 0,
          configPath: join(tmp, 'none.json'),
        }),
      ).rejects.toThrow();
      await expect(
        dozeTarget({
          target: 'win',
          sshTimeoutMs: Number.NaN,
          configPath: join(tmp, 'none.json'),
        }),
      ).rejects.toThrow();
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('AbortSignal 中断立即抛 CANCELLED', async () => {
    const ac = new AbortController();
    ac.abort();
    try {
      await dozeTarget({ target: 'win', signal: ac.signal, locale: 'en' });
      expect.unreachable();
    } catch (err) {
      expect(isDozeError(err) && err.code === 'CANCELLED').toBe(true);
    }
  });
});

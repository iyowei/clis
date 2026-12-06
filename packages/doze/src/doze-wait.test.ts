import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { dozeTarget } from './doze.ts';

describe('@iyowei/doze 下线轮询尾轮截断防误判契约', () => {
  test('TCP 尾轮预算被截断 (< 1500ms) 且探针超时时返回 timeout 而非 asleep', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-wait-tcp-'));
    try {
      let tcpStep = 0;
      let t = 0;
      const report = await dozeTarget(
        {
          target: 'win',
          os: 'windows',
          waitTimeoutMs: 2_300,
          delayMs: 500,
          pollIntervalMs: 1_000,
          configPath: join(tmp, 'none.json'),
        },
        {
          clock: {
            now: () => t,
            sleep: async (ms) => {
              t += ms;
            },
          },
          network: {
            probeTcp: async (_h, _p, timeoutMs) => {
              tcpStep += 1;
              if (tcpStep === 1) return { reachable: true, latencyMs: 4 };
              if (timeoutMs < 1_500) {
                return {
                  reachable: false,
                  latencyMs: timeoutMs,
                  reason: 'timeout',
                };
              }
              return { reachable: true, latencyMs: 10 };
            },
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
      expect(report.status).toBe('timeout');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('ProxyJump SSH 尾轮剩余预算不足 2000ms 或截断探针耗尽预算时均返回 timeout', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-wait-ssh-'));
    try {
      let sshTime = 0;
      let sshProbeCalls = 0;
      const shortRemaining = await dozeTarget(
        {
          target: 'win-jump',
          os: 'windows',
          waitTimeoutMs: 3_500,
          delayMs: 500,
          pollIntervalMs: 1_500,
          configPath: join(tmp, 'none.json'),
        },
        {
          clock: {
            now: () => sshTime,
            sleep: async (ms) => {
              sshTime += ms;
            },
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '10.0.0.8',
              port: 22,
              proxyJump: 'bastion',
            }),
            dispatchSleep: async () => ({}),
            probeSshReachable: async () => {
              sshProbeCalls += 1;
              return true;
            },
          },
        },
      );
      expect(shortRemaining.status).toBe('timeout');
      expect(sshProbeCalls).toBe(1);

      let slowTime = 0;
      const slowBudgetExhausted = await dozeTarget(
        {
          target: 'win-jump',
          os: 'windows',
          waitTimeoutMs: 4_000,
          sshTimeoutMs: 10_000,
          delayMs: 500,
          pollIntervalMs: 1_000,
          configPath: join(tmp, 'none.json'),
        },
        {
          clock: {
            now: () => slowTime,
            sleep: async (ms) => {
              slowTime += ms;
            },
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '10.0.0.8',
              port: 22,
              proxyJump: 'bastion',
            }),
            dispatchSleep: async () => ({}),
            probeSshReachable: async ({ timeoutMs }) => {
              slowTime += timeoutMs;
              return false;
            },
          },
        },
      );
      expect(slowBudgetExhausted.status).toBe('timeout');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

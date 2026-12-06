import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { diagnoseDoze } from './doctor.ts';
import { isDozeError } from './errors.ts';

describe('@iyowei/doze 只读诊断 (diagnoseDoze)', () => {
  test('免配置直连目标诊断: 返回 OS / 休眠能力 / 活跃唤醒锁且绝不触发休眠', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-doc-'));
    try {
      let dispatched = false;
      const report = await diagnoseDoze(
        {
          target: 'win',
          configPath: join(tmp, 'missing.json'),
          locale: 'zh',
        },
        {
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 7 }),
          },
          ssh: {
            findSshBinary: () => '/usr/bin/ssh',
            resolveEndpoint: async () => ({
              hostname: '192.168.1.50',
              port: 22,
            }),
            dispatchSleep: async () => {
              dispatched = true;
              return {};
            },
            inspectHost: async () => ({
              reachable: true,
              inspect: {
                os: 'windows',
                canSleep: true,
                hibernateAllowed: true,
                suspendAllowed: true,
                sleepCommand: 'PowrProf.dll::SetSuspendState',
                blockers: [
                  {
                    category: 'SYSTEM/PROCESS',
                    process: 'obs64.exe',
                    reason: 'Recording active',
                  },
                ],
              },
            }),
          },
        },
      );

      expect(dispatched).toBe(false);
      expect(report.configExists).toBe(false);
      expect(report.targetFromConfig).toBe(false);
      expect(report.sshBinAvailable).toBe(true);
      expect(report.tcpReachable).toBe(true);
      expect(report.sshReachable).toBe(true);
      expect(report.remoteOs).toBe('windows');
      expect(report.canSleep).toBe(true);
      expect(report.blockers).toHaveLength(1);
      expect(report.blockers[0]?.process).toBe('obs64.exe');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('本机缺少 ssh 可执行文件时如实报告不可用', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-nossh-'));
    try {
      const report = await diagnoseDoze(
        { target: 'win', configPath: join(tmp, 'none.json'), locale: 'en' },
        {
          ssh: { findSshBinary: () => null },
        },
      );
      expect(report.sshBinAvailable).toBe(false);
      expect(report.sshReachable).toBe(false);
      expect(report.error).toContain('ssh');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('AbortSignal 已中止或 sshTimeoutMs 非法时立即抛结构化错误', async () => {
    const ac = new AbortController();
    ac.abort();
    try {
      await diagnoseDoze({ target: 'win', signal: ac.signal });
      expect.unreachable();
    } catch (err) {
      expect(isDozeError(err) && err.code === 'CANCELLED').toBe(true);
    }

    for (const bad of [Number.NaN, 500, -100]) {
      try {
        await diagnoseDoze({ target: 'win', sshTimeoutMs: bad, locale: 'en' });
        expect.unreachable();
      } catch (err) {
        expect(isDozeError(err) && err.code === 'INVALID_DELAY').toBe(true);
      }
    }
  });
});

import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { type DozeDeps, DozeError } from '@iyowei/doze';

import { runDozeCli } from './cli.ts';

function captureRun(
  argv: readonly string[],
  deps?: DozeDeps,
): Promise<{ code: number; stdout: string; stderr: string }> {
  const out: string[] = [];
  const err: string[] = [];
  return runDozeCli(argv, {
    deps,
    out: (l) => out.push(l),
    err: (l) => err.push(l),
    stderrWrite: (c) => err.push(c),
    isInteractive: () => false,
    colorChannels: () => ({ stdout: false, stderr: false }),
    version: '0.1.0',
  }).then((code) => ({
    code,
    stdout: out.join('\n'),
    stderr: err.join('\n'),
  }));
}

describe('@iyowei/doze-cli 调度主干与退出码契约', () => {
  test('-V / -h / --json 元命令契约', async () => {
    const v = await captureRun(['-V', '--json']);
    expect(v.code).toBe(0);
    expect(JSON.parse(v.stdout)).toEqual({ ok: true, version: '0.1.0' });

    const h = await captureRun(['--help', '--lang', 'en', '--json']);
    expect(h.code).toBe(0);
    const parsed = JSON.parse(h.stdout) as { ok: boolean; help: string };
    expect(parsed.ok).toBe(true);
    expect(/[\u4e00-\u9fff]/.test(parsed.help)).toBe(false);
  });

  test('免配置直连 win 休眠与超时/取消/权限错误退出码', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-cli-'));
    try {
      const cfgPath = join(tmp, 'missing.json');
      let probes = 0;
      const okRes = await captureRun(
        ['win', '--config', cfgPath, '--json', '--lang', 'en'],
        {
          clock: { now: () => 1_000, sleep: async () => {} },
          network: {
            probeTcp: async () => {
              probes += 1;
              return { reachable: probes === 1, latencyMs: 3 };
            },
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '192.168.1.50',
              port: 22,
            }),
            detectOs: async () => 'windows',
            dispatchSleep: async () => ({
              remoteCommand: 'PowrProf.dll::SetSuspendState',
            }),
          },
        },
      );
      expect(okRes.code).toBe(0);
      expect((JSON.parse(okRes.stdout) as { status: string }).status).toBe(
        'asleep',
      );

      let now = 0;
      const timeoutRes = await captureRun(
        [
          'win',
          '--config',
          cfgPath,
          '--os',
          'windows',
          '--timeout',
          '2',
          '--json',
        ],
        {
          clock: {
            now: () => now,
            sleep: async (ms) => {
              now += ms;
            },
          },
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 2 }),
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
      expect(timeoutRes.code).toBe(1);
      expect(timeoutRes.stderr).toBe('');
      expect((JSON.parse(timeoutRes.stdout) as { status: string }).status).toBe(
        'timeout',
      );

      const permRes = await captureRun(
        [
          'win',
          '--config',
          cfgPath,
          '--os',
          'windows',
          '--json',
          '--lang',
          'en',
        ],
        {
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 2 }),
          },
          ssh: {
            resolveEndpoint: async () => ({
              hostname: '192.168.1.50',
              port: 22,
            }),
            dispatchSleep: async () => {
              throw new DozeError(
                'PERMISSION_DENIED',
                'SeShutdownPrivilege denied',
              );
            },
          },
        },
      );
      expect(permRes.code).toBe(1);
      expect(
        (JSON.parse(permRes.stderr) as { error: { code: string } }).error.code,
      ).toBe('PERMISSION_DENIED');

      // 动态进度行在非 CANCELLED 异常退出前须先清行, 避免错误提示拼接在旋转行尾
      const rawStderrChunks: string[] = [];
      const errLines: string[] = [];
      const spinnerErrCode = await runDozeCli(
        ['win', '--config', cfgPath, '--os', 'windows', '--lang', 'en'],
        {
          colorChannels: () => ({ stdout: false, stderr: true }),
          out: () => {},
          err: (line) => errLines.push(line),
          stderrWrite: (chunk) => rawStderrChunks.push(chunk),
          deps: {
            network: {
              probeTcp: async () => ({ reachable: true, latencyMs: 2 }),
            },
            ssh: {
              resolveEndpoint: async () => ({
                hostname: '192.168.1.50',
                port: 22,
              }),
              dispatchSleep: async () => {
                throw new DozeError(
                  'PERMISSION_DENIED',
                  'SeShutdownPrivilege denied',
                );
              },
            },
          },
        },
      );
      expect(spinnerErrCode).toBe(1);
      expect(rawStderrChunks.at(-1)).toBe('\r\u001B[2K');
      expect(errLines.join('\n')).toContain('SeShutdownPrivilege denied');

      const cancelRes = await captureRun(
        [
          'win',
          '--config',
          cfgPath,
          '--os',
          'windows',
          '--json',
          '--lang',
          'en',
        ],
        {
          ssh: {
            resolveEndpoint: async () => {
              throw new DozeError('CANCELLED', 'Operation cancelled');
            },
          },
        },
      );
      expect(cancelRes.code).toBe(130);
      expect(
        (JSON.parse(cancelRes.stderr) as { error: { code: string } }).error
          .code,
      ).toBe('CANCELLED');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

describe('@iyowei/doze-cli 只读与配置子命令契约', () => {
  test('doctor 与 list 子命令在无配置文件时均平滑返回 0', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-cli-ro-'));
    try {
      const cfgPath = join(tmp, 'none.json');
      const listRes = await captureRun(['list', '--config', cfgPath, '--json']);
      expect(listRes.code).toBe(0);
      expect(JSON.parse(listRes.stdout)).toEqual({
        configPath: cfgPath,
        defaultTarget: null,
        targets: {},
      });

      const docRes = await captureRun(
        ['doctor', 'win', '--config', cfgPath, '--json'],
        {
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 4 }),
          },
          ssh: {
            findSshBinary: () => '/usr/bin/ssh',
            resolveEndpoint: async () => ({
              hostname: '192.168.1.50',
              port: 22,
            }),
            inspectHost: async () => ({
              reachable: true,
              inspect: {
                os: 'windows',
                canSleep: true,
                hibernateAllowed: true,
                blockers: [],
              },
            }),
          },
        },
      );
      expect(docRes.code).toBe(0);
      const docPayload = JSON.parse(docRes.stdout) as {
        remoteOs: string;
        canSleep: boolean;
      };
      expect(docPayload.remoteOs).toBe('windows');
      expect(docPayload.canSleep).toBe(true);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

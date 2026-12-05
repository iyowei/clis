/**
 * `@iyowei/fan-cli` 本地守护 IPC 路由与 fail-closed 双语错误回归测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  type FanDaemonIpc,
  FanError,
  type FanInfo,
  type FanPersistedState,
  type FanStateStore,
  type FanTransport,
  type PersistDaemonStatus,
} from '@iyowei/fan';

import { type PersistDaemonOps, runCli } from './cli.ts';
import { resolveInstalledFanBin } from './update-daemon-sync.ts';

function makeFans(mode: 'auto' | 'manual', targetRpm: number): FanInfo[] {
  return [
    {
      index: 0,
      actualRpm: targetRpm,
      targetRpm,
      minRpm: 1350,
      maxRpm: 6250,
      mode,
      percent: mode === 'auto' ? 0 : 100,
    },
  ];
}

function makeStubPersistOps(): PersistDaemonOps {
  const status: PersistDaemonStatus = {
    installed: true,
    running: true,
    label: 'com.iyowei.fan',
    plistPath: '/stub/com.iyowei.fan.plist',
    daemonScriptPath: '/stub/fan-helper',
    statePath: '/stub/state.json',
    socketPath: '/stub/fan.sock',
    ipcReady: true,
    logPath: '/stub/fan.log',
    state: null,
  };
  return {
    getStatus: () => status,
    install: () => status,
    uninstall: () => ({ ...status, installed: false, running: false }),
    ensure: () => ({ status, action: 'unchanged' }),
  };
}

describe('fan-cli 本地守护 IPC 路由与 fail-closed 错误面', () => {
  test('daemonIpc 就绪时 max / auto / set --once 全部经 IPC 完成且零直连 sudo 写入', async () => {
    let curFans = makeFans('auto', 0);
    let saved: FanPersistedState | null = null;
    const ipcCalls: Array<{ persist: boolean; kinds: string[] }> = [];

    const transport: FanTransport = {
      readFans: () => curFans.map((f) => ({ ...f })),
      applyWrites() {
        throw new Error('Must not call direct sudo transport when IPC ready');
      },
      isMacsFanControlRunning: () => false,
    };
    const stateStore: FanStateStore = {
      path: '/stub/state.json',
      read: () => saved,
      write() {
        throw new Error('Must not call direct sudo stateStore when IPC ready');
      },
    };
    const daemonIpc: FanDaemonIpc = {
      socketPath: '/stub/fan.sock',
      ping: () => true,
      waitReady: () => true,
      mutate(input) {
        ipcCalls.push({
          persist: input.persist,
          kinds: input.requests.map((r) => r.kind),
        });
        const first = input.requests[0]!;
        curFans =
          first.kind === 'auto'
            ? makeFans('auto', 0)
            : makeFans('manual', first.targetRpm);
        if (input.persist && input.updates !== undefined) {
          saved = {
            version: 1,
            updatedAt: '2026-12-01T00:00:00Z',
            fans: { ...saved?.fans, ...input.updates },
          };
        }
        return {
          fans: curFans,
          hotspotTempC: 55.2,
          persisted: input.persist ? saved : undefined,
          didPersist: input.persist,
        };
      },
    };

    const run = async (argv: string[]) => {
      const out: string[] = [];
      const err: string[] = [];
      const code = await runCli(argv, {
        transport,
        stateStore,
        daemonIpc,
        persistOps: makeStubPersistOps(),
        platform: 'darwin',
        locale: 'en',
        stdoutColor: false,
        stderrColor: false,
        liveSettle: false,
        out: (line) => out.push(line),
        err: (line) => err.push(line),
      });
      return { code, out: out.join('\n'), err: err.join('\n') };
    };

    const maxRes = await run(['max', '--json']);
    expect(maxRes.code).toBe(0);
    expect(JSON.parse(maxRes.out).didPersist).toBe(true);

    const autoRes = await run(['auto', '--json']);
    expect(autoRes.code).toBe(0);
    expect(JSON.parse(autoRes.out).fans[0].mode).toBe('auto');

    const onceRes = await run(['set', '4000', '--once', '--json']);
    expect(onceRes.code).toBe(0);
    expect(JSON.parse(onceRes.out).didPersist).toBe(false);

    expect(ipcCalls).toEqual([
      { persist: true, kinds: ['manual'] },
      { persist: true, kinds: ['auto'] },
      { persist: false, kinds: ['manual'] },
    ]);
  });

  test('IPC 安全校验失败 (ipc_untrusted / ipc_unauthorized) 时 fail-closed 退 1 并输出双语结构化错误', async () => {
    const transport: FanTransport = {
      readFans: () => makeFans('auto', 0),
      applyWrites() {
        throw new Error('Must not fall back to sudo on ipc_untrusted');
      },
      isMacsFanControlRunning: () => false,
    };
    const badIpc: FanDaemonIpc = {
      socketPath: '/tmp/rogue.sock',
      ping: () => false,
      waitReady: () => false,
      mutate() {
        throw new FanError(
          'PERMISSION_DENIED',
          '拒绝非 root 套接字: /tmp/rogue.sock',
          {
            details: {
              reason: 'ipc_untrusted',
              path: '/tmp/rogue.sock',
              detail: 'untrusted socket ownership/mode',
            },
          },
        );
      },
    };

    const errEn: string[] = [];
    const codeEn = await runCli(['auto', '--once', '--json'], {
      transport,
      daemonIpc: badIpc,
      persistOps: makeStubPersistOps(),
      platform: 'darwin',
      locale: 'en',
      stdoutColor: false,
      stderrColor: false,
      out: () => {},
      err: (line) => errEn.push(line),
    });
    expect(codeEn).toBe(1);
    const parsedEn = JSON.parse(errEn.join('\n')) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(parsedEn.ok).toBe(false);
    expect(parsedEn.error.code).toBe('PERMISSION_DENIED');
    expect(parsedEn.error.message).toContain('Refused untrusted daemon IPC');
    expect(parsedEn.error.message).toContain('/tmp/rogue.sock');
  });
});

describe('fan persist sync 与 fan update 升级后守护自动同步', () => {
  test('persist sync --json 返回 action, update 在已装守护且变更时自动同步、未变更静默、未装或 --check 不触碰、失败非致命', async () => {
    const syncOut: string[] = [];
    const syncCode = await runCli(['persist', 'sync', '--json'], {
      persistOps: makeStubPersistOps(),
      platform: 'darwin',
      locale: 'zh',
      stdoutColor: false,
      stderrColor: false,
      out: (l) => syncOut.push(l),
      err: () => {},
    });
    expect(syncCode).toBe(0);
    expect(JSON.parse(syncOut.join('\n')).action).toBe('unchanged');

    // 1. 已安装守护且原生助手或 plist 有变更 -> 自动同步并输出确认
    let ensureCalls = 0;
    const updOut: string[] = [];
    const stubStatus = makeStubPersistOps().getStatus();
    const updCode = await runCli(['update'], {
      platform: 'darwin',
      locale: 'zh',
      stdoutColor: false,
      stderrColor: false,
      out: (l) => updOut.push(l),
      err: () => {},
      runSelfUpdateFn: async () => 0,
      persistOps: {
        ...makeStubPersistOps(),
        ensure: () => {
          ensureCalls += 1;
          return { action: 'updated', status: stubStatus };
        },
      },
    });
    expect(updCode).toBe(0);
    expect(ensureCalls).toBe(1);
    expect(updOut.join('\n')).toContain('已自动同步后台守护进程');

    // 2. 已安装守护但无变更 -> 零噪声静默
    const quietOut: string[] = [];
    const quietCode = await runCli(['update'], {
      platform: 'darwin',
      locale: 'zh',
      stdoutColor: false,
      stderrColor: false,
      out: (l) => quietOut.push(l),
      err: () => {},
      runSelfUpdateFn: async () => 0,
      persistOps: makeStubPersistOps(),
    });
    expect(quietCode).toBe(0);
    expect(quietOut).toEqual([]);

    // 3. --check 或未安装守护 -> 完全不触碰同步
    let untouched = 0;
    await runCli(['update', '--check'], {
      platform: 'darwin',
      locale: 'zh',
      stdoutColor: false,
      stderrColor: false,
      out: () => {},
      err: () => {},
      runSelfUpdateFn: async () => 0,
      persistOps: {
        ...makeStubPersistOps(),
        ensure: () => {
          untouched += 1;
          return { action: 'updated', status: stubStatus };
        },
      },
    });
    await runCli(['update'], {
      platform: 'darwin',
      locale: 'zh',
      stdoutColor: false,
      stderrColor: false,
      out: () => {},
      err: () => {},
      runSelfUpdateFn: async () => 0,
      persistOps: {
        ...makeStubPersistOps(),
        getStatus: () => ({ ...stubStatus, installed: false, running: false }),
        ensure: () => {
          untouched += 1;
          return { action: 'installed', status: stubStatus };
        },
      },
    });
    expect(untouched).toBe(0);

    // 4. 守护同步失败 (如取消 sudo) -> 非致命, 仍返回退出码 0 并给温和提示
    const failOut: string[] = [];
    const failCode = await runCli(['update'], {
      platform: 'darwin',
      locale: 'zh',
      stdoutColor: false,
      stderrColor: false,
      out: (l) => failOut.push(l),
      err: () => {},
      runSelfUpdateFn: async () => 0,
      persistOps: {
        ...makeStubPersistOps(),
        ensure: () => {
          throw new Error('sudo cancelled');
        },
      },
    });
    expect(failCode).toBe(0);
    expect(failOut.join('\n')).toContain('暂未完成同步');
  });

  test('resolveInstalledFanBin 在未入 PATH 时优先解析 entryHint 或 sibling bin/fan', () => {
    const dir = mkdtempSync(join(tmpdir(), 'fan-entry-hint-'));
    try {
      const binDir = join(dir, 'custom-bin');
      mkdirSync(binDir, { recursive: true });
      const directFan = join(binDir, 'fan');
      const mjsFan = join(binDir, 'fan.mjs');
      writeFileSync(directFan, '#!/bin/sh\n');
      if (process.platform !== 'win32') chmodSync(directFan, 0o755);
      writeFileSync(mjsFan, '#!/usr/bin/env node\n');
      expect(resolveInstalledFanBin({ PATH: '' }, directFan)).toBe(directFan);
      expect(resolveInstalledFanBin({ PATH: '' }, mjsFan)).toBe(directFan);
      expect(
        resolveInstalledFanBin(
          { PATH: '' },
          join(dir, 'node_modules', '.bin', 'fan'),
        ),
      ).toBeNull();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('fan uninstall 守护钩子联动', () => {
  test('默认彻底清理传 purgeState=true, --keep-config 保留状态, --keep-daemon 零触碰守护', async () => {
    const calls: Array<{ purgeState?: boolean }> = [];
    const runHook = async (
      argv: string[],
      keepDaemon: boolean,
      keepConfig: boolean,
    ) => {
      let inspectedCount = 0;
      const code = await runCli(argv, {
        platform: 'darwin',
        locale: 'zh',
        stdoutColor: false,
        stderrColor: false,
        out: () => {},
        err: () => {},
        persistOps: {
          ...makeStubPersistOps(),
          uninstall: (purgeState) => {
            calls.push({ purgeState });
            return {
              ...makeStubPersistOps().getStatus(),
              installed: false,
              running: false,
            };
          },
        },
        runSelfUninstallFn: async (opts) => {
          expect(opts.hooks?.keepFlags?.map((f) => f.flag)).toEqual([
            '--keep-daemon',
          ]);
          const keptFlags = new Set(keepDaemon ? ['daemon'] : []);
          const items =
            (await opts.hooks?.inspect?.({
              keptFlags,
              keepConfig,
              locale: 'zh',
            })) ?? [];
          inspectedCount = items.length;
          if (items[0] !== undefined) {
            expect(items[0].paths).toContain('/stub/fan.sock');
            if (keepConfig) {
              expect(items[0].paths).not.toContain('/stub/state.json');
              expect(items[0].paths).not.toContain('/stub/fan.log');
            } else {
              expect(items[0].paths).toContain('/stub/state.json');
              expect(items[0].paths).toContain('/stub/fan.log');
            }
          }
          await opts.hooks?.cleanup?.({
            keptFlags,
            keepConfig,
            json: true,
            locale: 'zh',
          });
          return 0;
        },
      });
      return { code, inspectedCount };
    };

    const r1 = await runHook(['uninstall', '--yes'], false, false);
    expect(r1).toEqual({ code: 0, inspectedCount: 1 });
    expect(calls.at(-1)).toEqual({ purgeState: true });

    const r2 = await runHook(
      ['uninstall', '--yes', '--keep-config'],
      false,
      true,
    );
    expect(r2).toEqual({ code: 0, inspectedCount: 1 });
    expect(calls.at(-1)).toEqual({ purgeState: false });

    const before = calls.length;
    const r3 = await runHook(
      ['uninstall', '--yes', '--keep-daemon'],
      true,
      false,
    );
    expect(r3).toEqual({ code: 0, inspectedCount: 0 });
    expect(calls.length).toBe(before);
  });
});

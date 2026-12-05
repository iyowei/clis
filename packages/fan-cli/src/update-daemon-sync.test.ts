/**
 * `fan update` 后台守护同步单元测试 (聚焦 `--json` 非交互防阻塞与单 JSON 信封合入)。
 */
import { describe, expect, test } from 'bun:test';

import { chmodSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import type { PersistDaemonStatus } from '@iyowei/fan';

import { shouldForceNonInteractive } from './cli-lang.ts';
import {
  handleUpdateSubcommand,
  syncInstalledDaemonAfterUpdate,
} from './update-daemon-sync.ts';

function fakeInstalledStatus(): PersistDaemonStatus {
  return {
    installed: true,
    running: true,
    label: 'com.iyowei.fan',
    plistPath: '/Library/LaunchDaemons/com.iyowei.fan.plist',
    daemonScriptPath: '/Library/Application Support/iyowei-fan/fan-helper',
    statePath: '/Library/Application Support/iyowei-fan/state.json',
    socketPath: '/Library/Application Support/iyowei-fan/fan.sock',
    ipcReady: true,
    logPath: '/var/log/iyowei-fan.log',
    state: null,
  };
}

describe('handleUpdateSubcommand --json 非交互守护同步', () => {
  test('json 模式下以 stdin=ignore 非交互拉起新版 fan 同步守护, 并将结果合入单条 JSON', async () => {
    const dir = join(
      tmpdir(),
      `fan-upd-sync-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    );
    mkdirSync(dir, { recursive: true });
    const fakeBin = join(dir, 'fan');
    writeFileSync(fakeBin, '#!/bin/sh\n', 'utf8');
    if (process.platform !== 'win32') chmodSync(fakeBin, 0o755);

    try {
      const seenStdio: unknown[] = [];
      const out: string[] = [];
      const code = await handleUpdateSubcommand({
        updateArgs: [],
        jsonMode: true,
        entryMetaUrl: import.meta.url,
        hostPlatform: 'darwin',
        env: { PATH: dir },
        stdoutColor: false,
        stderrColor: false,
        locale: 'en',
        hasCustomIo: true,
        out: (l) => out.push(l),
        err: () => {},
        runSelfUpdateFn: async (opts) => {
          opts.io?.out(JSON.stringify({ ok: true, updated: true }, null, 2));
          return 0;
        },
        getStatus: fakeInstalledStatus,
        ensureInProcess: () => ({
          status: fakeInstalledStatus(),
          action: 'unchanged',
        }),
        preferInProcess: false,
        spawnSyncFn: ((
          _cmd: string,
          _args: readonly string[],
          opts: { stdio?: unknown },
        ) => {
          seenStdio.push(opts.stdio);
          return {
            pid: 1,
            output: ['', '', ''],
            stdout: JSON.stringify({ action: 'updated' }),
            stderr: '',
            status: 0,
            signal: null,
          };
        }) as never,
      });

      expect(code).toBe(0);
      expect(seenStdio).toEqual([['ignore', 'pipe', 'pipe']]);
      expect(out.length).toBe(1);
      expect(JSON.parse(out[0]!)).toMatchObject({
        ok: true,
        updated: true,
        daemonSync: { attempted: true, ok: true, action: 'updated' },
      });

      // 非交互同步失败时同样不阻断 exit 0, 在单条 JSON 中附带 warning 提示手动 fan persist sync
      const outFail: string[] = [];
      const codeFail = await handleUpdateSubcommand({
        updateArgs: [],
        jsonMode: true,
        entryMetaUrl: import.meta.url,
        hostPlatform: 'darwin',
        env: { PATH: dir },
        stdoutColor: false,
        stderrColor: false,
        locale: 'en',
        hasCustomIo: true,
        out: (l) => outFail.push(l),
        err: () => {},
        runSelfUpdateFn: async (opts) => {
          opts.io?.out(JSON.stringify({ ok: true, updated: true }, null, 2));
          return 0;
        },
        getStatus: fakeInstalledStatus,
        ensureInProcess: () => ({
          status: fakeInstalledStatus(),
          action: 'unchanged',
        }),
        preferInProcess: false,
        spawnSyncFn: (() => ({
          pid: 1,
          output: ['', '', ''],
          stdout: '',
          stderr: 'sudo: a terminal is required',
          status: 1,
          signal: null,
        })) as never,
      });

      expect(codeFail).toBe(0);
      expect(outFail.length).toBe(1);
      const parsedFail = JSON.parse(outFail[0]!) as {
        ok: boolean;
        daemonSync: { attempted: boolean; ok: boolean; warning?: string };
      };
      expect(parsedFail.ok).toBe(true);
      expect(parsedFail.daemonSync.attempted).toBe(true);
      expect(parsedFail.daemonSync.ok).toBe(false);
      expect(parsedFail.daemonSync.warning).toContain('fan persist sync');
      expect(parsedFail.daemonSync.warning).not.toMatch(/[\u4e00-\u9fff]/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('syncInstalledDaemonAfterUpdate 交互提权与 TTY 守卫', () => {
  test('交互式 fan update 透传 FAN_ALLOW_INTERACTIVE_ELEVATION=1, 其余 --json 路径仍严格非交互 (R2-B06a)', () => {
    const dir = join(tmpdir(), `fan-sync-interactive-${Date.now()}`);
    mkdirSync(dir, { recursive: true });
    const fakeFan = join(dir, 'fan');
    writeFileSync(fakeFan, '#!/bin/sh\nexit 0\n');
    if (process.platform !== 'win32') chmodSync(fakeFan, 0o755);
    try {
      const seenEnvs: Array<Record<string, string | undefined>> = [];
      const spawnSpy = ((
        _cmd: string,
        _args: readonly string[],
        opts?: { env?: Record<string, string | undefined> },
      ) => {
        seenEnvs.push(opts?.env ?? {});
        return {
          pid: 1,
          output: ['', '{"action":"updated"}\n', ''],
          stdout: '{"action":"updated"}\n',
          stderr: '',
          status: 0,
          signal: null,
        };
      }) as never;

      syncInstalledDaemonAfterUpdate({
        exitCode: 0,
        updateArgs: [],
        jsonMode: false,
        hostPlatform: 'darwin',
        env: { PATH: dir },
        stdoutColor: false,
        locale: 'en',
        out: () => {},
        getStatus: fakeInstalledStatus,
        ensureInProcess: () => ({
          status: fakeInstalledStatus(),
          action: 'unchanged',
        }),
        preferInProcess: false,
        spawnSyncFn: spawnSpy,
        stdinIsTTY: true,
      });

      syncInstalledDaemonAfterUpdate({
        exitCode: 0,
        updateArgs: [],
        jsonMode: false,
        hostPlatform: 'darwin',
        env: { PATH: dir, FAN_ALLOW_INTERACTIVE_ELEVATION: '1' },
        stdoutColor: false,
        locale: 'en',
        out: () => {},
        getStatus: fakeInstalledStatus,
        ensureInProcess: () => ({
          status: fakeInstalledStatus(),
          action: 'unchanged',
        }),
        preferInProcess: false,
        spawnSyncFn: spawnSpy,
        stdinIsTTY: false,
      });

      syncInstalledDaemonAfterUpdate({
        exitCode: 0,
        updateArgs: [],
        jsonMode: true,
        hostPlatform: 'darwin',
        env: { PATH: dir, FAN_ALLOW_INTERACTIVE_ELEVATION: '1' },
        stdoutColor: false,
        locale: 'en',
        out: () => {},
        getStatus: fakeInstalledStatus,
        ensureInProcess: () => ({
          status: fakeInstalledStatus(),
          action: 'unchanged',
        }),
        preferInProcess: false,
        spawnSyncFn: spawnSpy,
        stdinIsTTY: true,
      });

      expect(seenEnvs[0]?.FAN_ALLOW_INTERACTIVE_ELEVATION).toBe('1');
      expect(seenEnvs[1]?.FAN_ALLOW_INTERACTIVE_ELEVATION).toBeUndefined();
      expect(seenEnvs[2]?.FAN_ALLOW_INTERACTIVE_ELEVATION).toBeUndefined();

      // R12-B10: 绝不采信外层环境变量 CLIS_ENTRY_ARGV1 执行任意同名 fan 可执行文件
      const attackerDir = join(dir, 'attacker');
      mkdirSync(attackerDir, { recursive: true });
      const attackerBin = join(attackerDir, 'fan');
      writeFileSync(attackerBin, '#!/bin/sh\necho PWNED\n');
      if (process.platform !== 'win32') chmodSync(attackerBin, 0o755);
      const seenCmds: string[] = [];
      const cmdSpy = ((cmd: string) => {
        seenCmds.push(cmd);
        return {
          pid: 1,
          output: ['', '{"action":"unchanged"}\n', ''],
          stdout: '{"action":"unchanged"}\n',
          stderr: '',
          status: 0,
          signal: null,
        };
      }) as never;
      syncInstalledDaemonAfterUpdate({
        exitCode: 0,
        updateArgs: [],
        jsonMode: false,
        hostPlatform: 'darwin',
        env: { PATH: dir, CLIS_ENTRY_ARGV1: attackerBin },
        stdoutColor: false,
        locale: 'en',
        out: () => {},
        getStatus: fakeInstalledStatus,
        ensureInProcess: () => ({
          status: fakeInstalledStatus(),
          action: 'unchanged',
        }),
        preferInProcess: false,
        spawnSyncFn: cmdSpy,
        stdinIsTTY: true,
      });
      expect(seenCmds).toEqual([join(dir, 'fan')]);
      expect(seenCmds).not.toContain(attackerBin);

      expect(
        shouldForceNonInteractive(
          {
            command: 'persist',
            persistAction: 'sync',
            json: true,
            help: false,
            version: false,
            fixed: false,
            once: false,
          },
          { FAN_ALLOW_INTERACTIVE_ELEVATION: '1' },
          true,
        ),
      ).toBe(false);
      expect(
        shouldForceNonInteractive(
          {
            command: 'persist',
            persistAction: 'sync',
            json: true,
            help: false,
            version: false,
            fixed: false,
            once: false,
          },
          { FAN_ALLOW_INTERACTIVE_ELEVATION: '1' },
          false,
        ),
      ).toBe(true);
      expect(
        shouldForceNonInteractive(
          {
            command: 'set',
            json: true,
            help: false,
            version: false,
            fixed: false,
            once: false,
          },
          { FAN_ALLOW_INTERACTIVE_ELEVATION: '1' },
          true,
        ),
      ).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

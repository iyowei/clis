/**
 * `@iyowei/fan` 第 17 轮状态落盘权限回退回归测试 (R17-B07):
 * - 非 root 遇不可遍历 root 0700 / 0000 父目录时, canWriteDirectly() 严禁在 finally 抛 EACCES 阻断 sudo fan-helper 提权链。
 */
import { describe, expect, test } from 'bun:test';

import type { spawnSync } from 'node:child_process';
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { canWriteDirectly } from './state-env.ts';
import { createMacOsFanStateStore } from './state.ts';

describe('R17-B07: canWriteDirectly 不可遍历目录不抛 EACCES 且正常回退 sudo 提权', () => {
  test('0o000 父目录模拟 root 0700 时 canWriteDirectly 返回 false 并触发 sudo fan-helper write-state', () => {
    if (process.platform === 'win32') return;
    if (typeof process.geteuid === 'function' && process.geteuid() === 0) {
      return;
    }
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'fan-r17-eacces-')));
    const lockedDir = join(base, 'root-0700-sim');
    const helperBin = join(base, 'fan-helper');
    mkdirSync(lockedDir, { recursive: true });
    writeFileSync(helperBin, '#!/bin/sh\nexit 0\n', 'utf8');
    chmodSync(lockedDir, 0o000);
    try {
      const targetState = join(lockedDir, 'state.json');
      expect(
        canWriteDirectly(
          targetState,
          () => 501,
          () => true,
        ),
      ).toBe(false);

      let sudoSpawned = false;
      const store = createMacOsFanStateStore({
        statePath: targetState,
        platform: 'darwin',
        helperBin,
        geteuid: () => 501,
        exists: (p) =>
          p === lockedDir || p === helperBin || p === '/usr/bin/sudo',
        spawnSyncFn: ((cmd: string, args?: readonly string[]) => {
          sudoSpawned =
            cmd === '/usr/bin/sudo' &&
            Array.isArray(args) &&
            args.includes('write-state');
          return {
            pid: 0,
            output: [null, '', ''],
            status: 0,
            signal: null,
            stdout: '',
            stderr: '',
          };
        }) as typeof spawnSync,
      });
      store.write({
        version: 1,
        updatedAt: '2026-12-05T00:00:00.000Z',
        fans: { '0': { mode: 'auto' } },
      });
      expect(sudoSpawned).toBe(true);
    } finally {
      chmodSync(lockedDir, 0o700);
      rmSync(base, { recursive: true, force: true });
    }
  });
});

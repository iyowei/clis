/**
 * `@iyowei/fan` 第 14 轮持久化状态路径回归测试 (R14-B06 / NB-4a):
 * - `sudo` 回退向原生助手传入折叠后的 `targetPath` (而非含 `nonexistent/..` 的原始路径);
 * - 普通文件充当祖先目录时抛结构化 `FanError('STATE_CORRUPT')` 而非裸 `ENOTDIR`。
 */
import { describe, expect, test } from 'bun:test';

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

import { isFanError } from './errors.ts';
import { createMacOsFanStateStore, readPersistedState } from './state.ts';

describe('R14-B06 / NB-4a: sudo 折叠路径传递与非目录祖先结构化报错', () => {
  test('sudo 回退传入折叠后的 targetPath 且普通文件作祖先段抛 STATE_CORRUPT', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'fan-r14-state-')));
    try {
      const roDir = join(base, 'ro');
      const wDir = join(base, 'w');
      mkdirSync(roDir, { recursive: true });
      mkdirSync(wDir, { recursive: true });

      const sudoArgsSeen: string[][] = [];
      chmodSync(roDir, 0o555);
      try {
        const sudoStore = createMacOsFanStateStore({
          statePath: `${roDir}/nonexistent/../state.json`,
          platform: 'darwin',
          geteuid: () => 501,
          exists: () => true,
          locale: 'en',
          spawnSyncFn: ((_cmd: string, args?: readonly string[]) => {
            sudoArgsSeen.push([...(args ?? [])]);
            return {
              pid: 1,
              output: ['', '', ''],
              stdout: '',
              stderr: '',
              status: 0,
              signal: null,
            };
          }) as NonNullable<
            Parameters<typeof createMacOsFanStateStore>[0]
          >['spawnSyncFn'],
        });
        sudoStore.write({
          version: 1,
          updatedAt: '2026-12-05T00:00:00Z',
          fans: { '0': { mode: 'auto' } },
        });
      } finally {
        chmodSync(roDir, 0o755);
      }
      expect(sudoArgsSeen).toHaveLength(1);
      expect(sudoArgsSeen[0]![2]).toBe(join(roDir, 'state.json'));

      const regFile = join(wDir, 'not-a-dir');
      writeFileSync(regFile, 'x', 'utf8');
      for (const badPath of [
        join(regFile, 'state.json'),
        `${regFile}/../not-a-dir`,
      ]) {
        try {
          readPersistedState(badPath, 'en');
          throw new Error('Expected STATE_CORRUPT');
        } catch (err) {
          expect(isFanError(err)).toBe(true);
          if (isFanError(err)) expect(err.code).toBe('STATE_CORRUPT');
        }
      }
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

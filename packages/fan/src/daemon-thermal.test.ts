/**
 * 原生 C `thermal.c` 边界对抗回归测试 (仅 macOS, 零 Python):
 * 覆盖低温 (<15°C) 冷启动动态温度键发现、高温下 --once 回到 floor_rpm 避让、单扇配置更新不牵连兄弟风扇、
 * 连续 4 次失温 fail-safe 归还 auto 并自动恢复、以及全 auto 唤醒复位。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveNativeTestHarness } from './ipc.fixtures.ts';

const NATIVE_HARNESS = resolveNativeTestHarness();
const tempDirs: string[] = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 30_000);

describe('原生 fan-helper 温控边界对抗回归', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '低温冷机动态发现 Tg1C、高温 --once 压回下限避让、单扇改配置不误锁另一扇、连续失温归还 auto 及全 auto 归还',
    () => {
      const dir = mkdtempSync(join(tmpdir(), 'fan-thermal-edge-'));
      tempDirs.push(dir);
      const statePath = join(dir, 'state.json');
      writeFileSync(
        statePath,
        JSON.stringify({
          version: 1,
          updatedAt: '2026-11-27T03:30:00.000Z',
          fans: {
            '0': {
              mode: 'manual',
              kind: 'rpm',
              value: 3000,
              strategy: 'floor',
            },
            '1': {
              mode: 'manual',
              kind: 'rpm',
              value: 3000,
              strategy: 'floor',
            },
          },
        }),
        'utf8',
      );

      const res = spawnSync(NATIVE_HARNESS!, ['thermal-edge', statePath], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      const failDetail = [res.error?.message, res.stderr]
        .filter(Boolean)
        .join('\n');
      expect(res.status, failDetail).toBe(0);
      expect(res.stdout.trim().split('\n').at(-1)).toBe('THERMAL_EDGE_OK');
    },
    25_000,
  );
});

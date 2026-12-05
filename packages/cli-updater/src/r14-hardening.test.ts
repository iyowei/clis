/**
 * `@iyowei/cli-updater` 第 14 轮安全回归测试 (R14-B03 / R14-B07):
 * - 逐段内核语义路径解析阻断多跳悬空软链、软链环路与嵌套 `..` 绕过;
 * - PATH 探测跳过 POSIX `0644` 不可执行 decoy 文件。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';

import { buildUpgradePlan } from './executor.ts';
import { isRealPathHomeOrDirectChild } from './standalone-safety.ts';

describe('R14-B03 / R14-B07: 内核语义逐段路径解析与 POSIX 可执行权限校验', () => {
  test('多跳悬空软链/环路/嵌套 nonexistent/../other/L/.. 均 fail-closed, 且 PATH 跳过 0644 不可执行文件', () => {
    const tmp = mkdtempSync(join(tmpdir(), 'cli-updater-r14-'));
    try {
      const cfgDir = join(tmp, 'codd');
      mkdirSync(cfgDir, { recursive: true });
      if (process.platform !== 'win32') {
        const sub = join(tmp, 'sub');
        const other = join(tmp, 'other');
        mkdirSync(sub, { recursive: true });
        mkdirSync(other, { recursive: true });

        // 1. 多跳悬空软链 + ..
        const link2 = join(sub, 'link2');
        const link1 = join(sub, 'link1');
        symlinkSync(join(cfgDir, 'missing-leaf'), link2);
        symlinkSync(link2, link1);
        expect(isRealPathHomeOrDirectChild(cfgDir, `${link1}/..`)).toBe(true);

        // 2. 软链环路 + .. -> fail-closed
        const loopA = join(sub, 'loopA');
        const loopB = join(sub, 'loopB');
        symlinkSync(loopB, loopA);
        symlinkSync(loopA, loopB);
        expect(isRealPathHomeOrDirectChild(cfgDir, `${loopA}/..`)).toBe(true);

        // 3. 嵌套 nonexistent/../other/L/.. -> 展开 L 后再回溯 ..
        const lToCfg = join(other, 'L');
        symlinkSync(join(cfgDir, 'ghost'), lToCfg);
        expect(
          isRealPathHomeOrDirectChild(
            cfgDir,
            `${tmp}/nonexistent/../other/L/..`,
          ),
        ).toBe(true);

        // 4. R14-B07: PATH 前位 0644 不可执行文件必须被跳过, 正确命中后位 0755 可执行文件
        const decoyDir = join(tmp, 'path-decoy');
        const realDir = join(tmp, 'path-real');
        mkdirSync(decoyDir, { recursive: true });
        mkdirSync(realDir, { recursive: true });
        const decoyBun = join(decoyDir, 'bun');
        const realBun = join(realDir, 'bun');
        writeFileSync(decoyBun, 'not executable\n', 'utf8');
        chmodSync(decoyBun, 0o644);
        writeFileSync(realBun, '#!/bin/sh\nexit 0\n', 'utf8');
        chmodSync(realBun, 0o755);
        const plan = buildUpgradePlan({
          pm: 'bun',
          packageName: '@iyowei/codd-cli',
          targetSpec: 'latest',
          platform: process.platform,
          env: { PATH: `${decoyDir}${delimiter}${realDir}` },
        });
        expect(plan.ok).toBe(true);
        if (plan.ok) expect(plan.plan.command).toBe(realBun);
      }
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

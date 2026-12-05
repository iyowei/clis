/**
 * `@iyowei/cli-updater` 第 14 轮安全回归测试 (R14-B03 / R14-B07):
 * - 逐段内核语义路径解析阻断多跳悬空软链、软链环路与嵌套 `..` 绕过;
 * - PATH 探测跳过 POSIX `0644` 不可执行 decoy 文件。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';

import { buildUpgradePlan } from './executor.ts';
import {
  assertSafeStandaloneCleanupOrigin,
  isRealPathHomeOrDirectChild,
} from './standalone-safety.ts';
import {
  createDefaultUninstallFsOps,
  removeToolConfigDir,
} from './uninstall-exec.ts';
import { runSelfUninstall } from './uninstall.ts';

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

  test('R15-B01 / R15-B02 / R15-B04: 独立卸载拦截动态 $HOME/祖先、POSIX 反斜杠/C: 软链 $HOME 与生产态 Yarn Berry', async () => {
    const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'cli-updater-r15-')));
    try {
      // 1. R15-B01: dataDir === homeDir 或祖先目录须在 hooks.cleanup 前拦截, 绝不误删 ~/runtime
      const customHome = join(tmp, 'custom-home');
      const runtimeDir = join(customHome, 'runtime');
      const appDir = join(customHome, 'apps', 'codd');
      const binPath = join(tmp, 'bin', 'codd');
      mkdirSync(runtimeDir, { recursive: true });
      mkdirSync(appDir, { recursive: true });
      mkdirSync(join(tmp, 'bin'), { recursive: true });
      const precious = join(runtimeDir, 'user-precious.txt');
      writeFileSync(precious, 'KEEP', 'utf8');
      writeFileSync(binPath, '#!/bin/sh\n', 'utf8');
      writeFileSync(
        join(appDir, '.clis-install.json'),
        JSON.stringify({
          schemaVersion: 1,
          method: 'script',
          tool: 'codd',
          packageName: '@iyowei/codd-cli',
          dataDir: customHome,
          appDir,
          runtimeDir,
          binPath,
          version: '1.9.1',
          updatedAt: '2026-12-05T00:00:00Z',
        }),
        'utf8',
      );
      expect(() =>
        assertSafeStandaloneCleanupOrigin(
          { tool: 'codd', dataDir: customHome, appDir, runtimeDir, binPath },
          undefined,
          process.platform,
          customHome,
        ),
      ).toThrow(/home directory/i);

      let hookRan = 0;
      const unCode = await runSelfUninstall({
        binName: 'codd',
        toolName: 'codd',
        meta: {
          name: '@iyowei/codd-cli',
          version: '1.9.1',
          isPrivate: false,
          packageRoot: appDir,
          rawPackageRoot: appDir,
        },
        argv: ['--yes', '--json'],
        locale: 'en',
        hooks: {
          cleanup: () => {
            hookRan += 1;
            return { removed: [] };
          },
        },
        io: { out: () => {}, err: () => {} },
        deps: {
          platform: process.platform,
          env: { HOME: customHome, USERPROFILE: customHome },
          homeDir: customHome,
        },
      });
      expect(unCode).toBe(1);
      expect(hookRan).toBe(0);
      expect(existsSync(precious)).toBe(true);

      if (process.platform !== 'win32') {
        // 2. R15-B02: POSIX 相对软链 C:/sweep 与含字面反斜杠的软链 $HOME 不得绕过防删护栏
        const cDir = join(tmp, 'C:', 'sweep');
        mkdirSync(cDir, { recursive: true });
        const linkC = join(tmp, 'home-c-link');
        symlinkSync('C:/sweep', linkC);
        expect(isRealPathHomeOrDirectChild(cDir, linkC, process.platform)).toBe(
          true,
        );
        const rmC = removeToolConfigDir({
          configDir: cDir,
          toolName: 'sweep',
          homeDir: linkC,
          platform: process.platform,
          fsOps: createDefaultUninstallFsOps(),
        });
        expect(rmC.removed).toBe(false);
        expect(existsSync(cDir)).toBe(true);

        const bsTarget = join(tmp, 'bs-real', 'sweep');
        mkdirSync(bsTarget, { recursive: true });
        const linkBs = join(tmp, 'a\\b');
        symlinkSync(bsTarget, linkBs);
        expect(
          isRealPathHomeOrDirectChild(bsTarget, linkBs, process.platform),
        ).toBe(true);

        // 3. R15-B04: 生产卸载路径不注入 probeYarn 时必须自动探测 Yarn Berry 并先于 hooks.cleanup 拒止
        const fakeBin = join(tmp, 'yarn-berry-bin');
        mkdirSync(fakeBin, { recursive: true });
        const fakeYarn = join(fakeBin, 'yarn');
        writeFileSync(fakeYarn, '#!/bin/sh\necho 4.5.1\n', 'utf8');
        chmodSync(fakeYarn, 0o755);
        let berryHookRan = 0;
        const berryErr: string[] = [];
        const berryCode = await runSelfUninstall({
          binName: 'fan',
          toolName: 'fan',
          meta: {
            name: '@iyowei/fan-cli',
            version: '1.13.1',
            isPrivate: false,
            packageRoot: join(tmp, 'pkg'),
            rawPackageRoot: join(tmp, 'pkg'),
          },
          argv: ['--pm', 'yarn', '--yes', '--json'],
          locale: 'en',
          hooks: {
            cleanup: () => {
              berryHookRan += 1;
              return { removed: ['daemon'] };
            },
          },
          io: { out: () => {}, err: (l) => berryErr.push(l) },
          deps: {
            platform: process.platform,
            env: { PATH: fakeBin, HOME: join(tmp, 'h2') },
            homeDir: join(tmp, 'h2'),
          },
        });
        expect(berryCode).toBe(1);
        expect(berryHookRan).toBe(0);
        expect(berryErr.join('\n')).toMatch(/Berry|v2\+/i);
      }
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  }, 20_000);
});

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

import { isWithinDir } from './detect.ts';
import { buildUpgradePlan } from './executor.ts';
import { resolveStandaloneOrigin } from './standalone-marker.ts';
import {
  assertSafeStandaloneCleanupOrigin,
  isRealPathHomeOrDirectChild,
  isSafeStandaloneTopology,
  stripWinExtendedPrefix,
} from './standalone-safety.ts';
import {
  createDefaultUninstallFsOps,
  executeStandaloneUninstall,
  removeToolConfigDir,
} from './uninstall-exec.ts';
import {
  computeStandaloneCleanupTargets,
  resolveToolConfigPreview,
} from './uninstall-plan.ts';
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

describe('R16-B03 / R16-B04 / R16-B05 / NB03: 卸载家目录 fail-closed、Linux 大小写同源锚定与混合布局保护', () => {
  test('R16-B04 / R16-B05 / NB03: Linux 大小写锚定、混合布局保护共享 runtime 与 \\\\.\\ 前缀剥除', () => {
    const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'cli-updater-r16a-')));
    try {
      expect(stripWinExtendedPrefix('\\\\.\\C:\\Users\\demo')).toBe(
        'C:\\Users\\demo',
      );
      expect(stripWinExtendedPrefix('\\\\.\\UNC\\srv\\share\\a')).toBe(
        '\\\\srv\\share\\a',
      );

      expect(isWithinDir('/opt/CLIS/apps/codd', '/opt/clis')).toBe(false);
      expect(
        isSafeStandaloneTopology(
          '/opt/CLIS',
          '/opt/clis/apps/codd',
          '/opt/clis/runtime',
          'codd',
        ),
      ).toBe(false);
      const spoofMarker = JSON.stringify({
        schemaVersion: 1,
        method: 'script',
        tool: 'codd',
        packageName: '@iyowei/codd-cli',
        dataDir: '/opt/clis',
        appDir: '/opt/clis/apps/codd',
        runtimeDir: '/opt/clis/runtime',
        binPath: '/opt/clis/bin/codd',
      });
      expect(
        resolveStandaloneOrigin(
          '/opt/CLIS/apps/codd',
          '/opt/CLIS/apps/codd',
          () => spoofMarker,
          (b, ...s) => `${b}/${s.join('/')}`,
        ),
      ).toBeNull();

      const hybridData = join(tmp, 'hybrid-clis');
      const hybridAppCodd = join(hybridData, 'apps', 'codd');
      const hybridLegacySweep = join(hybridData, 'sweep');
      const hybridRuntime = join(hybridData, 'runtime');
      const hybridBinDir = join(hybridData, 'bin');
      mkdirSync(hybridAppCodd, { recursive: true });
      mkdirSync(hybridLegacySweep, { recursive: true });
      mkdirSync(hybridRuntime, { recursive: true });
      mkdirSync(hybridBinDir, { recursive: true });
      const binName = process.platform === 'win32' ? 'codd.cmd' : 'codd';
      const hybridBin = join(hybridBinDir, binName);
      writeFileSync(hybridBin, 'echo ok\n');
      writeFileSync(join(hybridRuntime, 'bun'), 'runtime-canary');
      writeFileSync(join(hybridLegacySweep, '.clis-install.json'), '{}');

      const fsOps = createDefaultUninstallFsOps();
      const coddOrigin = {
        kind: 'standalone' as const,
        tool: 'codd',
        packageName: '@iyowei/codd-cli',
        dataDir: hybridData,
        appDir: hybridAppCodd,
        runtimeDir: hybridRuntime,
        binPath: hybridBin,
        reason: 'standalone',
        packageRoot: hybridAppCodd,
      };
      const targets = computeStandaloneCleanupTargets(
        coddOrigin,
        fsOps.listDir,
        fsOps.pathExists,
      );
      expect(targets.hasOtherApps).toBe(true);
      expect(targets.willRemoveRuntime).toBe(false);

      const flatOrigin = {
        kind: 'standalone' as const,
        tool: 'sweep',
        packageName: '@iyowei/sweep-cli',
        dataDir: hybridData,
        appDir: hybridLegacySweep,
        runtimeDir: hybridRuntime,
        binPath: join(
          hybridBinDir,
          process.platform === 'win32' ? 'sweep.cmd' : 'sweep',
        ),
        reason: 'standalone',
        packageRoot: hybridLegacySweep,
      };
      const flatTargets = computeStandaloneCleanupTargets(
        flatOrigin,
        fsOps.listDir,
        fsOps.pathExists,
      );
      expect(flatTargets.hasOtherApps).toBe(true);
      expect(flatTargets.willRemoveRuntime).toBe(false);

      const safeHome = join(tmp, 'safe-home');
      mkdirSync(safeHome, { recursive: true });
      executeStandaloneUninstall(coddOrigin, fsOps, 'en', {
        platform: process.platform,
        homeDir: safeHome,
      });
      expect(existsSync(hybridRuntime)).toBe(true);
      expect(existsSync(hybridLegacySweep)).toBe(true);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

describe('R16-B03: 非法 HOME / USERPROFILE 卸载护栏 fail-closed', () => {
  test('R16-B03: HOME="" / 相对 HOME / Win32 USERPROFILE="" 均 fail-closed 绝不放空动态 $HOME 防护', async () => {
    const tmp = realpathSync(mkdtempSync(join(tmpdir(), 'cli-updater-r16b-')));
    try {
      const fsOps = createDefaultUninstallFsOps();
      if (process.platform !== 'win32') {
        const srvHome = join(tmp, 'srv-alice');
        const srvApp = join(srvHome, 'apps', 'sweep');
        const srvRt = join(srvHome, 'runtime');
        const srvDirectCfg = join(srvHome, 'sweep');
        const srvBin = join(srvHome, 'bin', 'sweep');
        mkdirSync(srvApp, { recursive: true });
        mkdirSync(srvRt, { recursive: true });
        mkdirSync(srvDirectCfg, { recursive: true });
        mkdirSync(join(srvHome, 'bin'), { recursive: true });
        writeFileSync(join(srvRt, 'keep.txt'), 'KEEP');
        writeFileSync(join(srvDirectCfg, 'repo.txt'), 'KEEP');
        writeFileSync(srvBin, '#!/bin/sh\n');
        writeFileSync(
          join(srvApp, '.clis-install.json'),
          JSON.stringify({
            schemaVersion: 1,
            method: 'script',
            tool: 'sweep',
            packageName: '@iyowei/sweep-cli',
            dataDir: srvHome,
            appDir: srvApp,
            runtimeDir: srvRt,
            binPath: srvBin,
          }),
        );

        for (const badHome of [
          '',
          'relative-home',
          `${srvHome}/../srv-alice`,
        ]) {
          const envBad = {
            HOME: badHome,
            XDG_CONFIG_HOME: srvHome,
            PATH: '/usr/bin',
          };
          const preview = resolveToolConfigPreview({
            toolName: 'sweep',
            env: envBad,
            platform: process.platform,
            pathExists: fsOps.pathExists,
            isSymlink: fsOps.isSymlink,
          });
          expect(preview.configExists, badHome).toBe(false);

          expect(
            removeToolConfigDir({
              configDir: srvDirectCfg,
              toolName: 'sweep',
              env: envBad,
              platform: process.platform,
              fsOps,
            }).removed,
            badHome,
          ).toBe(false);

          const rc = await runSelfUninstall({
            binName: 'sweep',
            meta: {
              name: '@iyowei/sweep-cli',
              version: '1.0.0',
              packageRoot: srvApp,
              rawPackageRoot: srvApp,
              isPrivate: false,
            },
            argv: ['--yes', '--json'],
            io: { out: () => {}, err: () => {} },
            deps: {
              platform: process.platform,
              env: envBad,
              interactive: false,
            },
          });
          expect(rc, badHome).toBe(1);
        }
        expect(existsSync(join(srvRt, 'keep.txt'))).toBe(true);
        expect(existsSync(join(srvDirectCfg, 'repo.txt'))).toBe(true);
      }

      expect(
        removeToolConfigDir({
          configDir: 'D:\\Srv\\Alice\\sweep',
          toolName: 'sweep',
          env: { USERPROFILE: '', APPDATA: 'D:\\Srv\\Alice' },
          platform: 'win32',
          fsOps: {
            ...fsOps,
            pathExists: () => true,
            isSymlink: () => false,
            rmDirRecursive: () => {
              throw new Error('must not remove');
            },
          },
        }).removed,
      ).toBe(false);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});

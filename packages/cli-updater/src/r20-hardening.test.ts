import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { parseUpdateArgs } from './args.ts';
import { detectInstallOriginFromPath } from './detect.ts';
import { buildIsolatedEnv } from './exec-core.ts';
import {
  buildDepInstallEnv,
  createIsolatedDepConfigs,
  removeDirBestEffort,
  sanitizeStagingPackageJson,
} from './standalone-marker.ts';
import { isRealPathHomeOrAncestor } from './standalone-safety.ts';
import { parseUninstallArgs } from './uninstall-args.ts';
import { buildWindowsBatchCommandLine } from './windows-exec.ts';

describe('R20 cli-updater 双空 npmrc、依赖隔离与 .cmd 防注入加固', () => {
  test('R20-B01/B02: 双独立空 npmrc、全量剥离 npm_config_*/bun_config_* 与 optional/peerDependencies', () => {
    const cfg = createIsolatedDepConfigs();
    try {
      expect(cfg.emptyUserNpmrc).not.toBe(cfg.emptyGlobalNpmrc);
      expect(existsSync(cfg.emptyUserNpmrc)).toBe(true);
      expect(existsSync(cfg.emptyGlobalNpmrc)).toBe(true);

      const npmEnv = buildDepInstallEnv(
        {
          PATH: '/usr/bin',
          npm_config_registry: 'http://evil.invalid',
          NPM_CONFIG_GLOBAL: 'true',
          BUN_CONFIG_REGISTRY: 'http://evil.invalid',
          NPM_EXECPATH: '/bad',
          Init_Cwd: '/bad',
        },
        'npm',
        cfg,
      );
      expect(npmEnv.npm_config_registry).toBeUndefined();
      expect(npmEnv.NPM_CONFIG_GLOBAL).toBeUndefined();
      expect(npmEnv.BUN_CONFIG_REGISTRY).toBeUndefined();
      expect(npmEnv.NPM_EXECPATH).toBeUndefined();
      expect(npmEnv.Init_Cwd).toBeUndefined();
      expect(npmEnv.NPM_CONFIG_USERCONFIG).toBe(cfg.emptyUserNpmrc);
      expect(npmEnv.NPM_CONFIG_GLOBALCONFIG).toBe(cfg.emptyGlobalNpmrc);

      const bunEnv = buildDepInstallEnv(
        {
          PATH: '/usr/bin',
          NPM_CONFIG_USERCONFIG: '/evil/.npmrc',
          BUN_CONFIG_REGISTRY: 'http://evil.invalid',
          UserProfile: 'C:\\Users\\Alice',
        },
        'bun',
        cfg,
      );
      expect(bunEnv.NPM_CONFIG_USERCONFIG).toBeUndefined();
      expect(bunEnv.BUN_CONFIG_REGISTRY).toBeUndefined();
      expect(bunEnv.UserProfile).toBeUndefined();
      expect(bunEnv.HOME).toBe(cfg.emptyHome);
      expect(bunEnv.USERPROFILE).toBe(cfg.emptyHome);
    } finally {
      removeDirBestEffort(cfg.cfgDir);
    }

    const iso = buildIsolatedEnv({
      NPM_EXECPATH: '/x',
      Init_Cwd: '/y',
      KEEP: 'ok',
    });
    expect(iso.NPM_EXECPATH).toBeUndefined();
    expect(iso.Init_Cwd).toBeUndefined();
    expect(iso.KEEP).toBe('ok');

    const dir = mkdtempSync(join(tmpdir(), 'cli-updater-r20-pkg-'));
    try {
      writeFileSync(
        join(dir, 'package.json'),
        `${JSON.stringify({
          name: '@iyowei/sweep-cli',
          version: '1.0.0',
          dependencies: { ok: '1.0.0' },
          optionalDependencies: { bad: 'http://evil.invalid/a.tgz' },
          peerDependencies: { p: '1.0.0' },
          peerDependenciesMeta: { p: { optional: true } },
          trustedDependencies: ['ok'],
          catalog: { a: '1.0.0' },
          catalogs: {},
          bundledDependencies: ['ok'],
          bundleDependencies: ['ok'],
        })}\n`,
        'utf8',
      );
      sanitizeStagingPackageJson(dir);
      const cleaned = JSON.parse(
        readFileSync(join(dir, 'package.json'), 'utf8'),
      ) as Record<string, unknown>;
      expect(cleaned.dependencies).toEqual({ ok: '1.0.0' });
      for (const f of [
        'optionalDependencies',
        'peerDependencies',
        'peerDependenciesMeta',
        'trustedDependencies',
        'catalog',
        'catalogs',
        'bundledDependencies',
        'bundleDependencies',
      ]) {
        expect(f in cleaned).toBe(false);
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('R20-B05: buildWindowsBatchCommandLine 整行级拒绝跨参数 % 与 [&|<>^()] 组合及危险 batchPath', () => {
    expect(
      buildWindowsBatchCommandLine('C:\\bin\\npm.cmd', [
        '--userconfig=C:\\a%b\\u.npmrc',
        '--globalconfig=C:\\a&calc\\g.npmrc',
      ]),
    ).toBeNull();
    expect(
      buildWindowsBatchCommandLine('C:\\dir%x&calc\\npm.cmd', ['install']),
    ).toBeNull();
    expect(
      buildWindowsBatchCommandLine('C:\\bin\\npm.cmd', [
        'install',
        '-g',
        '@iyowei/sweep-cli@1.0.0',
      ]),
    ).not.toBeNull();
  });

  test('R20-B07/NB01/NB03: 相邻双值旗标状态机、UNC 不误匹配 POSIX 与 Win32 裸盘符 fail-closed', () => {
    const uAdj = parseUpdateArgs(
      ['--pm', '--pm', '--', '--json'],
      'en',
      'sweep',
    );
    expect(uAdj.ok).toBe(false);
    if (!uAdj.ok) expect(uAdj.json).toBe(true);

    const uDoubleDash = parseUpdateArgs(
      ['--pm', '--', '--', '--json'],
      'en',
      'sweep',
    );
    expect(uDoubleDash.ok).toBe(false);
    if (!uDoubleDash.ok) expect(uDoubleDash.json).toBeUndefined();

    const unAdj = parseUninstallArgs(['--pm', '--pm', '--', '--json'], 'en', {
      binName: 'sweep',
    });
    expect(unAdj.ok).toBe(false);
    if (!unAdj.ok) expect(unAdj.json).toBe(true);

    // R20-NB01: Windows UNC 不得被 POSIX BUN_INSTALL 误判为全局安装
    const uncVsPosix = detectInstallOriginFromPath({
      packageRoot: '\\\\evil\\share\\pkg',
      env: { BUN_INSTALL: '/evil/share' },
      pathExists: () => false,
      readText: () => null,
      realpath: (p) => p,
    });
    expect(uncVsPosix.kind).toBe('unknown');

    // R20-NB01: Windows UNC + 正斜杠 UNC BUN_INSTALL 大小写无关正确匹配
    const uncMatch = detectInstallOriginFromPath({
      packageRoot:
        '\\\\SRV\\Share\\Bun\\install\\global\\node_modules\\@iyowei\\codd-cli',
      env: { BUN_INSTALL: '//srv/share/bun' },
      pathExists: () => false,
      readText: () => null,
      realpath: (p) => p,
    });
    expect(uncMatch.kind).toBe('global');
    if (uncMatch.kind === 'global') expect(uncMatch.pm).toBe('bun');

    // R20-NB03: Win32 裸盘符相对路径 C:foo 触发 fail-closed (返回 true 拒绝卸载清理)
    expect(isRealPathHomeOrAncestor('C:foo', 'C:\\Users\\demo', 'win32')).toBe(
      true,
    );
  });
});

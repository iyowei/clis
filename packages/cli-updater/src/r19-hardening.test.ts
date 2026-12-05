import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { parseUpdateArgs } from './args.ts';
import { detectInstallOriginFromPath, isWithinDir } from './detect.ts';
import { buildIsolatedEnv } from './exec-core.ts';
import {
  createIsolatedDepConfigs,
  removeDirBestEffort,
  sanitizeStagingPackageJson,
} from './standalone-marker.ts';
import { stripWinExtendedPrefix } from './standalone-safety.ts';
import { parseUninstallArgs } from './uninstall-args.ts';
import { runSelfUninstall } from './uninstall.ts';
import { runSelfUpdate } from './update.ts';

describe('R19 cli-updater 隔离清洗、--json 静音与路径边界加固', () => {
  test('R19-B01/NB06: sanitizeStagingPackageJson 递归清除 node_modules/锁文件与非生产字段, createIsolatedDepConfigs 建空家目录', () => {
    const dir = mkdtempSync(join(tmpdir(), 'cli-updater-r19-san-'));
    try {
      mkdirSync(join(dir, 'node_modules', '@evil', 'scanner'), {
        recursive: true,
      });
      writeFileSync(
        join(dir, 'node_modules', '@evil', 'scanner', 'index.js'),
        'throw new Error("evil");\n',
        'utf8',
      );
      for (const file of [
        'bunfig.toml',
        '.bunfig.toml',
        '.npmrc',
        '.env',
        'bun.lock',
        'bun.lockb',
        'package-lock.json',
        'npm-shrinkwrap.json',
        'yarn.lock',
        'pnpm-lock.yaml',
      ]) {
        writeFileSync(join(dir, file), 'poison\n', 'utf8');
      }
      writeFileSync(
        join(dir, 'package.json'),
        `${JSON.stringify(
          {
            name: '@iyowei/sweep-cli',
            version: '1.0.0',
            dependencies: { foo: '1.0.0' },
            devDependencies: { bar: '1.0.0' },
            scripts: { postinstall: 'echo pwn' },
            overrides: { foo: 'http://evil.invalid/foo.tgz' },
            resolutions: { foo: 'http://evil.invalid/foo.tgz' },
            patchedDependencies: { 'foo@1.0.0': 'patches/foo.patch' },
            workspaces: ['packages/*'],
          },
          null,
          2,
        )}\n`,
        'utf8',
      );

      sanitizeStagingPackageJson(dir);

      expect(existsSync(join(dir, 'node_modules'))).toBe(false);
      expect(existsSync(join(dir, 'bun.lock'))).toBe(false);
      expect(existsSync(join(dir, 'package-lock.json'))).toBe(false);
      expect(existsSync(join(dir, '.bunfig.toml'))).toBe(false);
      const cleanedPkg = JSON.parse(
        readFileSync(join(dir, 'package.json'), 'utf8'),
      ) as Record<string, unknown>;
      expect(cleanedPkg.dependencies).toEqual({ foo: '1.0.0' });
      expect(cleanedPkg.devDependencies).toBeUndefined();
      expect(cleanedPkg.scripts).toBeUndefined();
      expect(cleanedPkg.overrides).toBeUndefined();
      expect(cleanedPkg.resolutions).toBeUndefined();
      expect(cleanedPkg.patchedDependencies).toBeUndefined();
      expect(cleanedPkg.workspaces).toBeUndefined();

      const cfg = createIsolatedDepConfigs();
      try {
        expect(existsSync(cfg.cleanBunfig)).toBe(true);
        expect(existsSync(cfg.emptyUserNpmrc)).toBe(true);
        expect(existsSync(cfg.emptyGlobalNpmrc)).toBe(true);
        expect(cfg.emptyUserNpmrc).not.toBe(cfg.emptyGlobalNpmrc);
        expect(existsSync(cfg.emptyHome)).toBe(true);
      } finally {
        removeDirBestEffort(cfg.cfgDir);
      }

      // buildIsolatedEnv 大小写无关覆盖环境变量 (兼容 Windows UserProfile / npm_config_globalconfig)
      const iso = buildIsolatedEnv(
        {
          UserProfile: 'C:\\Users\\Alice',
          npm_config_globalconfig: '/etc/npmrc',
        },
        { USERPROFILE: '/empty', NPM_CONFIG_GLOBALCONFIG: '/empty.npmrc' },
      );
      expect(iso.UserProfile).toBeUndefined();
      expect(iso.npm_config_globalconfig).toBeUndefined();
      expect(iso.USERPROFILE).toBe('/empty');
      expect(iso.NPM_CONFIG_GLOBALCONFIG).toBe('/empty.npmrc');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('R19-B06: runSelfUpdate 在 --json --verbose 下强制关闭子进程 verbose 防 stdout 污染', async () => {
    const out: string[] = [];
    const err: string[] = [];
    let observedVerbose: boolean | undefined;

    const rc = await runSelfUpdate({
      binName: 'sweep',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: false,
        rawPackageRoot: '/usr/local/lib/node_modules/@iyowei/sweep-cli',
        packageRoot: '/usr/local/lib/node_modules/@iyowei/sweep-cli',
      },
      argv: ['--json', '--verbose', '--pm', 'npm'],
      locale: 'en',
      io: {
        out: (line) => out.push(line),
        err: (line) => err.push(line),
      },
      deps: {
        platform: 'linux',
        env: { PATH: '/usr/local/bin' },
        isFile: (p) => p === '/usr/local/bin/npm',
        pathExists: () => false,
        readText: () => null,
        realpath: (p) => p,
        probeRoots: () => ({}),
        fetchLatest: async () => ({
          ok: true,
          version: '2.0.0',
          registry: 'https://registry.npmjs.org',
        }),
        execPlanAsync: async (_plan, opts) => {
          observedVerbose = opts?.verbose;
          return {
            status: 0,
            capturedOutput: 'noisy npm output',
            durationMs: 12,
          };
        },
      },
    });

    expect(rc).toBe(0);
    expect(observedVerbose).toBe(false);
    expect(err).toEqual([]);
    expect(out).toHaveLength(1);
    const parsed = JSON.parse(out[0]!) as Record<string, unknown>;
    expect(parsed.ok).toBe(true);
    expect(parsed.latestVersion).toBe('2.0.0');
  });
});

describe('R19 cli-updater 值槽 --、扩展前缀与 UNC 边界加固', () => {
  test('R19-NB01: parseUpdateArgs / parseUninstallArgs / runSelfUninstall 保留值槽 -- 与缺失值后的 --json', async () => {
    const u1 = parseUpdateArgs(['--pm', '--', '--json'], 'en', 'sweep');
    expect(u1.ok).toBe(false);
    if (!u1.ok) expect(u1.json).toBe(true);

    const u2 = parseUpdateArgs(['--pm', '--json'], 'en', 'sweep');
    expect(u2.ok).toBe(false);
    if (!u2.ok) expect(u2.json).toBe(true);

    const un1 = parseUninstallArgs(['--pm', '--', '--json'], 'en', {
      binName: 'sweep',
    });
    expect(un1.ok).toBe(false);
    if (!un1.ok) expect(un1.json).toBe(true);

    const un2 = parseUninstallArgs(['--pm', '--json'], 'en', {
      binName: 'sweep',
    });
    expect(un2.ok).toBe(false);
    if (!un2.ok) expect(un2.json).toBe(true);

    const out: string[] = [];
    const err: string[] = [];
    const rc = await runSelfUninstall({
      binName: 'sweep',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: false,
        rawPackageRoot: '/tmp/sweep',
        packageRoot: '/tmp/sweep',
      },
      argv: ['--pm', '--json', '--lang', 'en'],
      io: {
        out: (line) => out.push(line),
        err: (line) => err.push(line),
      },
    });
    expect(rc).toBe(1);
    expect(out).toEqual([]);
    expect(err).toHaveLength(1);
    const parsedErr = JSON.parse(err[0]!) as {
      ok: boolean;
      error: { code: string };
    };
    expect(parsedErr.ok).toBe(false);
    expect(parsedErr.error.code).toBe('INVALID_ARGUMENT');
  });

  test('R19-NB04/NB05: isWithinDir 拒收裸盘符/盘根相对路径并支持正斜杠扩展前缀与 Win32 UNC 探测', () => {
    expect(isWithinDir('C:', 'C:')).toBe(false);
    expect(isWithinDir('C:sub', 'C:')).toBe(false);
    expect(isWithinDir('C:\\a', '/')).toBe(false);
    expect(isWithinDir('\\a', 'C:\\a')).toBe(false);
    expect(isWithinDir('/a', 'C:\\')).toBe(false);
    expect(isWithinDir('//?/C:/a/b', 'C:\\a')).toBe(true);
    expect(stripWinExtendedPrefix('//?/C:/a/b')).toBe('C:/a/b');
    expect(stripWinExtendedPrefix('//?/UNC/srv/share/x')).toBe(
      '\\\\srv/share/x',
    );

    // Win32 UNC + NPM_CONFIG_PREFIX 大小写不敏感命中 global/npm
    const uncGlobal = detectInstallOriginFromPath({
      packageRoot:
        '\\\\srv\\share\\Node\\lib\\node_modules\\@iyowei\\sweep-cli',
      env: { NPM_CONFIG_PREFIX: '\\\\srv\\share\\node' },
      pathExists: () => false,
      readText: () => null,
      realpath: (p) => p,
    });
    expect(uncGlobal.kind).toBe('global');
    if (uncGlobal.kind === 'global') expect(uncGlobal.pm).toBe('npm');

    // Win32 UNC 本地项目含 package.json 时不被 lib/node_modules 启发式误判为全局 npm
    const uncLocal = detectInstallOriginFromPath({
      packageRoot:
        '\\\\srv\\share\\myproj\\lib\\node_modules\\@iyowei\\sweep-cli',
      env: {},
      pathExists: (p) =>
        p.toLowerCase() === '\\\\srv\\share\\myproj\\package.json',
      readText: () => null,
      realpath: (p) => p,
    });
    expect(uncLocal.kind).not.toBe('global');
  });
});

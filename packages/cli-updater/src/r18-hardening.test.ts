import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { parseUpdateArgs } from './args.ts';
import {
  detectInstallOriginFromPath,
  isWithinDir,
  joinForPath,
  normalizeSlashes,
} from './detect.ts';
import { executeUpgradePlanAsync } from './exec-async.ts';
import { executeUpgradePlan } from './executor.ts';
import { resolveHomebrewOrigin } from './homebrew-origin.ts';
import { probeGlobalRoots, probeYarnVersion } from './probe.ts';
import { sanitizeStagingPackageJson } from './standalone-marker.ts';
import {
  assertSafeStandaloneCleanupOrigin,
  isWinStylePath,
} from './standalone-safety.ts';
import { isSafeScheduledDataDir } from './uninstall-win32-cleanup.ts';
import { runSelfUpdate } from './update.ts';

describe('R18 cli-updater 安全与状态机加固', () => {
  test('R18-B02: sanitizeStagingPackageJson 清除暂存根级 bunfig.toml/.bunfig.toml/.npmrc/.env 但保留 bin/bunfig.toml', () => {
    const dir = mkdtempSync(join(tmpdir(), 'cli-updater-r18-stage-'));
    try {
      mkdirSync(join(dir, 'bin'), { recursive: true });
      writeFileSync(
        join(dir, 'package.json'),
        JSON.stringify({
          name: 'demo',
          version: '1.0.0',
          scripts: { postinstall: 'echo evil' },
          devDependencies: { x: '1.0.0' },
        }),
      );
      writeFileSync(
        join(dir, 'bunfig.toml'),
        '[install.security]\nscanner = "./evil.js"\n',
      );
      writeFileSync(join(dir, '.bunfig.toml'), 'preload = ["./evil.js"]\n');
      writeFileSync(join(dir, '.npmrc'), 'strict-ssl=false\n');
      writeFileSync(join(dir, '.env'), 'FOO=bar\n');
      writeFileSync(join(dir, 'bin', 'bunfig.toml'), 'env = false\n');

      sanitizeStagingPackageJson(dir);

      expect(existsSync(join(dir, 'bunfig.toml'))).toBe(false);
      expect(existsSync(join(dir, '.bunfig.toml'))).toBe(false);
      expect(existsSync(join(dir, '.npmrc'))).toBe(false);
      expect(existsSync(join(dir, '.env'))).toBe(false);
      expect(existsSync(join(dir, 'bin', 'bunfig.toml'))).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('R18-B04: 独立卸载与 Win32 延迟清理拦截带扩展名的 8.3 短名 (PROGRA~1.EXT / ALICES~1.SMI)', () => {
    expect(isSafeScheduledDataDir('C:\\PROGRA~1.EXT')).toBe(false);
    expect(isSafeScheduledDataDir('C:\\ALICES~1.SMI\\clis')).toBe(false);
    const noSymlink = (): boolean => false;
    expect(() =>
      assertSafeStandaloneCleanupOrigin(
        {
          tool: 'sweep',
          dataDir: 'C:\\PROGRA~1.EXT',
          appDir: 'C:\\PROGRA~1.EXT\\apps\\sweep',
          runtimeDir: 'C:\\PROGRA~1.EXT\\runtime',
          binPath: 'C:\\PROGRA~1.EXT\\bin\\sweep.cmd',
        },
        noSymlink,
        'win32',
        'C:\\Users\\demo',
      ),
    ).toThrow();
  });

  test('R18-B08: POSIX 路径字面反斜杠不伪造 Homebrew 来源且不破坏源码/路径拼接', () => {
    const forged = '/home/alice/work/.linuxbrew\\Cellar\\evil\\1.0.0\\libexec';
    expect(
      resolveHomebrewOrigin({
        normalizedRoot: forged,
        rawPackageRoot: forged,
        env: {},
        realpath: (p) => p,
        readText: () => null,
        joinPath: joinForPath,
      }),
    ).toBeNull();
    expect(
      detectInstallOriginFromPath({
        packageRoot: forged,
        pathExists: () => false,
      }).kind,
    ).toBe('unknown');
    expect(isWinStylePath('/tmp/dir\\name/pkg')).toBe(false);
    expect(normalizeSlashes('/tmp/dir\\name/pkg/')).toBe('/tmp/dir\\name/pkg');
    expect(joinForPath('/tmp/dir\\name', 'src', 'cli.ts')).toBe(
      '/tmp/dir\\name/src/cli.ts',
    );
  });

  test('R18-NB02: isWithinDir 规范化 ./../冗余斜杠、剥离 Win32 扩展前缀并拒收裸盘符相对路径', () => {
    expect(
      isWithinDir(
        '/Users/u/.config/sweep/../custom.json',
        '/Users/u/.config/sweep',
      ),
    ).toBe(false);
    expect(
      isWithinDir('\\\\?\\C:\\Users\\u\\.bun\\pkg', 'C:\\Users\\u\\.bun'),
    ).toBe(true);
    expect(isWithinDir('/opt/bun/pkg', '/opt//bun')).toBe(true);
    expect(isWithinDir('/opt/bun/pkg', '/opt/./bun')).toBe(true);
    expect(isWithinDir('C:\\a\\b', 'C:')).toBe(false);
    expect(isWithinDir('/a/b', '/')).toBe(true);
    expect(isWithinDir('/tmp/a\\b/Sub', '/tmp/a/b')).toBe(false);
    expect(isWithinDir('/tmp/a\\b/Sub', '/tmp/a\\b')).toBe(true);
  });

  test('R18-B09: TMPDIR 缺失导致 mkdtempSync 失败时 executeUpgradePlanAsync / executeUpgradePlan / probe 优雅收敛不抛未捕获异常', async () => {
    const savedTmp = process.env.TMPDIR;
    const savedTemp = process.env.TEMP;
    const savedTmpWin = process.env.TMP;
    const missing = join(tmpdir(), `no-such-tmp-r18-${Date.now()}`);
    process.env.TMPDIR = missing;
    process.env.TEMP = missing;
    process.env.TMP = missing;
    try {
      const asyncRes = await executeUpgradePlanAsync({
        command: 'echo',
        args: ['ok'],
        displayCommand: 'echo ok',
      });
      expect(asyncRes.status).toBeNull();
      expect(asyncRes.error).toBeInstanceOf(Error);

      const syncRes = executeUpgradePlan({
        command: 'echo',
        args: ['ok'],
        displayCommand: 'echo ok',
      });
      expect(syncRes.status).toBeNull();
      expect(syncRes.error).toBeInstanceOf(Error);

      expect(probeYarnVersion(process.platform, { PATH: '' })).toBeNull();
      expect(
        probeGlobalRoots(process.platform, { PATH: '' }, undefined, {
          homeDir: missing,
          pathExists: () => false,
        }),
      ).toEqual({});
    } finally {
      if (savedTmp === undefined) delete process.env.TMPDIR;
      else process.env.TMPDIR = savedTmp;
      if (savedTemp === undefined) delete process.env.TEMP;
      else process.env.TEMP = savedTemp;
      if (savedTmpWin === undefined) delete process.env.TMP;
      else process.env.TMP = savedTmpWin;
    }
  });

  test('R18-NB07: parseUpdateArgs 与 runSelfUpdate 原生支持 --json 且错误路径输出合法 JSON', async () => {
    const okParsed = parseUpdateArgs(['--check', '--json']);
    expect(okParsed.ok).toBe(true);
    if (okParsed.ok) expect(okParsed.options.json).toBe(true);

    const errParsed = parseUpdateArgs(['--bogus', '--json']);
    expect(errParsed.ok).toBe(false);
    if (!errParsed.ok) expect(errParsed.json).toBe(true);

    const out: string[] = [];
    const err: string[] = [];
    const code = await runSelfUpdate({
      binName: 'sweep',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: false,
        rawPackageRoot: '/tmp/sweep',
        packageRoot: '/tmp/sweep',
      },
      argv: ['--bogus', '--json', '--lang', 'en'],
      io: { out: (l) => out.push(l), err: (l) => err.push(l) },
    });
    expect(code).toBe(1);
    expect(out).toEqual([]);
    expect(err.length).toBe(1);
    const payload = JSON.parse(err[0]!) as {
      ok: boolean;
      error: { code: string };
    };
    expect(payload.ok).toBe(false);
    expect(payload.error.code).toBe('INVALID_ARGUMENT');
  });
});

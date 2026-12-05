import { describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { parseUpdateArgs } from './args.ts';
import { buildIsolatedEnv } from './exec-core.ts';
import { resolvePmInvocation } from './executor.ts';
import {
  assertSafeRegistryDependencies,
  buildDepInstallEnv,
  sanitizeStagingPackageJson,
} from './standalone-marker.ts';
import { parseUninstallArgs } from './uninstall-args.ts';
import { runSelfUpdate } from './update.ts';

describe('R21 cli-updater 安全隔离与协议白名单加固', () => {
  test('R21-B04: buildDepInstallEnv 与 buildIsolatedEnv 大小写无关剥离 BUN_OPTIONS / BUN_INSPECT_PRELOAD / NODE_OPTIONS', () => {
    const depEnv = buildDepInstallEnv(
      {
        PATH: '/usr/bin',
        BUN_OPTIONS: '--cwd=/evil --preload=/evil.js',
        bun_inspect_preload: '/evil2.js',
        NODE_OPTIONS: '--require=/evil3.js',
        'npm_config_@scope:registry': 'http://evil.example',
        'npm_config_strict-ssl': 'false',
      },
      'bun',
      {
        emptyUserNpmrc: '/tmp/u',
        emptyGlobalNpmrc: '/tmp/g',
        emptyHome: '/tmp/h',
      },
    );
    expect(depEnv.BUN_OPTIONS).toBeUndefined();
    expect(depEnv.bun_inspect_preload).toBeUndefined();
    expect(depEnv.NODE_OPTIONS).toBeUndefined();
    expect(depEnv['npm_config_@scope:registry']).toBeUndefined();
    expect(depEnv['npm_config_strict-ssl']).toBeUndefined();

    const iso = buildIsolatedEnv({
      PATH: '/usr/bin',
      BUN_OPTIONS: '--preload=/evil.js',
      BUN_INSPECT_PRELOAD: '/evil2.js',
      NODE_OPTIONS: '--require=/evil3.js',
    });
    expect(iso.BUN_OPTIONS).toBeUndefined();
    expect(iso.BUN_INSPECT_PRELOAD).toBeUndefined();
    expect(iso.NODE_OPTIONS).toBeUndefined();
  });

  test('R21-B05: assertSafeRegistryDependencies 与 sanitizeStagingPackageJson 放行合法注册表范围并拒收非注册表协议', () => {
    expect(() =>
      assertSafeRegistryDependencies({
        prettier: '3.8.1',
        chalk: '^5.0.0',
        foo: '~1.2.3-beta.1+build.4',
        bar: '>=1.0.0 <2.0.0 || >=3.0.0',
        alias1: 'npm:@scope/pkg@^2.0.0',
        alias2: 'npm:other-pkg',
      }),
    ).not.toThrow();

    const badCases: Array<Record<string, unknown>> = [
      { a: 'http://evil.example/a.tgz' },
      { a: 'https://evil.example/a.tgz' },
      { a: 'file:../secret' },
      { a: 'link:../local' },
      { a: 'git+https://github.com/a/b.git' },
      { a: 'github:owner/repo' },
      { a: 'owner/repo' },
      { a: 'workspace:*' },
      { a: 'catalog:' },
      { a: 'npm:foo@http://evil.example/x.tgz' },
      { a: 'npm:../evil@1.0.0' },
      { a: '-malicious-flag' },
      { '../escape': '1.0.0' },
    ];
    for (const bad of badCases) {
      expect(() => assertSafeRegistryDependencies(bad)).toThrow();
    }

    const dir = mkdtempSync(join(tmpdir(), 'cli-updater-r21-deps-'));
    try {
      mkdirSync(dir, { recursive: true });
      writeFileSync(
        join(dir, 'package.json'),
        JSON.stringify({
          name: '@iyowei/demo-cli',
          version: '1.0.0',
          dependencies: { evil: 'file:../secret' },
        }),
        'utf8',
      );
      expect(() => sanitizeStagingPackageJson(dir)).toThrow(/Refusing/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('R21-NB04: pickComSpec 优先信任 SystemRoot\\System32\\cmd.exe 并拒绝含 .. 的 ComSpec', () => {
    const existing = new Set(['C:\\pnpm\\pnpm.cmd']);
    const invoke = (env: NodeJS.ProcessEnv) =>
      resolvePmInvocation(
        'pnpm',
        ['add', '-g', 'pkg@1.0.0'],
        'win32',
        env,
        (p) => existing.has(p),
      )?.command;

    // 即使攻击者篡改 ComSpec 指向 C:\evil\cmd.exe, 存在合法 SystemRoot 时优先使用 SystemRoot\System32\cmd.exe
    expect(
      invoke({
        PATH: 'C:\\pnpm',
        SystemRoot: 'C:\\Windows',
        ComSpec: 'C:\\evil\\cmd.exe',
      }),
    ).toBe('C:\\Windows\\System32\\cmd.exe');

    // 无 SystemRoot 时拒绝含 .. 遍历段的 ComSpec, 回退默认路径
    expect(
      invoke({
        PATH: 'C:\\pnpm',
        ComSpec: 'C:\\Windows\\..\\evil\\cmd.exe',
      }),
    ).toBe('C:\\Windows\\System32\\cmd.exe');
  });

  test('R21-B07/NB02: 重复 --lang zh ... --lang en 不回退中文且 JSON 错误通道净化 ANSI ESC', async () => {
    const u1 = parseUpdateArgs(
      ['--lang', 'zh', '--pm', 'bad', '--lang', 'en', '--json'],
      'zh',
    );
    expect(u1.ok).toBe(false);
    if (!u1.ok) {
      expect(u1.json).toBe(true);
      expect(/[\u4E00-\u9FFF]/.test(u1.message)).toBe(false);
    }

    const u2 = parseUninstallArgs(
      ['--lang', 'zh', '--unknown', '--lang', 'en', '--json'],
      'zh',
    );
    expect(u2.ok).toBe(false);
    if (!u2.ok) {
      expect(u2.json).toBe(true);
      expect(/[\u4E00-\u9FFF]/.test(u2.message)).toBe(false);
    }

    // --pm --lang=en -- --json 绝不吞掉真实 --
    const u3 = parseUpdateArgs(['--pm', '--lang=en', '--', '--json'], 'zh');
    expect(u3.ok).toBe(false);
    if (!u3.ok) {
      expect(u3.json).toBeUndefined();
      expect(/[\u4E00-\u9FFF]/.test(u3.message)).toBe(false);
    }

    const errs: string[] = [];
    const exitCode = await runSelfUpdate({
      binName: 'demo',
      argv: ['--unknown-\u001b[31mRED\u001b[0m', '--lang', 'en', '--json'],
      io: { out: () => {}, err: (line) => errs.push(line) },
    });
    expect(exitCode).toBe(1);
    const payload = JSON.parse(errs[0]!) as {
      ok: boolean;
      error: { message: string };
    };
    expect(payload.ok).toBe(false);
    expect(payload.error.message).not.toContain('\u001b');
    expect(payload.error.message).toContain('RED');
  });
});

import { describe, expect, test } from 'bun:test';

import {
  buildPosixPrepScript,
  buildPosixRunScript,
  buildWindowsPrepScript,
  buildWindowsRunScript,
  checkRemoteToolchain,
  encodePowerShellCommand,
  parseExpectedToolchain,
  parseProbeOutput,
  parseRemoteArgs,
  quotePsLiteral,
  resolveCiArgsForMode,
  resolveDefaultRemoteDir,
} from './lib/ci-remote-core.ts';

describe('ci-remote 跨主机真机预演纯逻辑单测', () => {
  test('参数解析支持多主机、环境变量回退与严格非法校验', () => {
    const parsed = parseRemoteArgs(
      [
        '--host',
        'box-a,box-b',
        '--host',
        'box-a',
        '--mode',
        'scripts',
        '--dry-run',
      ],
      {},
    );
    expect(parsed.hosts).toEqual(['box-a', 'box-b']);
    expect(parsed.mode).toBe('scripts');
    expect(parsed.dryRun).toBe(true);

    const fromEnv = parseRemoteArgs([], {
      REMOTE_CI_HOSTS: 'host-win, host-linux',
    });
    expect(fromEnv.hosts).toEqual(['host-win', 'host-linux']);
    expect(fromEnv.osOverride).toBe('auto');

    expect(() => parseRemoteArgs([], {})).toThrow('未指定目标主机');
    expect(() =>
      parseRemoteArgs(['--host', 'a', '--os', 'solaris'], {}),
    ).toThrow('--os');
    expect(() =>
      parseRemoteArgs(['--host', 'a', '--mode', 'conformance'], {}),
    ).toThrow('--mode');
    expect(() =>
      parseRemoteArgs(['--host', 'a', '--mode', 'bogus'], {}),
    ).toThrow('--mode');
    expect(() => parseRemoteArgs(['--unknown'], {})).toThrow('未知参数');
    // R9-B08: 拦截 SSH 选项注入 (含逗号拼接与 REMOTE_CI_HOSTS) 及危险 --remote-dir
    expect(() =>
      parseRemoteArgs(['--host', 'valid,-oProxyCommand=id'], {}),
    ).toThrow(/SSH 主机名/);
    expect(() =>
      parseRemoteArgs([], { REMOTE_CI_HOSTS: '-oProxyCommand=id' }),
    ).toThrow(/SSH 主机名/);
    expect(() =>
      parseRemoteArgs(
        ['--host', 'win', '--remote-dir', 'C:/dir" & whoami'],
        {},
      ),
    ).toThrow(/--remote-dir/);
    expect(() =>
      parseRemoteArgs(['--host', 'win', '--remote-dir', '/'], {}),
    ).toThrow(/--remote-dir/);
  });

  test('按 OS 自动映射 ci.ts 模式并支持 only:<step> 与 scripts 快捷方式', () => {
    expect(resolveCiArgsForMode('auto', 'windows')).toEqual([
      '--verify-windows',
    ]);
    expect(resolveCiArgsForMode('auto', 'linux')).toEqual(['--verify']);
    expect(resolveCiArgsForMode('auto', 'macos')).toEqual(['--verify-macos']);
    expect(resolveCiArgsForMode('scripts', 'windows')).toEqual([
      '--only',
      'test:scripts',
    ]);
    expect(resolveCiArgsForMode('only:lint:platform', 'linux')).toEqual([
      '--only',
      'lint:platform',
    ]);
  });

  test('工具链基线解析、探测输出解析与版本差距判定', () => {
    const expected = parseExpectedToolchain(
      { packageManager: 'bun@1.4.5', engines: { node: '>=22.18.0' } },
      '24\n',
    );
    expect(expected).toEqual({
      bunVersion: '1.4.5',
      minNodeMajor: 22,
      minNodeMinor: 18,
      nvmrcMajor: 24,
    });

    const probeOk = parseProbeOutput(
      'windows',
      [
        'HOME_DIR=C:\\Users\\Demo',
        'BUN_VER=1.4.5',
        'NODE_VER=v24.22.3',
        'GIT_VER=git version 2.55.0.windows.3',
        'HAS_TAR=1',
      ].join('\r\n'),
    );
    expect(checkRemoteToolchain(probeOk, expected)).toEqual({
      ok: true,
      errors: [],
      warnings: [],
    });

    const probeOldNode = {
      ...probeOk,
      nodeVersion: 'v18.19.1',
      bunVersion: '1.3.14',
    };
    const checked = checkRemoteToolchain(probeOldNode, expected);
    expect(checked.ok).toBe(false);
    expect(checked.errors.some((e) => e.includes('低于仓库要求'))).toBe(true);
    expect(checked.warnings.some((w) => w.includes('bun'))).toBe(true);
  });

  test('默认远端目录、PowerShell UTF-16LE 编码及跨 OS 预备/执行脚本生成', () => {
    expect(
      resolveDefaultRemoteDir('windows', 'C:\\Users\\Demo\\', 'demo-repo'),
    ).toBe('C:/Users/Demo/.cache/remote-ci/demo-repo');
    expect(resolveDefaultRemoteDir('linux', '/home/demo/', 'demo-repo')).toBe(
      '/home/demo/.cache/remote-ci/demo-repo',
    );

    const encoded = encodePowerShellCommand('Write-Output "ok"');
    expect(Buffer.from(encoded, 'base64').toString('utf16le')).toBe(
      'Write-Output "ok"',
    );

    const winPrep = buildWindowsPrepScript(
      'C:/Users/Demo/.cache/remote-ci/r',
      false,
    );
    expect(winPrep).toContain('"node_modules", ".turbo", "target"');
    const winRun = buildWindowsRunScript(
      'C:/Users/Demo/.cache/remote-ci/r',
      ['--verify-windows'],
      false,
    );
    expect(winRun).toContain('$env:USERPROFILE\\.cargo\\bin');
    expect(winRun).toContain('Get-Command perl');
    expect(winRun).toContain('$env:PATH = "$env:PATH;$gitUsrBin"');
    expect(winRun).toContain('bun install --frozen-lockfile');
    expect(winRun).toContain("bun scripts/ci.ts '--verify-windows'");
    expect(winRun).toContain('$LASTEXITCODE');

    const posixPrep = buildPosixPrepScript(
      '/home/demo/.cache/remote-ci/r',
      false,
    );
    expect(posixPrep).toContain(
      '! -name node_modules ! -name .turbo ! -name target',
    );
    const posixRun = buildPosixRunScript(
      '/home/demo/.cache/remote-ci/r',
      ['--verify'],
      true,
    );
    expect(posixRun).toContain('$HOME/.cargo/bin');
    expect(posixRun).not.toContain('bun install --frozen-lockfile');
    expect(posixRun).toContain("bun scripts/ci.ts '--verify'");
    expect(posixPrep).toContain("mkdir -p -- '/home/demo/.cache/remote-ci/r'");
    expect(posixRun).toContain("cd -- '/home/demo/.cache/remote-ci/r'");
  });

  test('R10-B08: 拦截 PowerShell Unicode 弯引号、only:<step> 非法注入、尾反斜杠与前导连字符', () => {
    expect(quotePsLiteral('a’b‘c')).toBe("'a’’b‘‘c'");
    expect(() =>
      parseRemoteArgs(['--host', 'win', '--mode', 'only:lint’; id'], {}),
    ).toThrow(/--mode/);
    expect(() =>
      parseRemoteArgs(['--host', 'win', '--mode', 'only:--verify'], {}),
    ).toThrow(/--mode/);
    for (const badDir of [
      'C:/tmp/a’; id',
      'C:/tmp/a” & id',
      'C:\\tmp\\evil\\',
      '  -evil-flag',
      '.',
      './',
      '/.',
      'C:/.',
      'C:.',
      'C:rel',
      '//server/share',
      'C:/tmp/[a-z]*',
      'C:/...',
      'C:/.. /a',
      'C:/tmp/dir.',
      'C:/tmp/a\tb',
      'C:/Windows',
      '/etc',
      '/Users/alice',
    ]) {
      expect(
        () => parseRemoteArgs(['--host', 'win', '--remote-dir', badDir], {}),
        badDir,
      ).toThrow(/--remote-dir/);
    }
    // R12-B09: 按目标 OS 严格绑定路径风味, 阻断跨 OS 路径错配
    expect(() => buildPosixPrepScript('C:/Users/foo/ci', true)).toThrow(
      /--remote-dir/,
    );
    expect(() => buildWindowsPrepScript('/tmp/foo/ci', true)).toThrow(
      /--remote-dir/,
    );
  });
});

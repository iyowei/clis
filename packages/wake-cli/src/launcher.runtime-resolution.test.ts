/**
 * `bin/wake`、`bin/wake.cmd`、`bin/wake.mjs` 运行时解析与路径防劫持单测。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  isEntry,
  isSupportedNodeVersion,
  pickRuntime,
  resolvePosixExecutables,
  resolveWin32Executables,
} from '../bin/wake.mjs';

describe('wake 启动器纯函数运行时挑选', () => {
  test('Node 最低版本门槛 (>= 22.18.0)', () => {
    expect(isSupportedNodeVersion('v22.18.0')).toBe(true);
    expect(isSupportedNodeVersion('24.1.0')).toBe(true);
    expect(isSupportedNodeVersion('v22.17.9')).toBe(false);
    expect(isSupportedNodeVersion('v20.11.0')).toBe(false);
    expect(isSupportedNodeVersion(null)).toBe(false);
  });

  test('POSIX 仅解析绝对 PATH 目录且跳过相对与重复项', () => {
    const existing = new Set(['/usr/local/bin/bun', '/usr/bin/node']);
    expect(
      resolvePosixExecutables(
        'bun',
        '.:/usr/local/bin::/usr/local/bin:/usr/bin',
        (p) => existing.has(p),
      ),
    ).toEqual(['/usr/local/bin/bun']);
  });

  test('Win32 严格校验盘符/UNC 绝对目录与可执行后缀', () => {
    const existing = new Set([
      'C:\\Program Files\\bun\\bun.exe',
      '\\\\srv\\tools\\node.exe',
    ]);
    expect(
      resolveWin32Executables(
        'bun',
        '/usr/bin;.;C:\\Program Files\\bun;C:\\Program Files\\bun',
        (p) => existing.has(p),
      ),
    ).toEqual(['C:\\Program Files\\bun\\bun.exe']);
  });

  test('pickRuntime 优先选择可用 Bun, 其次合格 Node', () => {
    const files = new Set(['/bad/bun', '/good/bun', '/sys/node']);
    const picked = pickRuntime({
      platform: 'linux',
      pathEnv: '/bad:/good:/sys',
      fileProbe: (p) => files.has(p),
      probe: (cmd) => cmd === '/good/bun' || cmd === '/sys/node',
    });
    expect(picked).toBe('/good/bun');

    const nodeFallback = pickRuntime({
      platform: 'linux',
      pathEnv: '/sys',
      fileProbe: (p) => files.has(p),
      probe: (cmd) => cmd === '/sys/node',
    });
    expect(nodeFallback).toBe('/sys/node');
  });

  test('isEntry 匹配当前入口脚本 URL', () => {
    expect(
      isEntry(
        '/repo/packages/wake-cli/bin/wake.mjs',
        'file:///repo/packages/wake-cli/bin/wake.mjs',
        'linux',
      ),
    ).toBe(true);
    expect(
      isEntry(
        '/repo/other.mjs',
        'file:///repo/packages/wake-cli/bin/wake.mjs',
        'linux',
      ),
    ).toBe(false);
    expect(
      isEntry('C:\\Repo\\wake.mjs', 'file:///c:/repo/wake.mjs', 'win32'),
    ).toBe(true);
    expect(
      isEntry('C:\\Repo\\wake.mjs', 'file:///c:/repo/wake.mjs', 'linux'),
    ).toBe(false);
  });
});

const ROOT = join(import.meta.dir, '..');
const readLauncher = (rel: string) => readFileSync(join(ROOT, rel), 'utf8');

describe('wake 三入口安全形态与 POSIX 防劫持实跑', () => {
  test('bin/wake、bin/wake.cmd、bin/wake.mjs 具备 40 跳软链上限、绝对 PATH 扫描与 bunfig 隔离', () => {
    const sh = readLauncher('bin/wake');
    expect(sh).toContain('find_abs_exec');
    expect(sh).toContain('-gt 40');
    expect(sh).toContain('CDPATH=');
    expect(sh).toContain('CLIS_BUN_ISOLATED=1');
    expect(sh).toContain('bunfig.toml');
    expect(sh).toContain('set -- -- "$@"');
    expect(sh).not.toContain('command -v');

    const cmd = readLauncher('bin/wake.cmd');
    expect(cmd).toContain('set "RUNNER=%%~$PATH:I"');
    expect(cmd).toContain('--no-env-file');
    expect(cmd).toContain(
      'if defined IS_BUN "%RUNNER%" "--config=%BUNFIG%" --no-env-file "%ENTRY%" -- %*',
    );
    expect(cmd).not.toContain('if "%~1"');

    const mjs = readLauncher('bin/wake.mjs');
    expect(mjs).toContain('resolveWin32Executables');
    expect(mjs).toContain('resolvePosixExecutables');
    expect(mjs).toContain('CLIS_BUN_ISOLATED');
    expect(mjs).toContain('bunArgs');
  }, 60_000);

  test('bin/wake 在 PATH=":$PATH" 与 PATH=".:$PATH" 下绝不执行 cwd 中的恶意 ./bun 且拦截软链死循环', () => {
    if (process.platform === 'win32') return;
    const dir = mkdtempSync(join(tmpdir(), 'wake-probe-'));
    const evil = join(dir, 'bun');
    writeFileSync(evil, '#!/bin/sh\necho CWD_HIJACKED\nexit 99\n');
    chmodSync(evil, 0o755);
    try {
      for (const badPath of [
        `:${process.env.PATH ?? ''}`,
        `.:${process.env.PATH ?? ''}`,
      ]) {
        const res = spawnSync(
          '/bin/sh',
          [join(ROOT, 'bin', 'wake'), '--version'],
          {
            cwd: dir,
            env: { ...process.env, PATH: badPath },
            encoding: 'utf8',
            stdio: ['ignore', 'pipe', 'pipe'],
            timeout: 20_000,
          },
        );
        expect(res.status, res.stderr).toBe(0);
        expect(res.stdout).not.toContain('CWD_HIJACKED');
      }

      const loopA = join(dir, 'loop-a');
      const loopB = join(dir, 'loop-b');
      symlinkSync(loopB, loopA);
      symlinkSync(loopA, loopB);
      const loopRes = spawnSync(
        '/bin/sh',
        ['-c', readLauncher('bin/wake'), loopA, '--version'],
        {
          cwd: dir,
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(loopRes.status).toBe(1);
      expect(loopRes.stderr).toContain('40');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 60_000);
});

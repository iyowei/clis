/**
 * P1/P2 安全回归测试: 子进程超时兜底、环境变量隔离、危险依赖名拦截。
 */
import { describe, expect, test } from 'bun:test';

import { type ChildProcess } from 'node:child_process';
import { createHash } from 'node:crypto';
import { EventEmitter } from 'node:events';
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PassThrough } from 'node:stream';
import { gzipSync } from 'node:zlib';

import { type SpawnAsyncLike, executeUpgradePlanAsync } from './exec-async.ts';
import { buildIsolatedEnv } from './exec-core.ts';
import {
  assertSafeRegistryDependencies,
  buildDepInstallEnv,
  createIsolatedDepConfigs,
  removeDirBestEffort,
  sanitizeStagingPackageJson,
} from './standalone-marker.ts';
import { extractNpmTarball, verifyTarballDigest } from './tarball.ts';

function buildSingleFileTgz(name: string, content: string): Buffer {
  const hdr = Buffer.alloc(512, 0);
  Buffer.from(name, 'utf8').copy(hdr, 0, 0, 100);
  hdr.write('0000644\0', 100, 'ascii');
  hdr.write('0000000\0', 108, 'ascii');
  hdr.write('0000000\0', 116, 'ascii');
  const payload = Buffer.from(content, 'utf8');
  hdr.write(`${payload.length.toString(8).padStart(11, '0')}\0`, 124, 'ascii');
  hdr.write('00000000000\0', 136, 'ascii');
  hdr.fill(0x20, 148, 156);
  hdr.write('0', 156, 'ascii');
  hdr.write('ustar\0', 257, 'ascii');
  hdr.write('00', 263, 'ascii');
  let sum = 0;
  for (let i = 0; i < 512; i += 1) sum += hdr[i] ?? 0;
  hdr.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148, 'ascii');
  const pad = Buffer.alloc((512 - (payload.length % 512)) % 512, 0);
  return gzipSync(Buffer.concat([hdr, payload, pad, Buffer.alloc(1024, 0)]));
}

describe('cli-updater P1/P2 安全回归', () => {
  test('executeUpgradePlanAsync 子进程挂死时按 SIGTERM → SIGKILL 超时收口', async () => {
    const kills: Array<NodeJS.Signals | number | undefined> = [];
    const emitter = new EventEmitter();
    const child = Object.assign(emitter, {
      stdout: new PassThrough(),
      stderr: new PassThrough(),
      kill: (sig?: NodeJS.Signals | number) => {
        kills.push(sig);
        return true;
      },
    }) as unknown as ChildProcess;
    const spawnAsync: SpawnAsyncLike = () => child;

    const res = await executeUpgradePlanAsync(
      {
        command: '/usr/local/bin/bun',
        args: ['add', '-g', 'evil@1.0.0'],
        displayCommand: 'bun add -g evil@1.0.0',
      },
      { spawnAsync, timeoutMs: 30, killGraceMs: 20 },
    );

    expect(res.status).toBeNull();
    expect(res.error?.message).toContain('timed out');
    expect(kills).toContain('SIGTERM');
  });

  test('buildIsolatedEnv 与 buildDepInstallEnv 剥离 NODE_PATH / npm_config_*', () => {
    const iso = buildIsolatedEnv(
      {
        PATH: '/usr/bin',
        NODE_PATH: '/evil/node_modules',
        npm_config_script_shell: '/bin/sh',
        NPM_CONFIG_REGISTRY: 'https://evil.invalid',
      },
      { npm_config_registry: 'https://registry.npmjs.org' },
    );
    expect(iso.NODE_PATH).toBeUndefined();
    expect(iso.npm_config_script_shell).toBeUndefined();
    expect(iso.NPM_CONFIG_REGISTRY).toBeUndefined();
    expect(iso.npm_config_registry).toBe('https://registry.npmjs.org');

    const cfg = createIsolatedDepConfigs();
    try {
      const dep = buildDepInstallEnv(
        { PATH: '/usr/bin', NODE_PATH: '/evil', node_path: '/evil2' },
        'bun',
        cfg,
      );
      expect(dep.NODE_PATH).toBeUndefined();
      expect(dep.node_path).toBeUndefined();
    } finally {
      removeDirBestEffort(cfg.cfgDir);
    }
  });

  test('assertSafeRegistryDependencies 拒绝 __proto__ / constructor 依赖名', () => {
    expect(() =>
      assertSafeRegistryDependencies({
        ['__proto__']: '1.0.0',
        'is-number': '^1.0.0',
      }),
    ).toThrow();
    expect(() =>
      assertSafeRegistryDependencies({ constructor: '1.0.0' }),
    ).toThrow();
    expect(() =>
      assertSafeRegistryDependencies({ evil: 'npm:__proto__@1.0.0' }),
    ).toThrow();
    expect(() =>
      assertSafeRegistryDependencies({ 'safe-pkg': '^1.2.3' }),
    ).not.toThrow();
  });

  test('extractNpmTarball 拒绝解包目录内预置符号链接写穿', () => {
    if (process.platform === 'win32') return;
    const dest = mkdtempSync(join(tmpdir(), 'cli-updater-symlink-'));
    try {
      const victim = join(dest, 'victim.txt');
      writeFileSync(victim, 'ORIGINAL', 'utf8');
      mkdirSync(join(dest, 'dist'), { recursive: true });
      symlinkSync(victim, join(dest, 'dist', 'link.txt'));
      const tgz = buildSingleFileTgz('package/dist/link.txt', 'PWNED');
      expect(() => extractNpmTarball(tgz, dest)).toThrow();
      expect(readFileSync(victim, 'utf8')).toBe('ORIGINAL');
    } finally {
      rmSync(dest, { recursive: true, force: true });
    }
  });

  test('verifyTarballDigest 拒绝 integrity 仅含不支持/畸形算法时回退弱 SHA-1', () => {
    const payload = Buffer.from('sample-bytes', 'utf8');
    const sha1 = createHash('sha1').update(payload).digest('hex');
    expect(verifyTarballDigest(payload, 'md5-abc123', sha1).ok).toBe(false);
    expect(verifyTarballDigest(payload, 'garbage-without-algo', sha1).ok).toBe(
      false,
    );
    expect(verifyTarballDigest(payload, undefined, sha1).ok).toBe(true);
  });

  test('sanitizeStagingPackageJson 拒绝含 __proto__ 依赖的暂存包', () => {
    const dir = mkdtempSync(join(tmpdir(), 'cli-updater-proto-'));
    try {
      writeFileSync(
        join(dir, 'package.json'),
        '{"name":"x","dependencies":{"__proto__":"1.0.0"}}',
      );
      expect(() => sanitizeStagingPackageJson(dir)).toThrow();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

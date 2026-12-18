/**
 * db-state P1/P2 安全回归测试: 软链拒绝读取/复制、glob 线性匹配、终端净化、锁字段与索引校验。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { sanitizeDisplayField } from './display-sanitize.ts';
import { preserveRegularDistSecrets } from './dist-secrets.ts';
import { formatEphemeralCredentialsCard } from './ephemeral-creds.ts';
import { readRegularTextFile, withFileLock } from './fs-guard.ts';
import { readGlobalIndex } from './global-index.ts';
import { validateInstanceLockV2 } from './lock-validate.ts';
import { matchSshHostPatterns } from './ssh-config.ts';

describe('db-state P1/P2 安全回归', () => {
  test('readRegularTextFile 拒绝符号链接读取', () => {
    const dir = mkdtempSync(join(tmpdir(), 'db-state-sym-'));
    try {
      const victim = join(dir, 'victim.txt');
      writeFileSync(victim, 'secret', 'utf8');
      const link = join(dir, 'link.txt');
      symlinkSync(victim, link);
      expect(() => readRegularTextFile(link)).toThrow();
      expect(readRegularTextFile(victim)).toBe('secret');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('matchSshHostPatterns 线性匹配防 ReDoS', () => {
    const pattern = `*a${'*a'.repeat(60)}b`;
    const host = 'a'.repeat(8000);
    const start = performance.now();
    expect(matchSshHostPatterns(host, [pattern])).toBe(false);
    expect(performance.now() - start).toBeLessThan(200);
  });

  test('sanitizeDisplayField 与凭据卡片剥离 ANSI/OSC/BiDi 控制序列', () => {
    const esc = String.fromCharCode(0x1b);
    expect(
      sanitizeDisplayField(`${esc}]52;c;cHdu${String.fromCharCode(7)}safe`),
    ).toBe('safe');
    const lines = formatEphemeralCredentialsCard(
      {
        notice: `note${esc}[31mred`,
        reason: 'initial',
        system: { root: { user: 'root', password: 'p@ss' } },
        apps: [
          {
            id: `app${String.fromCharCode(0x202e)}evil`,
            user: 'u',
            password: 'p',
            uris: [`redis://u:p@h${esc}]0;x${String.fromCharCode(7)}`],
          },
        ],
        cleanupHint: 'clean',
      },
      { locale: 'en' },
    ).join('\n');
    expect(lines.includes(esc)).toBe(false);
    expect(lines.includes(String.fromCharCode(0x202e))).toBe(false);
  });

  test('validateInstanceLockV2 拒绝控制字符字段与超量 targets', () => {
    const base = {
      schemaVersion: 2 as const,
      tool: 'codd' as const,
      mode: 'compose',
      name: 'demo',
      stackPrefix: 'demo',
      fingerprint: 'abcdef12',
      targets: [
        {
          kind: 'podman',
          nodeName: 'n',
          os: 'linux',
          host: '127.0.0.1',
          bindIp: '127.0.0.1',
          networkMode: 'bridge',
          port: 27017,
          hostPort: 27017,
          bundleDirName: 'b',
          stackDir: '/s',
          backupDir: '/b',
        },
      ],
      updatedAt: new Date().toISOString(),
      rootUsername: 'root',
      backupUsername: 'backup',
      primaryAppDb: 'app',
      provisionedApps: [],
    };
    expect(() =>
      validateInstanceLockV2(
        { ...base, name: `bad${String.fromCharCode(0x1b)}name` },
        'codd',
        'lock.json',
      ),
    ).toThrow();
    expect(validateInstanceLockV2(base, 'codd', 'lock.json').name).toBe('demo');
    const tooMany = {
      ...base,
      targets: Array.from({ length: 33 }, () => base.targets[0]),
    };
    expect(() =>
      validateInstanceLockV2(tooMany, 'codd', 'lock.json'),
    ).toThrow();
  });

  test('readGlobalIndex 拒绝非法 entry 与 __proto__ 键', () => {
    const dir = mkdtempSync(join(tmpdir(), 'db-state-idx-'));
    try {
      const idx = join(dir, 'index.json');
      writeFileSync(
        idx,
        JSON.stringify({
          schemaVersion: 1,
          tool: 'codd',
          updatedAt: 'x',
          entries: { a: null },
        }),
      );
      expect(() => readGlobalIndex(idx, 'codd')).toThrow();
      writeFileSync(
        idx,
        '{"schemaVersion":1,"tool":"codd","updatedAt":"x","entries":{"__proto__":{"fingerprint":"a","tool":"codd","name":"n","mode":"m","storage":"global-only","manifestPath":null,"lockPath":"/l","endpoints":[],"updatedAt":"t"}}}',
      );
      expect(() => readGlobalIndex(idx, 'codd')).toThrow();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('preserveRegularDistSecrets 拒绝符号链接目标并保留 0600 权限', () => {
    const dir = mkdtempSync(join(tmpdir(), 'db-state-dist-'));
    try {
      const backup = join(dir, 'backup');
      const target = join(dir, 'target');
      mkdirSync(backup, { recursive: true });
      mkdirSync(target, { recursive: true });
      writeFileSync(join(backup, '.env.secrets'), 'SECRET=1\n', {
        mode: 0o600,
      });
      const victim = join(dir, 'victim.txt');
      writeFileSync(victim, 'ORIGINAL', 'utf8');
      symlinkSync(victim, join(target, '.env.secrets'));
      expect(() =>
        preserveRegularDistSecrets(backup, target, ['.env.secrets'], []),
      ).toThrow();
      expect(readFileSync(victim, 'utf8')).toBe('ORIGINAL');

      rmSync(join(target, '.env.secrets'));
      const preserved: string[] = [];
      preserveRegularDistSecrets(backup, target, ['.env.secrets'], preserved);
      expect(preserved).toEqual(['.env.secrets']);
      expect(readFileSync(join(target, '.env.secrets'), 'utf8')).toBe(
        'SECRET=1\n',
      );
      if (process.platform !== 'win32') {
        expect(statSync(join(target, '.env.secrets')).mode % 512).toBe(0o600);
      }
      expect(lstatSync(join(target, '.env.secrets')).isSymbolicLink()).toBe(
        false,
      );
      chmodSync(victim, 0o644);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('withFileLock 对超大 lock 文件 fail-closed 拒绝回收', () => {
    const dir = mkdtempSync(join(tmpdir(), 'db-state-lock-'));
    try {
      const target = join(dir, 'state.json');
      writeFileSync(target, '{}', 'utf8');
      writeFileSync(
        `${target}.lock`,
        `pid=9999999\ntoken=abc\n${'x'.repeat(70 * 1024)}`,
        'utf8',
      );
      const attempt = () => withFileLock(target, () => 'ok');
      expect(attempt).toThrow();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

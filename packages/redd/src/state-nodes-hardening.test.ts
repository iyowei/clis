import { afterEach, describe, expect, test } from 'bun:test';

import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  ALNUM_RE,
  ConfigError,
  DNS_LABEL_RE,
  DNS_SUBDOMAIN_RE,
  type DeployManifest,
  assertSafeStateDir,
  assertSafeStateFile,
  joinRawUncollapsed,
  readInstanceLock,
  readManifestFileText,
  removeDirBestEffort,
  validateManifest,
  withStateLock,
  writeSecretFile,
} from './index.ts';
import { planReddCredentials } from './state-plan.ts';
import {
  checkAllowedKeys,
  checkAlnum,
  checkDnsLabel,
  checkFiniteRange,
  checkIntRange,
  checkK8sResourceName,
  checkPattern,
  hasPathTraversal,
} from './validate-primitives.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-sn-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    removeDirBestEffort(tmpDirs.pop()!);
  }
}, 15_000);

const hasCjk = (s: string): boolean => /[\u4E00-\u9FFF]/.test(s);
const lockNoop = (): string => 'nope';

describe('state.ts & lock-file security hardening', () => {
  test('rejects invalid/sensitive/corrupt locks and prevents constructor/__proto__ prototype pollution in planReddCredentials', () => {
    const dir = makeTmp();
    const sfDefault = join(dir, 'default.lock.json');
    writeFileSync(
      sfDefault,
      JSON.stringify({
        schemaVersion: 2,
        tool: 'redd',
        mode: 'single',
        name: 'x',
        stackPrefix: 'redis',
        fingerprint: 'aabbccddeeff',
        persistence: 'memory-only',
        targets: [],
        adminUsername: 'default',
        backupUsername: 'backup',
        probeUsername: 'probe',
        replUsername: 'repl',
        sentinelUsername: 'sentinel',
        provisionedApps: [],
        updatedAt: '2026-12-08T00:00:00.000Z',
      }),
    );
    expect(() => readInstanceLock(sfDefault, 'en')).toThrow(ConfigError);

    const sfSensitive = join(dir, 'sensitive.lock.json');
    writeFileSync(
      sfSensitive,
      JSON.stringify({
        schemaVersion: 2,
        tool: 'redd',
        mode: 'single',
        name: 'x',
        stackPrefix: 'redis',
        fingerprint: 'aabbccddeeff',
        persistence: 'memory-only',
        targets: [],
        adminUsername: 'admin',
        adminPassword: 'leaked',
        backupUsername: 'backup',
        probeUsername: 'probe',
        replUsername: 'repl',
        sentinelUsername: 'sentinel',
        provisionedApps: [],
        updatedAt: '2026-12-08T00:00:00.000Z',
      }),
    );
    expect(() => readInstanceLock(sfSensitive, 'en')).toThrow(ConfigError);

    const plan = planReddCredentials({
      prevLock: null,
      manifest: {
        mode: 'single',
        name: 'x',
        apps: [
          { name: 'constructor', user: 'cuser' },
          { name: '__proto__', user: 'puser' },
        ],
      },
      rotate: 'none',
      newFingerprint: false,
      locale: 'en',
    });
    expect(typeof plan.generatedAppPasswords.constructor).toBe('string');
    expect(plan.generatedAppPasswords.constructor).toMatch(/^[a-f0-9]{24}$/);
    expect(Object.hasOwn(plan.generatedAppPasswords, '__proto__')).toBe(true);
    expect(plan.generatedAppPasswords.__proto__).toMatch(/^[a-f0-9]{24}$/);

    const sfCorrupt = join(dir, 'corrupt.lock.json');
    writeFileSync(sfCorrupt, '{broken');
    let corruptErr: unknown;
    try {
      readInstanceLock(sfCorrupt, 'en');
    } catch (err) {
      corruptErr = err;
    }
    expect(corruptErr).toBeInstanceOf(ConfigError);
    expect(hasCjk((corruptErr as Error).message)).toBe(false);

    const sfArr = join(dir, 'arr.lock.json');
    writeFileSync(sfArr, '[]');
    expect(() => readInstanceLock(sfArr, 'en')).toThrow(ConfigError);
  });

  test('withStateLock guards symlinked parent/leaf, reclaims stale empty & .reclaim locks, and fails closed on live .reclaim', () => {
    const dir = makeTmp();
    const sf = join(dir, 's.state.json');

    expect(() => withStateLock('', lockNoop, 'en')).toThrow(ConfigError);
    expect(() =>
      withStateLock('\\\\?\\C:\\evil\\s.json', lockNoop, 'en'),
    ).toThrow(ConfigError);

    // Stale 0-byte lock (> 2s old) is reclaimed cleanly
    const lockPath = `${sf}.lock`;
    writeFileSync(lockPath, '');
    const past = new Date(Date.now() - 10_000);
    utimesSync(lockPath, past, past);
    expect(withStateLock(sf, () => 'reclaimed-empty', 'en')).toBe(
      'reclaimed-empty',
    );

    // Stale dead-PID lock + stale dead-PID .reclaim lock are both reclaimed
    writeFileSync(
      lockPath,
      'pid=999999\ntoken=1111222233334444\ncreatedAt=2025-01-01T00:00:00.000Z\n',
    );
    writeFileSync(
      `${lockPath}.reclaim`,
      'pid=999998\ntoken=5555666677778888\ncreatedAt=2025-01-01T00:00:00.000Z\n',
    );
    expect(withStateLock(sf, () => 'reclaimed-both', 'en')).toBe(
      'reclaimed-both',
    );

    // Live .reclaim lock blocks reclaim (fail closed)
    writeFileSync(
      lockPath,
      'pid=999999\ntoken=1111222233334444\ncreatedAt=2025-01-01T00:00:00.000Z\n',
    );
    writeFileSync(
      `${lockPath}.reclaim`,
      `pid=${process.pid}\ntoken=9999aaaabbbbcccc\ncreatedAt=${new Date().toISOString()}\n`,
    );
    expect(() => withStateLock(sf, lockNoop, 'en')).toThrow(ConfigError);
    rmSync(`${lockPath}.reclaim`, { force: true });
    rmSync(lockPath, { force: true });

    // Non-empty unparseable lock fails closed
    writeFileSync(lockPath, 'corrupt-lock-content\n');
    expect(() => withStateLock(sf, lockNoop, 'en')).toThrow(ConfigError);
    rmSync(lockPath, { force: true });

    // Directory lock fails closed
    mkdirSync(lockPath);
    expect(() => withStateLock(sf, lockNoop, 'en')).toThrow(ConfigError);
    rmSync(lockPath, { recursive: true, force: true });

    if (process.platform !== 'win32') {
      const real = join(dir, 'real');
      mkdirSync(real);
      const sym = join(dir, 'sym');
      symlinkSync(real, sym);
      expect(() => withStateLock(join(sym, 'x.json'), lockNoop, 'en')).toThrow(
        ConfigError,
      );
      expect(() =>
        writeSecretFile(join(sym, 'secret.txt'), 'a', 0o600, 'en'),
      ).toThrow(ConfigError);
    }
  });
});

describe('state-guard.ts edge paths & readManifestFileText hardening', () => {
  test('validates empty/NUL/trailing-sep/relative paths, joinRawUncollapsed, removeDirBestEffort, and readManifestFileText', () => {
    expect(() => assertSafeStateDir('', 'en')).toThrow(ConfigError);
    expect(() => assertSafeStateDir('   ', 'en')).toThrow(ConfigError);
    expect(() => assertSafeStateDir('/tmp/a\0b', 'en')).toThrow(ConfigError);
    expect(() => assertSafeStateFile('', 'en')).toThrow(ConfigError);
    expect(() => assertSafeStateFile('/tmp/a\0b', 'en')).toThrow(ConfigError);
    expect(() => assertSafeStateFile('/tmp/dir/', 'en')).toThrow(ConfigError);
    expect(() => assertSafeStateFile('/tmp/..', 'en')).toThrow(ConfigError);

    const dir = makeTmp();
    assertSafeStateDir('relative-sub-nonexistent', 'en');
    assertSafeStateFile(join(dir, 'sub/../leaf.json'), 'en');

    expect(joinRawUncollapsed('\\\\srv\\share', '\\sub', 'win32')).toBe(
      '\\\\srv\\share\\sub',
    );
    expect(joinRawUncollapsed('', 'rel', 'win32')).toBe('rel');
    expect(joinRawUncollapsed('C:\\base\\', 'sub', 'win32')).toBe(
      'C:\\base\\sub',
    );
    expect(joinRawUncollapsed('/', 'sub', 'linux')).toBe('/sub');
    expect(joinRawUncollapsed('', 'sub', 'linux')).toBe('sub');
    expect(joinRawUncollapsed('/base', '/abs', 'linux')).toBe('/abs');

    expect(() => readManifestFileText(join(dir, 'missing.json'), 'en')).toThrow(
      ConfigError,
    );
    expect(() => readManifestFileText(dir, 'en')).toThrow(ConfigError);
    const okManifest = join(dir, 'ok.json');
    writeFileSync(okManifest, '{"ok":true}');
    expect(readManifestFileText(okManifest, 'en')).toBe('{"ok":true}');

    if (process.platform !== 'win32') {
      const outside = join(dir, 'outside');
      const locked = join(dir, 'locked');
      mkdirSync(outside);
      mkdirSync(join(locked, 'ro'), { recursive: true });
      writeFileSync(join(outside, 'keep.txt'), 'safe');
      writeFileSync(join(locked, 'ro', 'file.txt'), 'del');
      symlinkSync(outside, join(locked, 'ro', 'link'));
      chmodSync(join(locked, 'ro'), 0o500);
      removeDirBestEffort(locked);
      expect(existsSync(locked)).toBe(false);
      expect(readFileSync(join(outside, 'keep.txt'), 'utf8')).toBe('safe');
    }
  });
});

describe('validate-nodes.ts & validate-primitives.ts hardening', () => {
  test('rejects dotdot/dash node name/host/podmanBin, bad counts, duplicates, and covers k8s nodes & warnings', () => {
    const baseSingle = (node: Record<string, unknown>): DeployManifest =>
      ({
        mode: 'single',
        name: 'demo',
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [node],
      }) as unknown as DeployManifest;

    const badNodes: Array<Record<string, unknown>> = [
      { name: '..', os: 'linux', backupDir: '/var/backups/redd' },
      { name: 'a..b', os: 'linux', backupDir: '/var/backups/redd' },
      { host: '-evil', os: 'linux', backupDir: '/var/backups/redd' },
      { podmanBin: '-rf', os: 'linux', backupDir: '/var/backups/redd' },
      { podmanBin: '.', os: 'linux', backupDir: '/var/backups/redd' },
      {
        podmanBin: '/opt/./podman',
        os: 'linux',
        backupDir: '/var/backups/redd',
      },
      { os: 'freebsd', backupDir: '/var/backups/redd' },
      { os: 'windows', backupDir: '/var/backups/redd' },
      { os: 'linux', backupDir: '/etc/bad' },
      { os: 'linux', backupDir: '/var/backups/redd', stackDir: '/proc/x' },
      { os: 'linux', backupDir: '/var/backups/redd', sshTarget: 123 },
    ];
    for (const bad of badNodes) {
      expect(() => validateManifest(baseSingle(bad), 'en')).toThrow(
        ConfigError,
      );
    }

    // bindIp=0.0.0.0 warnings in bridge and host modes
    const wBridge = validateManifest(
      baseSingle({
        os: 'linux',
        bindIp: '0.0.0.0',
        backupDir: '/var/backups/redd',
      }),
      'en',
    );
    expect(wBridge.some((w) => w.includes('0.0.0.0'))).toBe(true);
    const wHost = validateManifest(
      {
        ...baseSingle({
          os: 'linux',
          bindIp: '0.0.0.0',
          backupDir: '/var/backups/redd',
        }),
        networkMode: 'host',
      },
      'en',
    );
    expect(wHost.some((w) => w.includes('networkMode=host'))).toBe(true);

    // k8s optional nodes array validation
    expect(
      validateManifest(
        {
          mode: 'k8s-single',
          name: 'kdemo',
          apps: [{ name: 'api', user: 'apiuser' }],
          nodes: [
            {
              name: 'k1',
              os: 'linux',
              bindIp: '10.0.0.1',
              host: 'k1.local',
              backupDir: '/var/backups/redd',
            },
          ],
        },
        'en',
      ),
    ).toEqual([]);
    expect(() =>
      validateManifest(
        {
          mode: 'k8s-single',
          name: 'kdemo',
          apps: [{ name: 'api', user: 'apiuser' }],
          nodes: 'not-array' as never,
        },
        'en',
      ),
    ).toThrow(ConfigError);

    // Sentinel node count, duplicate name/bindIp/identical, and macOS bindIp warning
    expect(() =>
      validateManifest(
        {
          mode: 'sentinel',
          name: 'ha',
          apps: [{ name: 'api', user: 'apiuser' }],
          nodes: [{ os: 'linux', bindIp: '10.0.0.1', backupDir: '/var/b' }],
        },
        'en',
      ),
    ).toThrow(ConfigError);
    expect(() =>
      validateManifest(
        {
          mode: 'sentinel',
          name: 'ha',
          apps: [{ name: 'api', user: 'apiuser' }],
          nodes: [
            {
              name: 'n1',
              os: 'linux',
              bindIp: '10.0.0.1',
              backupDir: '/var/b',
            },
            {
              name: 'n1',
              os: 'linux',
              bindIp: '10.0.0.2',
              backupDir: '/var/b',
            },
            {
              name: 'n3',
              os: 'linux',
              bindIp: '10.0.0.3',
              backupDir: '/var/b',
            },
          ],
        },
        'en',
      ),
    ).toThrow(ConfigError);
    const macSentWarn = validateManifest(
      {
        mode: 'sentinel',
        name: 'ha',
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [
          {
            name: 'n1',
            os: 'macos',
            bindIp: '10.0.0.1',
            backupDir: '/Users/ops/b',
          },
          {
            name: 'n2',
            os: 'linux',
            bindIp: '10.0.0.2',
            backupDir: '/var/b',
          },
          {
            name: 'n3',
            os: 'linux',
            bindIp: '10.0.0.3',
            backupDir: '/var/b',
          },
        ],
      },
      'en',
    );
    expect(macSentWarn.some((w) => w.includes('gvproxy'))).toBe(true);
  });

  test('validate-primitives guards traversal, unknown keys, alnum, safe int ranges, and k8s names', () => {
    expect(hasPathTraversal('a\\..\\b')).toBe(true);
    expect(hasPathTraversal('a/b')).toBe(false);
    expect(() =>
      checkAllowedKeys({ extra: 1 }, new Set(['ok']), 'test', 'en'),
    ).toThrow(ConfigError);
    expect(checkAlnum('Abc123', 'pwd', ALNUM_RE, 'en')).toBe('Abc123');
    expect(() => checkAlnum('CHANGE_ME', 'pwd', ALNUM_RE, 'en')).toThrow(
      ConfigError,
    );
    expect(() => checkIntRange(1e20, 1, 1e21, 'n', 'en')).toThrow(ConfigError);
    expect(() => checkIntRange(0, 1, 10, 'n', 'en')).toThrow(ConfigError);
    expect(() => checkFiniteRange(Number.NaN, 1, 10, 'f', 'en')).toThrow(
      ConfigError,
    );
    expect(() =>
      checkPattern('a..b', /^[a-z.]+$/, 'p', {
        forbidDotDot: true,
        locale: 'en',
      }),
    ).toThrow(ConfigError);
    expect(() =>
      checkDnsLabel('Bad_Label', 'lbl', 32, DNS_LABEL_RE, 'en'),
    ).toThrow(ConfigError);
    expect(() =>
      checkK8sResourceName(123, 'sc', DNS_SUBDOMAIN_RE, 'en'),
    ).toThrow(ConfigError);
    expect(() =>
      checkK8sResourceName('INVALID_NAME', 'sc', DNS_SUBDOMAIN_RE, 'en'),
    ).toThrow(ConfigError);
  });
});

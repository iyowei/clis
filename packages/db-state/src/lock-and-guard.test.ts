/**
 * `@iyowei/db-state` 安全守卫、伴生锁 v2、文件锁与一次性凭据卡片单测。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  type CoddInstanceLockV2,
  DbStateError,
  type ReddInstanceLockV2,
  assertNoSensitiveKeys,
  assertSafeStateDir,
  assertSafeStateFile,
  buildCleanupDistHint,
  buildEphemeralNotice,
  deriveCompanionLockPath,
  deriveGlobalOnlyLockPath,
  detectManifestPlaintextSecrets,
  diffCoddApps,
  diffReddApps,
  formatEphemeralCredentialsCard,
  formatManifestPlaintextWarning,
  joinRawUncollapsed,
  readInstanceLock,
  withFileLock,
  writeFileAtomic,
  writeInstanceLock,
} from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'db-state-lock-'): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('sensitive-guard: 物理无敏红线与清单明文扫描', () => {
  test('允许安全元数据键 (secretName / usesExternalSecret), 拦截所有敏感键与凭据字面量', () => {
    expect(() =>
      assertNoSensitiveKeys(
        {
          schemaVersion: 2,
          secretName: 'mongo-shared-secret',
          usesExternalSecret: false,
          targets: [{ kind: 'k8s', secretName: 'ext-sec' }],
        },
        'test.lock.json',
      ),
    ).not.toThrow();

    expect(() =>
      assertNoSensitiveKeys({ rootPassword: 'abc' }, 'test.lock.json'),
    ).toThrow(DbStateError);
    expect(() =>
      assertNoSensitiveKeys({ nested: { keyFile: 'AAAA' } }, 'test.lock.json'),
    ).toThrow(DbStateError);
    expect(() =>
      assertNoSensitiveKeys(
        { note: 'mongodb://user:pass123@10.0.0.1:27117/app' },
        'test.lock.json',
      ),
    ).toThrow(DbStateError);
    expect(() =>
      assertNoSensitiveKeys(
        { acl: 'user app on >abcdef123456 ~*' },
        'test.lock.json',
      ),
    ).toThrow(DbStateError);
    expect(() =>
      assertNoSensitiveKeys(
        { line: 'MONGO_APP_PASSWORD=abc' },
        'test.lock.json',
      ),
    ).toThrow(DbStateError);
    expect(() =>
      assertNoSensitiveKeys({ note: 'leaked-deadbeef1234' }, 'test.lock.json', {
        extraForbiddenValues: ['deadbeef1234'],
      }),
    ).toThrow(DbStateError);
  });

  test('detectManifestPlaintextSecrets 精确列出显式密码与 keyFile 路径', () => {
    expect(
      detectManifestPlaintextSecrets({
        auth: { rootUsername: 'root' },
        apps: [{ db: 'orders', user: 'ordersu' }],
      }),
    ).toEqual([]);

    const hits = detectManifestPlaintextSecrets({
      auth: {
        rootPassword: 'secret1',
        keyFile: 'base64data',
        sentinelPassword: 's3',
      },
      apps: [
        { db: 'a', user: 'au' },
        { db: 'b', user: 'bu', password: 'pw2' },
      ],
    });
    expect(hits).toEqual([
      'auth.rootPassword',
      'auth.keyFile',
      'auth.sentinelPassword',
      'apps[1].password',
    ]);
    expect(formatManifestPlaintextWarning(hits, 'en')).toContain(
      'apps[1].password',
    );
    expect(formatManifestPlaintextWarning(hits, 'zh')).toContain(
      '.env.secrets',
    );
  });
});

describe('lock-file: 伴生锁 v2 读写、路径推导与业务账号 diff', () => {
  test('deriveCompanionLockPath 与 deriveGlobalOnlyLockPath 支持 POSIX 与 Windows', () => {
    expect(deriveCompanionLockPath('/infra/mongodb-shared.json', 'linux')).toBe(
      '/infra/mongodb-shared.lock.json',
    );
    expect(deriveCompanionLockPath('/infra/redis.JSON', 'darwin')).toBe(
      '/infra/redis.lock.json',
    );
    expect(
      deriveCompanionLockPath('C:\\infra\\redis-shared.json', 'win32'),
    ).toBe('C:\\infra\\redis-shared.lock.json');
    expect(
      deriveGlobalOnlyLockPath(
        '/home/ops/.local/state/codd',
        'a1b2c3d4e5f6',
        'linux',
      ),
    ).toBe('/home/ops/.local/state/codd/instances/a1b2c3d4e5f6.lock.json');
    expect(
      deriveGlobalOnlyLockPath(
        'C:\\Users\\ops\\state',
        'a1b2c3d4e5f6',
        'win32',
      ),
    ).toBe('C:\\Users\\ops\\state\\instances\\a1b2c3d4e5f6.lock.json');
  });

  test('读写 codd/redd 伴生锁 (0644) 并拒绝被篡改或含敏感字段的锁', () => {
    const dir = makeTmp();
    const coddLockPath = join(dir, 'mongodb-shared.lock.json');
    const coddLock: CoddInstanceLockV2 = {
      schemaVersion: 2,
      tool: 'codd',
      mode: 'single',
      name: 'shared',
      stackPrefix: 'mongo',
      fingerprint: 'a1b2c3d4e5f6',
      targets: [
        {
          kind: 'podman',
          nodeName: 'main',
          os: 'linux',
          sshTarget: 'ops@10.0.0.10',
          host: '10.0.0.10',
          bindIp: '10.0.0.10',
          networkMode: 'bridge',
          port: 27117,
          hostPort: 27117,
          bundleDirName: 'mongo-shared-a1b2c3d4e5f6',
          stackDir: '/home/ops/srv/stacks/mongo-shared-a1b2c3d4e5f6',
          backupDir: '/home/ops/srv/backups/mongo-shared-a1b2c3d4e5f6',
        },
      ],
      updatedAt: '2026-12-08T00:00:00.000Z',
      rootUsername: 'root',
      backupUsername: 'backup',
      primaryAppDb: 'orders',
      provisionedApps: [{ db: 'orders', user: 'ordersu' }],
    };

    expect(
      readInstanceLock<CoddInstanceLockV2>(coddLockPath, 'codd'),
    ).toBeNull();
    writeInstanceLock(coddLockPath, coddLock, {
      forbiddenSecrets: ['supersecret999'],
    });
    const loaded = readInstanceLock<CoddInstanceLockV2>(coddLockPath, 'codd');
    expect(loaded).toEqual(coddLock);
    if (process.platform !== 'win32') {
      const mode = statSync(coddLockPath).mode % 0o1000;
      expect(mode).toBe(0o644);
    }

    expect(() => readInstanceLock(coddLockPath, 'redd')).toThrow(DbStateError);

    const badPath = join(dir, 'bad.lock.json');
    writeFileSync(
      badPath,
      JSON.stringify({ ...coddLock, rootPassword: 'leak' }),
    );
    expect(() => readInstanceLock(badPath, 'codd')).toThrow(DbStateError);

    const diff = diffCoddApps(coddLock, [
      { db: 'orders', user: 'orders_v2' },
      { db: 'billing', user: 'billu' },
    ]);
    expect(diff.added).toEqual([{ db: 'billing', user: 'billu' }]);
    expect(diff.userChanged).toEqual([
      { db: 'orders', prevUser: 'ordersu', nextUser: 'orders_v2' },
    ]);
    expect(diff.primaryMissing).toBe(false);

    const primaryGone = diffCoddApps(coddLock, [
      { db: 'billing', user: 'billu' },
    ]);
    expect(primaryGone.primaryMissing).toBe(true);
    expect(primaryGone.removed).toEqual([{ db: 'orders', user: 'ordersu' }]);
  });

  test('diffReddApps 精确识别新增、删除与 ACL 变更 (user / keyPrefix / readOnly)', () => {
    const prev: ReddInstanceLockV2 = {
      schemaVersion: 2,
      tool: 'redd',
      mode: 'single',
      name: 'shared',
      stackPrefix: 'redis',
      fingerprint: '112233445566',
      targets: [],
      updatedAt: '2026-12-08T00:00:00.000Z',
      persistence: 'hybrid',
      adminUsername: 'admin',
      backupUsername: 'backup',
      probeUsername: 'probe',
      replUsername: 'repl',
      sentinelUsername: 'sentinel',
      provisionedApps: [
        { name: 'web', user: 'webu', keyPrefix: 'web:' },
        { name: 'old', user: 'oldu' },
      ],
    };
    const diff = diffReddApps(prev, [
      { name: 'web', user: 'webu', keyPrefix: 'web:', readOnly: true },
      { name: 'worker', user: 'workeru' },
    ]);
    expect(diff.added).toEqual([{ name: 'worker', user: 'workeru' }]);
    expect(diff.removed).toEqual([{ name: 'old', user: 'oldu' }]);
    expect(diff.aclChanged.length).toBe(1);
    expect(diff.aclChanged[0]!.name).toBe('web');
  });
});

describe('redd subscribeChannels: 伴生锁校验与 diff', () => {
  const makeBaseReddLock = (): ReddInstanceLockV2 => ({
    schemaVersion: 2,
    tool: 'redd',
    mode: 'single',
    name: 'shared',
    stackPrefix: 'redis',
    fingerprint: '112233445566',
    targets: [],
    updatedAt: '2026-12-15T00:00:00.000Z',
    persistence: 'memory-only',
    adminUsername: 'admin',
    backupUsername: 'backup',
    probeUsername: 'probe',
    replUsername: 'repl',
    sentinelUsername: 'sentinel',
    provisionedApps: [
      { name: 'web', user: 'webu', keyPrefix: 'web:' },
      { name: 'old', user: 'oldu' },
    ],
  });

  test('diffReddApps 识别 subscribeChannels 增删并忽略顺序置换', () => {
    const prev = makeBaseReddLock();
    const subAdded = diffReddApps(prev, [
      {
        name: 'web',
        user: 'webu',
        keyPrefix: 'web:',
        subscribeChannels: ['users:auth:revoked'],
      },
      { name: 'old', user: 'oldu' },
    ]);
    expect(subAdded.aclChanged.map((c) => c.name)).toEqual(['web']);

    const prevWithSubs: ReddInstanceLockV2 = {
      ...prev,
      provisionedApps: [
        {
          name: 'web',
          user: 'webu',
          keyPrefix: 'web:',
          subscribeChannels: ['users:auth:revoked', 'sys:events'],
        },
        { name: 'old', user: 'oldu' },
      ],
    };
    const subReordered = diffReddApps(prevWithSubs, [
      {
        name: 'web',
        user: 'webu',
        keyPrefix: 'web:',
        subscribeChannels: ['sys:events', 'users:auth:revoked'],
      },
      { name: 'old', user: 'oldu' },
    ]);
    expect(subReordered.aclChanged).toEqual([]);
  });

  test('validateInstanceLockV2 持久化并严格校验 redd subscribeChannels 禁止通配符与注入', () => {
    const dir = makeTmp();
    const lockPath = join(dir, 'redis-sub.lock.json');
    const validLock: ReddInstanceLockV2 = {
      ...makeBaseReddLock(),
      provisionedApps: [
        {
          name: 'links',
          user: 'links',
          keyPrefix: 'links',
          subscribeChannels: ['users:auth:revoked'],
        },
      ],
    };
    writeInstanceLock(lockPath, validLock);
    const loaded = readInstanceLock<ReddInstanceLockV2>(lockPath, 'redd');
    expect(loaded?.provisionedApps[0]?.subscribeChannels).toEqual([
      'users:auth:revoked',
    ]);

    for (const bad of [
      ['users:*'],
      ['users:auth:revoked +@all'],
      ['__sentinel__:hello'],
      ['users:auth:revoked', 'users:auth:revoked'],
    ]) {
      expect(() =>
        writeInstanceLock(join(dir, 'bad.lock.json'), {
          ...validLock,
          provisionedApps: [
            {
              name: 'links',
              user: 'links',
              keyPrefix: 'links',
              subscribeChannels: bad,
            },
          ],
        }),
      ).toThrow(DbStateError);
    }
  });
});

describe('fs-guard & ephemeral-creds: 锁/原子写/软链守卫与一次性卡片', () => {
  test('writeFileAtomic、withFileLock 与路径安全守卫', () => {
    const dir = makeTmp();
    const target = join(dir, 'data.json');
    assertSafeStateDir(dir);
    assertSafeStateFile(target);
    const out = withFileLock(target, () => {
      writeFileAtomic(target, '{"ok":true}\r\n', 0o600);
      return readFileSync(target, 'utf8');
    });
    expect(out).toBe('{"ok":true}\n');
    expect(existsSync(`${target}.lock`)).toBe(false);
    expect(joinRawUncollapsed('C:', 'sub', 'win32')).toBe('C:sub');
    expect(() => assertSafeStateDir('C:sub', 'en', 'win32')).toThrow(
      DbStateError,
    );
  });

  test('formatEphemeralCredentialsCard 渲染系统/业务凭据、URI 与清理提示', () => {
    const lines = formatEphemeralCredentialsCard(
      {
        notice: buildEphemeralNotice('en'),
        reason: 'initial',
        system: { root: { user: 'root', password: 'pw1' } },
        keyFile: 'KF123',
        apps: [
          {
            id: 'orders',
            user: 'ordersu',
            password: 'pw2',
            uris: ['mongodb://ordersu:pw2@127.0.0.1:27117/orders'],
          },
        ],
        cleanupHint: buildCleanupDistHint('en'),
      },
      { locale: 'en' },
    );
    const joined = lines.join('\n');
    expect(joined).toContain('ONE-TIME CREDENTIALS');
    expect(joined).toContain('password=pw1');
    expect(joined).toContain('keyFile: KF123');
    expect(joined).toContain('mongodb://ordersu:pw2@127.0.0.1:27117/orders');
    expect(joined).toContain('dist/');
  });
});

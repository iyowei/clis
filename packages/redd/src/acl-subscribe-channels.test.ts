import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { formatAclSubscribeSelector, formatAppAclRuleSuffix } from './acl.ts';
import { generateBundle } from './generate.ts';
import { readInstanceLock } from './state.ts';
import { ConfigError, type DeployManifest } from './types.ts';
import {
  MAX_SUBSCRIBE_CHANNELS,
  validateAppInput,
  validateManifest,
} from './validate.ts';

const tmpDirs: string[] = [];

const makeWorkDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-subchan-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    const dir = tmpDirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

const baseManifest = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'single',
  name: 'shared',
  port: 25317,
  persistence: 'memory-only',
  hardware: { cpuCores: 1, memoryGb: 2, diskGb: 20, workload: 'cache' },
  apps: [
    {
      name: 'links',
      user: 'links',
      keyPrefix: 'links',
      subscribeChannels: ['users:auth:revoked'],
    },
    { name: 'users', user: 'users', keyPrefix: 'users' },
  ],
  nodes: [{ os: 'macos', bindIp: '127.0.0.1', backupDir: '/srv/backups/r' }],
  ...overrides,
});

describe('ACL subscribeChannels formatting & strict validation', () => {
  test('formatAclSubscribeSelector & formatAppAclRuleSuffix render least-privilege Redis 8 ACL selectors', () => {
    expect(formatAclSubscribeSelector()).toBe('');
    expect(formatAclSubscribeSelector([])).toBe('');
    expect(formatAclSubscribeSelector(['users:auth:revoked'])).toBe(
      '(+subscribe +unsubscribe &users:auth:revoked)',
    );
    expect(
      formatAclSubscribeSelector(['users:auth:revoked', 'sys:cache:purge']),
    ).toBe('(+subscribe +unsubscribe &users:auth:revoked &sys:cache:purge)');

    expect(
      formatAppAclRuleSuffix({
        name: 'links',
        user: 'links',
        keyPrefix: 'links',
        subscribeChannels: ['users:auth:revoked'],
      }),
    ).toBe(
      'resetkeys ~links* resetchannels &links* +@all -@dangerous -@admin (+subscribe +unsubscribe &users:auth:revoked)',
    );

    expect(
      formatAppAclRuleSuffix({
        name: 'reader',
        user: 'reader',
        keyPrefix: 'reader:',
        readOnly: true,
        subscribeChannels: ['users:auth:revoked'],
      }),
    ).toBe(
      'resetkeys ~reader:* resetchannels &reader:* +@read +@connection +ping +echo +select +hello -@dangerous -@admin (+subscribe +unsubscribe &users:auth:revoked)',
    );

    expect(
      formatAppAclRuleSuffix({
        name: 'users',
        user: 'users',
        keyPrefix: 'users',
      }),
    ).toBe('resetkeys ~users* resetchannels &users* +@all -@dangerous -@admin');
  });

  test('formatAclSubscribeSelector enforces defense-in-depth validation when called directly', () => {
    for (const bad of [
      [''],
      [' users:auth:revoked'],
      ['users:*'],
      ['users:auth:revoked) +@all ('],
      ['users:auth:revoked\nuser evil on >pass ~* +@all'],
      ['__sentinel__:hello'],
      Array.from(
        { length: MAX_SUBSCRIBE_CHANNELS + 1 },
        (_, idx) => `chan:${idx}`,
      ),
    ]) {
      expect(() => formatAclSubscribeSelector(bad)).toThrow(ConfigError);
      expect(() =>
        formatAppAclRuleSuffix({
          name: 'links',
          user: 'links',
          keyPrefix: 'links',
          subscribeChannels: bad,
        }),
      ).toThrow(ConfigError);
    }
  });

  test('validateAppInput strictly rejects wildcards, whitespace, ACL injection, duplicates, and sentinel channels', () => {
    const valid = validateAppInput(
      {
        name: 'links',
        user: 'links',
        keyPrefix: 'links',
        subscribeChannels: ['users:auth:revoked', 'ops/v1.events-0_a'],
      },
      'en',
    );
    expect(valid).toBeNull();

    // Empty array is allowed (no-op)
    expect(
      validateAppInput(
        { name: 'links', user: 'links', subscribeChannels: [] },
        'en',
      ),
    ).toBeNull();

    const injectionCases: unknown[] = [
      'users:auth:revoked', // non-array
      [''], // empty
      ['*'], // wildcard
      ['users:*'], // trailing wildcard
      ['users:?:revoked'], // single-char glob
      ['users:[a-z]:revoked'], // bracket glob
      ['users:auth:revoked +@all'], // space ACL injection
      ['users:auth:revoked\nuser evil on >pass ~* +@all'], // newline injection
      ['users:auth:revoked\t+publish'], // tab injection
      ['&users:auth:revoked'], // leading &
      ['~*'], // key pattern
      ['(+@all)'], // selector parens
      ['users:auth:revoked)'], // closing paren breakout
      ['users:auth:revoked;id'], // shell metachar
      ['"users:auth:revoked"'], // quotes
      ['__sentinel__:hello'], // sentinel internal channel
      ['a'.repeat(129)], // exceeds 128 chars
      ['users:auth:revoked', 'users:auth:revoked'], // duplicate
      [123], // non-string item
      Array.from(
        { length: MAX_SUBSCRIBE_CHANNELS + 1 },
        (_, idx) => `chan:${idx}`,
      ), // exceeds max items
    ];

    for (const bad of injectionCases) {
      const errEn = validateAppInput(
        {
          name: 'links',
          user: 'links',
          subscribeChannels: bad as string[],
        },
        'en',
      );
      expect(errEn).not.toBeNull();
      // Ensure zero CJK leakage in English locale
      expect(/[\u4e00-\u9fff]/.test(errEn!)).toBe(false);

      const errZh = validateAppInput(
        {
          name: 'links',
          user: 'links',
          subscribeChannels: bad as string[],
        },
        'zh',
      );
      expect(errZh).not.toBeNull();

      expect(() =>
        validateManifest(
          baseManifest({
            apps: [
              {
                name: 'links',
                user: 'links',
                keyPrefix: 'links',
                subscribeChannels: bad as string[],
              },
            ],
          }),
          'en',
        ),
      ).toThrow(ConfigError);
    }
  });
});

describe('generateBundle with subscribeChannels (Podman, lock diff, K8s)', () => {
  test('emits (+subscribe +unsubscribe &<channel>) in users.acl.tmpl, persists in lock, and warns on ACL diff', () => {
    const workDir = makeWorkDir();
    const gState = join(workDir, '.xdg-state');

    // 1. Initial generation without subscribeChannels
    const initialManifest = baseManifest({
      apps: [
        { name: 'links', user: 'links', keyPrefix: 'links' },
        { name: 'users', user: 'users', keyPrefix: 'users' },
      ],
    });
    const r1 = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: initialManifest,
      locale: 'en',
    });
    const acl1 = readFileSync(
      join(r1.bundleDirs[0]!, 'users.acl.tmpl'),
      'utf8',
    );
    expect(acl1).toContain(
      'user links on >__REDD_SECRET_APP_links__ resetkeys ~links* resetchannels &links* +@all -@dangerous -@admin\n',
    );
    expect(acl1).not.toContain('users:auth:revoked');

    // 2. Update adding subscribeChannels -> detects aclChanged, updates users.acl.tmpl and companion lock
    const updatedManifest = baseManifest({
      apps: [
        {
          name: 'links',
          user: 'links',
          keyPrefix: 'links',
          subscribeChannels: ['users:auth:revoked'],
        },
        { name: 'users', user: 'users', keyPrefix: 'users' },
      ],
    });
    const r2 = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: updatedManifest,
      locale: 'en',
    });
    expect(r2.ephemeralCredentials).toBeUndefined();
    expect(r2.warnings.some((w) => w.includes('acl-reload'))).toBe(true);
    expect(r2.nextSteps.join('\n')).toContain('make acl-reload');

    const acl2 = readFileSync(
      join(r2.bundleDirs[0]!, 'users.acl.tmpl'),
      'utf8',
    );
    expect(acl2).toContain(
      'user links on >__REDD_SECRET_APP_links__ resetkeys ~links* resetchannels &links* +@all -@dangerous -@admin (+subscribe +unsubscribe &users:auth:revoked)\n',
    );
    expect(acl2).toContain(
      'user users on >__REDD_SECRET_APP_users__ resetkeys ~users* resetchannels &users* +@all -@dangerous -@admin\n',
    );

    const lock2 = readInstanceLock(r2.lockFile, 'en');
    expect(
      lock2?.provisionedApps.find((a) => a.name === 'links')?.subscribeChannels,
    ).toEqual(['users:auth:revoked']);
    expect(
      lock2?.provisionedApps.find((a) => a.name === 'users')?.subscribeChannels,
    ).toBeUndefined();

    // 3. Idempotent re-run with same subscribeChannels -> no aclChanged warning
    const r3 = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: updatedManifest,
      locale: 'en',
    });
    expect(r3.warnings.some((w) => w.includes('acl-reload'))).toBe(false);
  });

  test('propagates subscribeChannels into K8s create-secret.sh and incremental patch-secret-apps.sh', () => {
    const workDir = makeWorkDir();
    const gState = join(workDir, '.xdg-state');

    const k8sInitial: DeployManifest = {
      mode: 'k8s-single',
      name: 'shared',
      port: 25317,
      persistence: 'memory-only',
      hardware: { cpuCores: 1, memoryGb: 2, diskGb: 20, workload: 'cache' },
      apps: [
        {
          name: 'links',
          user: 'links',
          keyPrefix: 'links',
          subscribeChannels: ['users:auth:revoked'],
        },
      ],
    };

    const r1 = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: k8sInitial,
      locale: 'en',
    });
    const createSecret = readFileSync(
      join(r1.bundleDirs[0]!, 'create-secret.sh'),
      'utf8',
    );
    const b64Match =
      /printf '%s' '([A-Za-z0-9+/=]+)' \| base64 -d > "\$\{TMP_DIR\}\/users\.acl"/.exec(
        createSecret,
      );
    expect(b64Match).not.toBeNull();
    const decodedAcl = Buffer.from(b64Match![1]!, 'base64').toString('utf8');
    expect(decodedAcl).toContain(
      'resetkeys ~links* resetchannels &links* +@all -@dangerous -@admin (+subscribe +unsubscribe &users:auth:revoked)',
    );

    // Incremental app addition includes subscribeChannels in patch-secret-apps.sh
    const r2 = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: {
        ...k8sInitial,
        apps: [
          ...k8sInitial.apps,
          {
            name: 'guide',
            user: 'guide',
            keyPrefix: 'guide',
            subscribeChannels: ['users:auth:revoked'],
          },
        ],
      },
      locale: 'en',
    });
    const patchScript = readFileSync(
      join(r2.bundleDirs[0]!, 'patch-secret-apps.sh'),
      'utf8',
    );
    expect(patchScript).toContain(
      'guide resetkeys ~guide* resetchannels &guide* +@all -@dangerous -@admin (+subscribe +unsubscribe &users:auth:revoked)',
    );
  });
});

import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  buildCleanupDistHint,
  buildEphemeralNotice,
  formatDefaultBackupDir,
  formatEphemeralCredentialsCard,
  matchSshHostPatterns,
  parseSshTargetHints,
  resolveSshConfigUser,
  resolveTargetRemoteUser,
} from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'db-state-ssh-'): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

describe('parseSshTargetHints & matchSshHostPatterns', () => {
  test('extracts explicit user and host alias from ssh targets and commands', () => {
    expect(parseSshTargetHints('alice@10.0.0.11')).toEqual({
      explicitUser: 'alice',
      hostAlias: '10.0.0.11',
    });
    expect(
      parseSshTargetHints('ssh -p 2222 -i ~/.ssh/id_ed25519 bob@mac.local'),
    ).toEqual({
      explicitUser: 'bob',
      hostAlias: 'mac.local',
    });
    expect(parseSshTargetHints('ssh -l deploy -N prod-box')).toEqual({
      explicitUser: 'deploy',
      hostAlias: 'prod-box',
    });
    expect(parseSshTargetHints('woz')).toEqual({
      explicitUser: null,
      hostAlias: 'woz',
    });
    expect(parseSshTargetHints('   ')).toEqual({
      explicitUser: null,
      hostAlias: null,
    });
  });

  test('matches OpenSSH wildcards and negated Host patterns', () => {
    expect(matchSshHostPatterns('woz', ['woz'])).toBe(true);
    expect(matchSshHostPatterns('WOZ', ['woz'])).toBe(true);
    expect(
      matchSshHostPatterns('app-1.prod', ['*.prod', '!bastion.prod']),
    ).toBe(true);
    expect(
      matchSshHostPatterns('bastion.prod', ['*.prod', '!bastion.prod']),
    ).toBe(false);
    expect(matchSshHostPatterns('node2', ['node?'])).toBe(true);
    expect(matchSshHostPatterns('node12', ['node?'])).toBe(false);
  });
});

describe('resolveSshConfigUser & formatDefaultBackupDir', () => {
  test('resolves User via ~/.ssh/config with first-match-wins, Include globs, Match skip, and cycle protection', () => {
    const home = makeTmp();
    const sshDir = join(home, '.ssh');
    const confDir = join(sshDir, 'conf.d');
    mkdirSync(confDir, { recursive: true });

    writeFileSync(
      join(confDir, '10-hosts.conf'),
      [
        '# Cycle back to main config must not infinite-loop',
        'Include ../config',
        'Host woz',
        '  HostName 192.168.1.50',
        '  User iyowei',
        '',
        'Host *.internal !jump.internal',
        '  User=svcops',
        '',
        'Match exec "true"',
        '  User wrong-match-user',
      ].join('\n'),
      'utf8',
    );
    writeFileSync(
      join(sshDir, 'config'),
      [
        'Include conf.d/*.conf',
        '',
        'Host woz',
        '  User should-lose-to-first-match',
        '',
        'Host *',
        '  User default-star',
      ].join('\n'),
      'utf8',
    );

    expect(resolveSshConfigUser('woz', { homeDir: home })).toBe('iyowei');
    expect(resolveSshConfigUser('db.internal', { homeDir: home })).toBe(
      'svcops',
    );
    expect(resolveSshConfigUser('jump.internal', { homeDir: home })).toBe(
      'default-star',
    );
    expect(
      resolveSshConfigUser('unknown', { homeDir: join(home, 'missing') }),
    ).toBeNull();
  });

  test('formatDefaultBackupDir derives accurate macOS, Linux, and Windows paths from SSH target and local env', () => {
    const home = makeTmp();
    mkdirSync(join(home, '.ssh'), { recursive: true });
    writeFileSync(
      join(home, '.ssh', 'config'),
      'Host woz\n  HostName 10.0.0.8\n  User iyowei\n',
      'utf8',
    );

    expect(
      formatDefaultBackupDir({
        tool: 'redd',
        targetOs: 'macos',
        instanceName: 'shared',
        sshTarget: 'woz',
        homeDir: home,
        localPlatform: 'darwin',
        localUser: 'other',
      }),
    ).toBe('/Users/iyowei/srv/backups/redis-shared');

    expect(
      formatDefaultBackupDir({
        tool: 'codd',
        targetOs: 'macos',
        instanceName: 'shared',
        sshTarget: 'woz',
        homeDir: home,
        localPlatform: 'darwin',
        localUser: 'other',
      }),
    ).toBe('/Users/iyowei/srv/backups');

    // Explicit user@ overrides ~/.ssh/config
    expect(
      formatDefaultBackupDir({
        tool: 'redd',
        targetOs: 'linux',
        instanceName: 'cache',
        sshTarget: 'alice@10.0.0.11',
        homeDir: home,
        localPlatform: 'darwin',
        localUser: 'iyowei',
      }),
    ).toBe('/home/alice/srv/backups/redis-cache');

    // Linux root user must not produce /home/root
    expect(
      formatDefaultBackupDir({
        tool: 'redd',
        targetOs: 'linux',
        instanceName: 'shared',
        sshTarget: 'root@10.0.0.11',
        homeDir: home,
      }),
    ).toBe('/var/backups/redd/redis-shared');
    expect(
      formatDefaultBackupDir({
        tool: 'codd',
        targetOs: 'linux',
        instanceName: 'shared',
        sshTarget: 'root@10.0.0.11',
        homeDir: home,
      }),
    ).toBe('/var/backups/mongo');

    // Local macOS without SSH uses local username instead of hardcoded ops
    expect(
      formatDefaultBackupDir({
        tool: 'redd',
        targetOs: 'macos',
        instanceName: 'shared',
        localPlatform: 'darwin',
        localUser: 'iyowei',
      }),
    ).toBe('/Users/iyowei/srv/backups/redis-shared');

    // Cross-OS without SSH falls back cleanly
    expect(
      resolveTargetRemoteUser({
        targetOs: 'linux',
        localPlatform: 'darwin',
        localUser: 'iyowei',
      }),
    ).toEqual({ user: null, source: 'fallback' });
    expect(
      formatDefaultBackupDir({
        tool: 'redd',
        targetOs: 'linux',
        instanceName: 'shared',
        localPlatform: 'darwin',
        localUser: 'iyowei',
      }),
    ).toBe('/var/backups/redd/redis-shared');
    expect(
      formatDefaultBackupDir({
        tool: 'redd',
        targetOs: 'windows',
        instanceName: 'shared',
        sshTarget: 'bob@win-box',
        localPlatform: 'darwin',
        localUser: 'iyowei',
      }),
    ).toBe('C:\\Users\\bob\\redd-backups\\redis-shared');
  });

  test('formatEphemeralCredentialsCard wraps prose cleanly and does not duplicate notice or emit raw ==== bars', () => {
    const notice = buildEphemeralNotice('zh');
    const lines = formatEphemeralCredentialsCard(
      {
        notice,
        reason: 'initial',
        system: {
          admin: { user: 'admin', password: 'pw1' },
          backup: { user: 'backup', password: 'pw2' },
        },
        apps: [
          {
            id: 'links',
            user: 'links',
            password: 'pw3',
            keyPrefix: 'links',
            uris: ['redis://links:pw3@127.0.0.1:25317/0'],
          },
        ],
        cleanupHint: buildCleanupDistHint('zh'),
      },
      { locale: 'zh', maxWidth: 72 },
    );
    const joined = lines.join('\n');
    expect(joined).not.toContain('====');
    // Notice appears only once (no duplicated bottom block)
    expect(joined.split('1Password').length - 1).toBe(1);
    expect(joined).toContain('redis://links:pw3@127.0.0.1:25317/0');
  });
});

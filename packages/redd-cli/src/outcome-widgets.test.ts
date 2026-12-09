import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { buildCleanupDistHint, buildEphemeralNotice } from '@iyowei/db-state';

import {
  displayWidth,
  formatEphemeralCredentialsLines,
  formatNextStepsLines,
  parseNextStepDisplay,
  stripAnsi,
} from './ui/index.ts';

const SRC_CLI = join(
  resolve(dirname(fileURLToPath(import.meta.url)), '..'),
  'src/cli.ts',
);
const CJK_RE = /[\u4e00-\u9fff]/;

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'redd-ow-'): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

describe('outcome-widgets: ephemeral credentials card & next steps', () => {
  test('renders aligned, borderless-copy-safe credentials card without ==== bars or duplicate notice', () => {
    const prevNoColor = process.env.NO_COLOR;
    process.env.NO_COLOR = '1';
    try {
      const zhLines = formatEphemeralCredentialsLines(
        {
          notice: buildEphemeralNotice('zh'),
          reason: 'initial',
          system: {
            admin: { user: 'admin', password: 'pw-admin-123' },
            backup: { user: 'backup', password: 'pw-backup-456' },
            probe: { user: 'probe', password: 'pw-probe-789' },
          },
          apps: [
            {
              id: 'links',
              user: 'links',
              password: 'pw-links-000',
              keyPrefix: 'links',
              uris: [
                'redis://links:pw-links-000@redis:25317/0',
                'redis://links:pw-links-000@127.0.0.1:25317/0',
              ],
            },
          ],
          cleanupHint: buildCleanupDistHint('zh'),
        },
        { locale: 'zh', boxW: 72 },
      );

      const joinedZh = zhLines.join('\n');
      expect(joinedZh).toBe(stripAnsi(joinedZh));
      expect(joinedZh).not.toContain('====');
      expect(joinedZh).not.toContain('[!]');
      expect(joinedZh).toContain('default');
      expect(joinedZh.split('1Password').length - 1).toBe(1);
      // URIs sit on borderless lines for clean triple-click copy
      const uriLine = zhLines.find((l) =>
        l.includes('redis://links:pw-links-000@127.0.0.1:25317/0'),
      );
      expect(uriLine).toBeDefined();
      expect(uriLine!.trim()).toBe(
        'redis://links:pw-links-000@127.0.0.1:25317/0',
      );
      // Notice & cleanup hint lines stay strictly within boxW + 2 indent
      for (const line of zhLines) {
        if (line.includes('redis://')) continue;
        expect(displayWidth(line)).toBeLessThanOrEqual(74);
      }

      const enLines = formatEphemeralCredentialsLines(
        {
          notice: buildEphemeralNotice('en'),
          reason: 'rotate',
          system: {
            admin: { user: 'admin', password: 'pw-adm' },
            backup: { user: 'backup', password: 'pw-b' },
          },
          apps: [
            {
              id: 'api',
              user: 'apiu',
              password: 'pw-a',
              readOnly: true,
              uris: ['redis://apiu:pw-a@127.0.0.1:6479/0'],
            },
          ],
        },
        { locale: 'en', boxW: 64 },
      );
      const joinedEn = enLines.join('\n');
      expect(joinedEn).not.toMatch(CJK_RE);
      expect(joinedEn).toContain('One-Time Credentials');
      expect(joinedEn).toContain("anonymous 'default' is disabled");
      expect(joinedEn).toContain('mode=ro');
    } finally {
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
    }
  });

  test('parses tags, intros, unbroken shell commands, and trailing notes without corrupting $(id -u)', () => {
    const upload = parseNextStepDisplay(
      `[main/single] ssh woz 'mkdir -p ~/srv/stacks/redis-shared-fp' && rsync -av "/tmp/dist/" "woz:~/srv/stacks/redis-shared-fp/"`,
    );
    expect(upload).toEqual({
      tag: 'main/single',
      body: `ssh woz 'mkdir -p ~/srv/stacks/redis-shared-fp' && rsync -av "/tmp/dist/" "woz:~/srv/stacks/redis-shared-fp/"`,
      isCommand: true,
    });

    const start = parseNextStepDisplay(
      `[启动与验证] ssh woz 'cd ~/srv/stacks/redis-shared-fp && make up && make status' (可选: Linux 首次部署前执行 make tune-host)`,
    );
    expect(start).toEqual({
      tag: '启动与验证',
      body: `ssh woz 'cd ~/srv/stacks/redis-shared-fp && make up && make status'`,
      note: '可选: Linux 首次部署前执行 make tune-host',
      isCommand: true,
    });

    const macPlist = parseNextStepDisplay(
      `[macOS 定时备份 (可选)] 在目标 Mac 执行: mkdir -p ~/Library/LaunchAgents && launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/a.plist`,
    );
    expect(macPlist).toEqual({
      tag: 'macOS 定时备份 (可选)',
      intro: '在目标 Mac 执行',
      body: `mkdir -p ~/Library/LaunchAgents && launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/a.plist`,
      isCommand: true,
    });

    const prevNoColor = process.env.NO_COLOR;
    process.env.NO_COLOR = '1';
    try {
      const rendered = formatNextStepsLines(
        'Next Steps',
        [
          `[main/single] ssh woz 'mkdir -p ~/srv/stacks/r' && rsync -av "/a/" "woz:~/srv/stacks/r/"`,
          `[Start & Verify] ssh woz 'cd ~/srv/stacks/r && make up' (optional: run make tune-host on Linux first)`,
        ],
        { locale: 'en', boxW: 70 },
      );
      const text = rendered.join('\n');
      expect(text).not.toMatch(CJK_RE);
      expect(text).toContain('2 steps');
      // Command sits cleanly on its own line without tag or note
      const cmdLine = rendered.find((l) =>
        l.includes("ssh woz 'cd ~/srv/stacks/r && make up'"),
      );
      expect(cmdLine?.trim()).toBe("ssh woz 'cd ~/srv/stacks/r && make up'");
      expect(text).toContain('optional: run make tune-host on Linux first');
    } finally {
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
    }
  });

  test('wizard E2E infers macOS backupDir username from ~/.ssh/config Host alias and renders styled credentials card', () => {
    const home = makeTmp('redd-wiz-ssh-home-');
    const work = makeTmp('redd-wiz-ssh-work-');
    mkdirSync(join(home, '.ssh'), { recursive: true });
    writeFileSync(
      join(home, '.ssh', 'config'),
      'Host woz\n  HostName 10.0.0.8\n  User iyowei\n',
      'utf8',
    );
    const piped = [
      '1', // mode: single
      '', // name: shared
      '16479', // port
      '1', // hw: 1c2g
      '1', // workload: cache
      '1', // persistence: memory-only
      '', // apps: default
      '2', // os: macos
      '', // bindIp: 127.0.0.1
      'woz', // sshTarget -> resolved User iyowei from ~/.ssh/config
      '', // backupDir: accept inferred default (/Users/iyowei/srv/backups/redis-shared)
      'y', // save manifest
      '', // default filename: redis-shared.json
    ].join('\n');
    const env: Record<string, string | undefined> = {
      ...process.env,
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      XDG_CONFIG_HOME: join(home, '.config'),
      NO_COLOR: '1',
      TERM: 'dumb',
      LC_ALL: 'C',
      CI_SKIP_UPDATE_CHECK: '1',
    };
    const res = spawnSync(
      process.execPath,
      [SRC_CLI, 'wizard', '--lang', 'en'],
      {
        cwd: work,
        env,
        encoding: 'utf8',
        input: `${piped}\n`,
        stdio: ['pipe', 'pipe', 'pipe'],
        timeout: 25_000,
      },
    );
    expect(res.status, res.stderr).toBe(0);
    const saved = JSON.parse(
      readFileSync(join(work, 'redis-shared.json'), 'utf8'),
    ) as { nodes: Array<{ backupDir: string; sshTarget?: string }> };
    expect(saved.nodes[0]?.sshTarget).toBe('woz');
    expect(saved.nodes[0]?.backupDir).toBe(
      '/Users/iyowei/srv/backups/redis-shared',
    );
    expect(res.stdout).not.toContain('====');
    expect(res.stdout).toContain('One-Time Credentials');
  }, 35_000);
});

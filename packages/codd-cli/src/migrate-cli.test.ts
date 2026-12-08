/**
 * `@iyowei/codd-cli` `codd migrate` 命令面、参数校验、安全拦截、双语零 CJK、
 * `--json` 输出契约与 Bun/Node 双运行时测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { MigrateError } from '@iyowei/codd';

import { CliArgError, parseCliArgs } from './args.ts';
import {
  type ResolvedMigrateInputs,
  createDropConfirmer,
  mergeMigrateWizardResult,
} from './cli-migrate.ts';
import { parseMigrateArgs } from './migrate-args.ts';
import { displayWidth } from './ui/ansi.ts';
import { PromptCancelledError } from './ui/index.ts';

const PACKAGE_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CLI_SRC = join(PACKAGE_ROOT, 'src/cli.ts');
const BIN_MJS = join(PACKAGE_ROOT, 'bin/codd.mjs');
const CJK_RE = /[\u4e00-\u9fff]/;
const ESC = String.fromCharCode(0x1b);
const ANSI_RE = new RegExp(`${ESC}\\[[0-9;]*m`);

const REAL_NODE_BIN = (() => {
  const probe = spawnSync('node', ['-p', 'process.execPath'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 20_000,
  });
  return probe.status === 0 && probe.stdout.trim() ? probe.stdout.trim() : null;
})();

const tempDirs: string[] = [];
const makeIsolatedEnv = (): Record<string, string | undefined> => {
  const home = mkdtempSync(join(tmpdir(), 'codd-mig-cli-'));
  tempDirs.push(home);
  return {
    ...process.env,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(home, '.config'),
    XDG_DATA_HOME: join(home, '.local', 'share'),
    NO_COLOR: '1',
    TERM: 'dumb',
    LC_ALL: 'C',
    CI_SKIP_UPDATE_CHECK: '1',
  };
};

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
}, 30_000);

describe('codd migrate 参数解析与安全防线', () => {
  test('parseCliArgs 识别首位 migrate 子命令并拦截非首位 migrate', () => {
    const parsed = parseCliArgs([
      'migrate',
      '--from',
      'mongodb://127.0.0.1:27017/huso',
      '--to',
      'deploy.json',
      '--json',
    ]);
    expect(parsed.migrate).toBe(true);
    expect(parsed.json).toBe(true);
    expect(parsed.migrateArgs).toEqual([
      '--from',
      'mongodb://127.0.0.1:27017/huso',
      '--to',
      'deploy.json',
    ]);

    expect(() => parseCliArgs(['--dry-run', 'migrate'])).toThrow(CliArgError);
    expect(parseCliArgs(['--help', 'migrate']).help).toBe(true);
  });

  test('parseMigrateArgs 拒绝命令行明文密码参数与 URI 内联密码, 完整保留含空格集合名', () => {
    for (const bad of [
      ['--from-password', 'secret'],
      ['--to-password=secret'],
      ['--password', 'secret'],
      ['-p', 'secret'],
      ['--from', 'mongodb://alice:secret@127.0.0.1:27017/huso'],
      ['--to', 'mongodb://root:secret@127.0.0.1:27117/admin'],
    ]) {
      expect(() => parseMigrateArgs(bad, 'en')).toThrow(MigrateError);
    }

    const ok = parseMigrateArgs(
      [
        '--from',
        'mongodb://alice@127.0.0.1:27017/huso',
        '--from-ssh',
        'ssh -p 2222 ops@old-host',
        '--to',
        'prod.json',
        '--from-db',
        'huso',
        '--to-db',
        'links',
        '--include',
        'invite codes',
        '--include=deleted items',
        '--exclude',
        'audit logs',
        '--dry-run',
        '--strip-deprecated-index-options',
        '--post-backup',
        '--tools',
        'container',
        '--yes',
      ],
      'en',
    );
    expect(ok.includes).toEqual(['invite codes', 'deleted items']);
    expect(ok.excludes).toEqual(['audit logs']);
    expect(ok.fromSsh).toBe('ssh -p 2222 ops@old-host');
    expect(ok.stripDeprecatedIndexOptions).toBe(true);
    expect(ok.postBackup).toBe(true);
    expect(ok.tools).toBe('container');
    expect(ok.yes).toBe(true);

    // 多 token 带前置短横线的 SSH 参数 (如 "-p 2222 ops@host") 允许解析不误报缺值
    const dashSsh = parseMigrateArgs(
      [
        '--from-ssh',
        '-p 2222 ops@old-host',
        '--to-ssh',
        '-p 2200 ops@new-host',
      ],
      'en',
    );
    expect(dashSsh.fromSsh).toBe('-p 2222 ops@old-host');
    expect(dashSsh.toSsh).toBe('-p 2200 ops@new-host');
  });

  test('parseMigrateArgs 拦截互斥选项组合', () => {
    const conflicts: string[][] = [
      ['--from', 'mongodb://127.0.0.1:27017/a', '--from-archive', './a.gz'],
      ['--from-archive', './a.gz', '--stream'],
      ['--from-archive', './a.gz', '--oplog'],
      ['--from-archive', './a.gz', '--from-ssh', 'ops@host'],
      ['--map', 'a=b', '--from-db', 'a'],
      ['--wizard', '--json'],
      ['--tools', 'invalid'],
    ];
    for (const argv of conflicts) {
      expect(() => parseMigrateArgs(argv, 'en')).toThrow();
    }
  });
});

describe('codd migrate 交互向导与 --drop 取消契约', () => {
  test('mergeMigrateWizardResult 保留 CLI --include / --exclude 过滤参数并清空互斥 --map', () => {
    const base: ResolvedMigrateInputs = {
      maps: ['old=new'],
      includes: ['invite codes', 'user notes'],
      excludes: ['audit logs'],
      dryRun: false,
      stream: false,
      oplog: false,
      drop: false,
      postBackup: false,
    };
    const mergedEmpty = mergeMigrateWizardResult(base, {
      from: 'mongodb://127.0.0.1:27017/huso',
      to: 'mongodb://root@127.0.0.1:27117/admin',
      toUser: 'root',
      fromDb: 'huso',
      toDb: 'links',
      includes: [],
      excludes: [],
      dryRun: true,
      stream: false,
      drop: false,
      postBackup: false,
    });
    expect(mergedEmpty.maps).toEqual([]);
    expect(mergedEmpty.includes).toEqual(['invite codes', 'user notes']);
    expect(mergedEmpty.excludes).toEqual(['audit logs']);

    const mergedNonEmpty = mergeMigrateWizardResult(base, {
      from: 'mongodb://127.0.0.1:27017/huso',
      to: 'mongodb://127.0.0.1:27117/links',
      fromDb: 'huso',
      toDb: 'links',
      includes: ['only_this'],
      excludes: ['skip_this'],
      dryRun: false,
      stream: false,
      drop: false,
      postBackup: false,
    });
    expect(mergedNonEmpty.includes).toEqual(['only_this']);
    expect(mergedNonEmpty.excludes).toEqual(['skip_this']);
  });

  test('交互向导第 2 步从自定义目标 URI 预填用户名与 authSource 并采集目标密码', () => {
    const env = makeIsolatedEnv();
    const wizardModule = pathToFileURL(
      join(PACKAGE_ROOT, 'src/migrate-wizard.ts'),
    ).href;
    const driver = `
      import { runMigrateWizard } from ${JSON.stringify(wizardModule)};
      const res = await runMigrateWizard(
        {
          workDir: process.env.HOME,
          localDir: process.env.HOME,
          globalDir: process.env.HOME,
          globalStateDir: process.env.HOME + '/state',
          globalIndexFile: process.env.HOME + '/state/index.json',
          peerStateDir: null,
          globalOnly: false,
          scope: 'local',
        },
        'en',
      );
      process.stdout.write('__WIZ_JSON__:' + JSON.stringify(res) + '\\n');
    `;
    const stdinLines = [
      '1', // sourceType: live URI
      'mongodb://srcuser@127.0.0.1:27017/huso?authSource=admin', // from URI with explicit authSource
      '', // fromSsh: direct
      '', // fromUser: accept inferred srcuser
      'SrcPass#1', // fromPassword
      '', // fromAuthSource: accept inferred admin (not huso)
      'mongodb://targetadmin@127.0.0.1:27117/admin?authSource=customauth', // target URI
      '', // toSsh: direct
      '', // toUser: accept inferred targetadmin
      'DstPass#2', // toPassword
      '', // toAuthSource: accept inferred customauth
      '', // fromDb: accept inferred huso
      'links', // toDb
      'y', // dryRun
      'n', // stream
      'n', // drop
    ].join('\n');
    const res = spawnSync('bun', ['-e', driver], {
      input: `${stdinLines}\n`,
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(res.status, res.stderr).toBe(0);
    const marker = '__WIZ_JSON__:';
    const line = res.stdout.split('\n').find((l) => l.startsWith(marker));
    expect(line, res.stdout).toBeDefined();
    const wiz = JSON.parse(line!.slice(marker.length)) as {
      fromUser?: string;
      fromPassword?: string;
      fromAuthSource?: string;
      toUser?: string;
      toPassword?: string;
      toAuthSource?: string;
      fromDb: string;
      toDb: string;
    };
    expect(wiz.fromUser).toBe('srcuser');
    expect(wiz.fromPassword).toBe('SrcPass#1');
    expect(wiz.fromAuthSource).toBe('admin');
    expect(wiz.toUser).toBe('targetadmin');
    expect(wiz.toPassword).toBe('DstPass#2');
    expect(wiz.toAuthSource).toBe('customauth');
    expect(wiz.fromDb).toBe('huso');
    expect(wiz.toDb).toBe('links');
  }, 30_000);

  test('交互向导提前关闭 stdin (EOF) 返回 130, --drop 二次确认捕获 PromptCancelledError 转 CANCELLED', async () => {
    const env = makeIsolatedEnv();
    const res = spawnSync('bun', [CLI_SRC, 'migrate', '-i', '--lang', 'en'], {
      input: '',
      encoding: 'utf8',
      env,
      timeout: 20_000,
    });
    expect(res.status).toBe(130);
    expect(CJK_RE.test(res.stderr)).toBe(false);

    const confirmer = createDropConfirmer(
      false,
      false,
      'en',
      async () => {
        throw new PromptCancelledError('Ctrl+C');
      },
      true,
    );
    let caught: unknown;
    try {
      await confirmer({ links: ['users'] });
    } catch (e) {
      caught = e;
    }
    expect(caught).toBeInstanceOf(MigrateError);
    expect((caught as MigrateError).code).toBe('CANCELLED');
  }, 30_000);
});

describe('codd migrate CLI 端到端契约 (帮助/双语/JSON/脱敏/Node 兼容)', () => {
  test('migrate --help 中英文 <= 80 显示列、NO_COLOR 零 ANSI、--lang en 零 CJK 且 --json 输出合法载荷', () => {
    const env = makeIsolatedEnv();
    for (const loc of ['en', 'zh'] as const) {
      const res = spawnSync(
        'bun',
        [CLI_SRC, 'migrate', '--help', '--lang', loc],
        {
          encoding: 'utf8',
          env,
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(res.status, res.stderr).toBe(0);
      expect(res.stderr.trim()).toBe('');
      expect(ANSI_RE.test(res.stdout)).toBe(false);
      if (loc === 'en') {
        expect(CJK_RE.test(res.stdout)).toBe(false);
      }
      for (const line of res.stdout.split('\n')) {
        if (/^\s+https?:\/\//.test(line)) continue;
        expect(displayWidth(line), line).toBeLessThanOrEqual(80);
      }
    }

    const jsonHelp = spawnSync(
      'bun',
      [CLI_SRC, 'migrate', '--help', '--lang', 'en', '--json'],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(jsonHelp.status).toBe(0);
    const parsed = JSON.parse(jsonHelp.stdout) as { ok: boolean; help: string };
    expect(parsed.ok).toBe(true);
    expect(parsed.help).toContain('--from-archive');
    expect(CJK_RE.test(parsed.help)).toBe(false);
  }, 30_000);

  test('内联密码与系统库错误在 --json --lang en 下输出脱敏结构化错误至 stderr 且零 CJK', () => {
    const env = makeIsolatedEnv();
    const leakSecret = 'MySuperSecretPwd999';

    const inlineErr = spawnSync(
      'bun',
      [
        CLI_SRC,
        'migrate',
        '--from',
        `mongodb://alice:${leakSecret}@127.0.0.1:27017/huso`,
        '--to',
        'mongodb://127.0.0.1:27117/links',
        '--lang',
        'en',
        '--json',
      ],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(inlineErr.status).toBe(1);
    expect(inlineErr.stdout.trim()).toBe('');
    expect(inlineErr.stderr).not.toContain(leakSecret);
    expect(inlineErr.stderr).toContain('[**REDACTED**]');
    expect(CJK_RE.test(inlineErr.stderr)).toBe(false);
    const errPayload = JSON.parse(inlineErr.stderr) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(errPayload.ok).toBe(false);
    expect(errPayload.error.code).toBe('INSECURE_URI');

    // 系统库拦截在 --json 下返回 SYSTEM_DB_FORBIDDEN
    const sysErr = spawnSync(
      'bun',
      [
        CLI_SRC,
        'migrate',
        '--from',
        'mongodb://127.0.0.1:27017/admin',
        '--to',
        'mongodb://127.0.0.1:27117/links',
        '--lang',
        'en',
        '--json',
      ],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(sysErr.status).toBe(1);
    const sysPayload = JSON.parse(sysErr.stderr) as {
      ok: boolean;
      error: { code: string };
    };
    expect(sysPayload.error.code).toBe('SYSTEM_DB_FORBIDDEN');
  }, 30_000);

  test.skipIf(REAL_NODE_BIN === null)(
    '经 bin/codd.mjs 在 Node.js 产物下运行 codd migrate --help --json 零异常',
    () => {
      const env = makeIsolatedEnv();
      const res = spawnSync(
        REAL_NODE_BIN!,
        [BIN_MJS, 'migrate', '--help', '--lang', 'en', '--json'],
        {
          encoding: 'utf8',
          env,
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(res.status, res.stderr).toBe(0);
      const parsed = JSON.parse(res.stdout) as { ok: boolean; help: string };
      expect(parsed.ok).toBe(true);
      expect(parsed.help).toContain('codd migrate');
    },
    30_000,
  );
});

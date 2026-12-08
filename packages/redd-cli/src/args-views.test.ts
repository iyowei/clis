import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { ConfigError, type GenerateResult } from '@iyowei/redd';

import { CliArgError, parseCliArgs } from './args.ts';
import {
  exportSchemaAndSample,
  printBundleOutcome,
  printUsage,
} from './cli-views.ts';
import { detectRawJson } from './cli.ts';
import { setReddLocale } from './i18n.ts';
import { displayWidth } from './ui/ansi.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SRC_CLI = join(PKG_ROOT, 'src/cli.ts');
const SRC_CLI_URL = pathToFileURL(SRC_CLI).href;
const ANSI_RE = new RegExp(`${String.fromCharCode(0x1b)}\\[[0-9;]*m`);

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'redd-av-test-'): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const buildIsolatedEnv = (home: string): Record<string, string | undefined> => {
  const clean: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (k === 'CLIS_LANG' || k.endsWith('_LANG')) continue;
    clean[k] = v;
  }
  return {
    ...clean,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(home, '.config'),
    NO_COLOR: '1',
    TERM: 'dumb',
    LC_ALL: 'C',
    COLUMNS: '80',
    CI_SKIP_UPDATE_CHECK: '1',
  };
};

const runSrcCli = (
  args: string[],
  opts: { cwd?: string; home: string; input?: string },
) =>
  spawnSync(process.execPath, [SRC_CLI, ...args], {
    cwd: opts.cwd ?? PKG_ROOT,
    env: buildIsolatedEnv(opts.home),
    encoding: 'utf8',
    input: opts.input,
    stdio:
      opts.input !== undefined
        ? ['pipe', 'pipe', 'pipe']
        : ['ignore', 'pipe', 'pipe'],
    timeout: 20_000,
  });

describe('parseCliArgs full matrix & detectRawJson', () => {
  test('parses inline = flags, rotate precedence, leading/trailing --lang, and subcommand passthrough', () => {
    const inline = parseCliArgs(
      [
        '--config=prod.json',
        '--out=bundle',
        '--lang=en',
        '--rotate',
        '--rotate-all',
        '--new-fingerprint',
      ],
      'zh',
    );
    expect(inline.manifestPath).toBe('prod.json');
    expect(inline.outDir).toBe('bundle');
    expect(inline.lang).toBe('en');
    expect(inline.rotate).toBe('all');
    expect(inline.newFingerprint).toBe(true);

    const rotateOnly = parseCliArgs(['--rotate', 'prod.json'], 'en');
    expect(rotateOnly.rotate).toBe('apps');
    const keepAll = parseCliArgs(['--rotate-all', '--rotate'], 'en');
    expect(keepAll.rotate).toBe('all');

    const leadLang = parseCliArgs(['--lang', 'en', 'update', '--check'], 'zh');
    expect(leadLang.update).toBe(true);
    expect(leadLang.lang).toBe('en');
    expect(leadLang.updateArgs).toEqual(['--check']);

    const uninst = parseCliArgs(
      ['--lang=zh', 'uninstall', '--dry-run', '--json'],
      'en',
    );
    expect(uninst.uninstall).toBe(true);
    expect(uninst.json).toBe(true);
    expect(uninst.uninstallArgs).toEqual(['--dry-run']);

    const sysLang = parseCliArgs(['--lang', 'system', '-V'], 'zh', 'en');
    expect(sysLang.version).toBe(true);
    expect(sysLang.lang).toBe('system');

    const helpSub = parseCliArgs(['--help', 'update'], 'en');
    expect(helpSub.help).toBe(true);
  });

  test('does not treat --json after -- as a flag when preceded by a value flag', () => {
    const upd = parseCliArgs(['update', '--pm', '--', '--json'], 'en');
    expect(upd.update).toBe(true);
    expect(upd.json).toBe(false);
    expect(upd.updateArgs).toEqual(['--pm', '--', '--json']);

    const updMissing = parseCliArgs(['update', '--pm', '--json'], 'en');
    expect(updMissing.json).toBe(true);
    expect(updMissing.updateArgs).toEqual(['--pm', '--json']);

    const vf = new Set(['-c', '--config', '-o', '--out']);
    expect(detectRawJson(['-c', '--', '--json'], vf)).toBe(false);
    expect(detectRawJson(['-c', '--json'], vf)).toBe(true);
    expect(detectRawJson(['-c', 'a.json', '--', '--json'], vf)).toBe(false);
    expect(detectRawJson(['--json'], vf)).toBe(true);
  });

  test('rejects missing inline/flag values, invalid --lang, non-leading subcommands, and exclusive conflicts', () => {
    const invalidCases: string[][] = [
      ['--config='],
      ['--out='],
      ['--lang='],
      ['--lang'],
      ['--lang', 'fr'],
      ['--lang=fr'],
      ['-o'],
      ['-o', '--dry-run'],
      ['--dry-run', 'update'],
      ['--dry-run', 'uninstall'],
      ['--dry-run', 'lang'],
      ['--rotate', 'update', '--help'],
      ['init', 'prod.json'],
      ['--', '   '],
    ];
    for (const argv of invalidCases) {
      expect(() => parseCliArgs(argv, 'en')).toThrow(CliArgError);
    }
  });
});

describe('cli-views rendering & init symlink/locale guards', () => {
  test('exportSchemaAndSample respects explicit locale without leaking CJK and preserves existing files', () => {
    const work = makeTmp('redd-init-locale-');
    const logs: string[] = [];
    const origLog = console.log;
    console.log = (...args: unknown[]) => {
      logs.push(args.map(String).join(' '));
    };
    try {
      setReddLocale('zh');
      const first = exportSchemaAndSample(work, SRC_CLI_URL, false, 'en');
      expect(first.sampleCreated).toBe(true);
      expect(first.gitignoreCreated).toBe(true);
      expect(/[\u4e00-\u9fff]/.test(logs.join('\n'))).toBe(false);

      writeFileSync(join(work, 'redis-1c2g.example.json'), '{"custom":true}\n');
      writeFileSync(join(work, '.gitignore'), 'custom/\n');
      const second = exportSchemaAndSample(work, SRC_CLI_URL, false, 'en');
      expect(second.sampleCreated).toBe(false);
      expect(second.gitignoreCreated).toBe(false);
      expect(readFileSync(join(work, 'redis-1c2g.example.json'), 'utf8')).toBe(
        '{"custom":true}\n',
      );
      expect(readFileSync(join(work, '.gitignore'), 'utf8')).toBe('custom/\n');
    } finally {
      console.log = origLog;
    }
  });

  test('exportSchemaAndSample refuses symlinks and directories before writing any file', () => {
    const dirWork = makeTmp('redd-init-dir-');
    mkdirSync(join(dirWork, '.gitignore'));
    expect(() =>
      exportSchemaAndSample(dirWork, SRC_CLI_URL, false, 'en'),
    ).toThrow(ConfigError);
    expect(existsSync(join(dirWork, 'deploy.schema.json'))).toBe(false);
    expect(existsSync(join(dirWork, 'redis-1c2g.example.json'))).toBe(false);

    if (process.platform !== 'win32') {
      const symWork = makeTmp('redd-init-sym-');
      symlinkSync(join(symWork, 'outside'), join(symWork, '.gitignore'));
      expect(() =>
        exportSchemaAndSample(symWork, SRC_CLI_URL, false, 'en'),
      ).toThrow(ConfigError);
      expect(existsSync(join(symWork, 'deploy.schema.json'))).toBe(false);
      expect(existsSync(join(symWork, 'redis-1c2g.example.json'))).toBe(false);

      const schemaSym = makeTmp('redd-init-schema-sym-');
      symlinkSync(
        join(schemaSym, 'outside.json'),
        join(schemaSym, 'deploy.schema.json'),
      );
      expect(() =>
        exportSchemaAndSample(schemaSym, SRC_CLI_URL, false, 'en'),
      ).toThrow(ConfigError);
      expect(existsSync(join(schemaSym, 'redis-1c2g.example.json'))).toBe(
        false,
      );
    }
  });

  test('printUsage stays <= 80 cols with zero ANSI and printBundleOutcome renders ephemeralCredentials cleanly', () => {
    const prevNoColor = process.env.NO_COLOR;
    const prevCols = process.env.COLUMNS;
    process.env.NO_COLOR = '1';
    process.env.COLUMNS = '80';
    const logs: string[] = [];
    const origLog = console.log;
    console.log = (...args: unknown[]) => {
      logs.push(args.map(String).join(' '));
    };
    try {
      for (const locale of ['zh', 'en'] as const) {
        logs.length = 0;
        printUsage(locale);
        const text = logs.join('\n');
        expect(ANSI_RE.test(text)).toBe(false);
        if (locale === 'en') expect(/[\u4e00-\u9fff]/.test(text)).toBe(false);
        for (const line of text.split('\n')) {
          if (/^\s+https?:\/\//.test(line)) continue;
          expect(displayWidth(line)).toBeLessThanOrEqual(80);
        }
      }

      setReddLocale('en');
      logs.length = 0;
      const sampleRes = {
        tool: 'redd',
        deployId: 'sentinel-prod',
        mode: 'sentinel',
        name: 'prod',
        persistence: 'hybrid',
        fingerprint: 'fp1234',
        lockFile: '/tmp/redis-prod.lock.json',
        globalIndexFile: '/tmp/index.json',
        bundleDirs: ['/tmp/node-1', '/tmp/node-2'],
        backupDirs: ['/var/backups/r1', '/var/backups/r2'],
        ephemeralCredentials: {
          notice: 'Shown once only',
          reason: 'initial',
          system: { admin: { user: 'admin', password: 'Secret123456' } },
          apps: [
            {
              id: 'api',
              user: 'apiuser',
              password: 'AppSecret123',
              uris: ['redis://apiuser:AppSecret123@127.0.0.1:6479/0'],
            },
          ],
          cleanupHint: 'Remove dist/ after verifying',
        },
        warnings: ['Check kernel overcommit'],
        nextSteps: ['cd /tmp/node-1 && make up'],
      } as unknown as GenerateResult;
      printBundleOutcome(sampleRes, false);
      const out = logs.join('\n');
      expect(out).toContain('Node Bundle 2');
      expect(out).toContain('Secret123456');
      expect(out).toContain('AppSecret123');
      logs.length = 0;
      printBundleOutcome(sampleRes, true);
      expect(logs.join('\n')).toContain('Dry-Run Preview');
    } finally {
      console.log = origLog;
      if (prevNoColor === undefined) delete process.env.NO_COLOR;
      else process.env.NO_COLOR = prevNoColor;
      if (prevCols === undefined) delete process.env.COLUMNS;
      else process.env.COLUMNS = prevCols;
    }
  });
});

describe('src/cli.ts subcommands & structured JSON error paths', () => {
  test('handles --help --json, lang/update/uninstall passthrough, and structured error codes', () => {
    const home = makeTmp('redd-cli-home-');
    const work = makeTmp('redd-cli-work-');

    const helpJson = runSrcCli(['--help', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(helpJson.status).toBe(0);
    const parsedHelp = JSON.parse(helpJson.stdout) as {
      ok: boolean;
      help: string;
    };
    expect(parsedHelp.ok).toBe(true);
    expect(/[\u4e00-\u9fff]/.test(parsedHelp.help)).toBe(false);

    const langJson = runSrcCli(['lang', '--json'], { cwd: work, home });
    expect(langJson.status).toBe(0);
    expect(JSON.parse(langJson.stdout).ok).toBe(true);

    const badLang = runSrcCli(['lang', '--lang', 'xx', '--json'], {
      cwd: work,
      home,
    });
    expect(badLang.status).toBe(1);
    expect(JSON.parse(badLang.stderr).error.code).toBe('INVALID_ARGUMENT');

    const unknownJson = runSrcCli(['--nope', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(unknownJson.status).toBe(1);
    expect(JSON.parse(unknownJson.stderr).error.code).toBe('INVALID_ARGUMENT');

    const missingCfg = runSrcCli(['--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(missingCfg.status).toBe(1);
    expect(JSON.parse(missingCfg.stderr).error.code).toBe('CONFIG_ERROR');

    const updHelp = runSrcCli(['update', '--help', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(updHelp.status).toBe(0);
    expect(/[\u4e00-\u9fff]/.test(updHelp.stdout)).toBe(false);

    const uninstHelp = runSrcCli(
      ['uninstall', '--help', '--json', '--lang', 'en'],
      {
        cwd: work,
        home,
      },
    );
    expect(uninstHelp.status).toBe(0);
    expect(JSON.parse(uninstHelp.stdout).ok).toBe(true);
  }, 30_000);
});

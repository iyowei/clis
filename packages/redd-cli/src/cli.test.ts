import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { PassThrough } from 'node:stream';
import { fileURLToPath } from 'node:url';

import { ConfigError, computeSizing } from '@iyowei/redd';

import { CliArgError, parseCliArgs } from './args.ts';
import {
  createLineQueueReader,
  formatFormulaCardLines,
  formatSummaryCardLines,
  tokenizeKeyStream,
} from './ui/index.ts';
import { assertSafeManifestSavePath } from './wizard-save.ts';
import { parseAppsInput, validateAppsInput } from './wizard-steps.ts';
import { validateManifestFileName } from './wizard.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BIN_PATH = join(PKG_ROOT, 'bin/redd.mjs');
const PKG_VERSION = (
  JSON.parse(readFileSync(join(PKG_ROOT, 'package.json'), 'utf8')) as {
    version: string;
  }
).version;

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'redd-cli-test-'): string => {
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
    if (
      k === 'CLIS_LANG' ||
      k.endsWith('_LANG') ||
      k === 'REDD_HOME' ||
      k === 'REDD_STATE_HOME'
    ) {
      continue;
    }
    clean[k] = v;
  }
  return {
    ...clean,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(home, '.config'),
    XDG_DATA_HOME: join(home, '.local', 'share'),
    XDG_STATE_HOME: join(home, '.local', 'state'),
    NO_COLOR: '1',
    TERM: 'dumb',
    LC_ALL: 'C',
    CI_SKIP_UPDATE_CHECK: '1',
  };
};

const runRedd = (
  args: string[],
  opts: { cwd?: string; home: string; input?: string },
) =>
  spawnSync(process.execPath, [BIN_PATH, ...args], {
    cwd: opts.cwd ?? PKG_ROOT,
    env: buildIsolatedEnv(opts.home),
    encoding: 'utf8',
    input: opts.input,
    stdio:
      opts.input !== undefined
        ? ['pipe', 'pipe', 'pipe']
        : ['ignore', 'pipe', 'pipe'],
    timeout: 30_000,
  });

describe('parseCliArgs', () => {
  test('parses flags, subcommands, -- passthrough, and rejects conflicts', () => {
    const basic = parseCliArgs([
      'prod.json',
      '--dry-run',
      '--json',
      '-o',
      'out',
    ]);
    expect(basic.manifestPath).toBe('prod.json');
    expect(basic.dryRun).toBe(true);
    expect(basic.json).toBe(true);
    expect(basic.outDir).toBe('out');

    const langSub = parseCliArgs(['--json', 'lang', 'en']);
    expect(langSub.langSubcommand).toBe(true);
    expect(langSub.json).toBe(true);
    expect(langSub.langArgs).toEqual(['en']);

    const dashFile = parseCliArgs(['--', '-weird.json']);
    expect(dashFile.manifestPath).toBe('-weird.json');

    const boot = parseCliArgs(['redis-shared.json', '--bootstrap']);
    expect(boot.bootstrap).toBe(true);

    expect(() => parseCliArgs(['init', 'wizard'])).toThrow(CliArgError);
    expect(() => parseCliArgs(['init', '--dry-run'])).toThrow(CliArgError);
    expect(() => parseCliArgs(['init', '--bootstrap'])).toThrow(CliArgError);
    expect(() => parseCliArgs(['list', '--bootstrap'])).toThrow(CliArgError);
    expect(() => parseCliArgs(['--bootstrap', '--rotate'])).toThrow(
      CliArgError,
    );
    expect(() => parseCliArgs(['--bootstrap', '--rotate-all'])).toThrow(
      CliArgError,
    );
    expect(() => parseCliArgs(['-c', '--dry-run'])).toThrow(CliArgError);
    expect(() => parseCliArgs(['--unknown'])).toThrow(CliArgError);
    expect(() => parseCliArgs(['a.json', 'b.json'])).toThrow(CliArgError);
  });
});

describe('wizard helpers & UI primitives', () => {
  test('validates and parses app ACL specs and manifest filenames', () => {
    expect(validateAppsInput('app:appuser:app:,ro:reader:app:')).toBeNull();
    expect(parseAppsInput('app:appuser:app:,ro:reader')).toEqual([
      { name: 'app', user: 'appuser', keyPrefix: 'app:' },
      { name: 'ro', user: 'reader' },
    ]);
    expect(validateAppsInput('admin:rootuser')).not.toBeNull();
    expect(validateAppsInput('badformat')).not.toBeNull();
    expect(validateManifestFileName('deploy-prod.json')).toBeNull();
    expect(validateManifestFileName('deploy.yaml')).not.toBeNull();
    expect(validateManifestFileName('.json')).not.toBeNull();
  });

  test('guards symlink manifest save paths and renders UI cards cleanly', async () => {
    if (process.platform !== 'win32') {
      const dir = makeTmp();
      const target = join(dir, 'target.json');
      writeFileSync(target, '{}');
      symlinkSync(target, join(dir, 'link.json'));
      expect(() => assertSafeManifestSavePath(dir, 'link.json')).toThrow(
        ConfigError,
      );
    }

    const sizing = computeSizing(
      { cpuCores: 2, memoryGb: 4, diskGb: 40, workload: 'balanced' },
      { persistence: 'aof', locale: 'en' },
    );
    const card = formatFormulaCardLines(
      sizing.hardwareSummary,
      sizing.steps,
      76,
    );
    expect(card.length).toBeGreaterThan(6);
    const summary = formatSummaryCardLines('Ready', 'fp', [['Key', 'Val']], 76);
    expect(summary.length).toBeGreaterThan(4);

    expect(tokenizeKeyStream('\x1b[Aab\r\n')).toEqual([
      '\x1b[A',
      'a',
      'b',
      '\r',
    ]);

    const input = new PassThrough();
    const output = new PassThrough();
    const reader = createLineQueueReader(input, output);
    input.write('line1\nline2');
    input.end();
    expect(await reader.question()).toBe('line1');
    expect(await reader.question()).toBe('line2');
    expect(await reader.question()).toBeNull();
    reader.close();
  });
});

describe('redd CLI E2E contracts', () => {
  test('supports --version, --help, --lang en, --json, init, dry-run, and full bundle generation', () => {
    const home = makeTmp('redd-home-');
    const work = makeTmp('redd-work-');

    const ver = runRedd(['--version', '--json'], { home });
    expect(ver.status).toBe(0);
    expect(JSON.parse(ver.stdout)).toEqual({ ok: true, version: PKG_VERSION });

    const helpEn = runRedd(['--help', '--lang', 'en'], { home });
    expect(helpEn.status).toBe(0);
    expect(/[\u4e00-\u9fff]/.test(helpEn.stdout)).toBe(false);
    expect(helpEn.stdout).toContain('--json');
    expect(helpEn.stdout).toContain('Exit Codes');

    const initRes = runRedd(['init', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(initRes.status).toBe(0);
    const initPayload = JSON.parse(initRes.stdout) as {
      ok: boolean;
      scope: string;
      workDir: string;
      sampleCreated: boolean;
    };
    expect(initPayload.ok).toBe(true);
    expect(initPayload.scope).toBe('local');
    expect(initPayload.sampleCreated).toBe(true);
    expect(existsSync(join(work, 'deploy.schema.json'))).toBe(true);
    expect(existsSync(join(work, 'redis-1c2g.example.json'))).toBe(true);
    expect(readFileSync(join(work, '.gitignore'), 'utf8')).toBe(
      'dist/\n.env.secrets\n',
    );

    // Copy example to active manifest redis-shared.json
    writeFileSync(
      join(work, 'redis-shared.json'),
      readFileSync(join(work, 'redis-1c2g.example.json'), 'utf8'),
    );

    const dry = runRedd(
      ['redis-shared.json', '--dry-run', '--json', '--lang', 'en'],
      { cwd: work, home },
    );
    expect(dry.status).toBe(0);
    const dryPayload = JSON.parse(dry.stdout) as {
      ok: boolean;
      dryRun: boolean;
      tool: string;
      mode: string;
      persistence: string;
      lockFile: string;
      ephemeralCredentials?: unknown;
    };
    expect(dryPayload.ok).toBe(true);
    expect(dryPayload.dryRun).toBe(true);
    expect(dryPayload.tool).toBe('redd');
    expect(dryPayload.mode).toBe('single');
    expect(dryPayload.persistence).toBe('memory-only');
    expect(dryPayload.ephemeralCredentials).toBeUndefined();

    const gen = runRedd(['redis-shared.json', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(gen.status).toBe(0);
    const genPayload = JSON.parse(gen.stdout) as {
      ok: boolean;
      tool: string;
      lockFile: string;
      bundleDirs: string[];
      ephemeralCredentials?: { reason: string };
    };
    expect(genPayload.ok).toBe(true);
    expect(genPayload.tool).toBe('redd');
    expect(genPayload.bundleDirs).toHaveLength(1);
    expect(genPayload.ephemeralCredentials?.reason).toBe('initial');
    expect(existsSync(join(genPayload.bundleDirs[0]!, 'users.acl.tmpl'))).toBe(
      true,
    );
    expect(existsSync(join(genPayload.bundleDirs[0]!, '.env.secrets'))).toBe(
      true,
    );
    expect(existsSync(genPayload.lockFile)).toBe(true);
    expect(existsSync(join(work, '.redd-state'))).toBe(false);

    // Secondary run before cleaning dist/ preserves existing .env.secrets while omitting ephemeralCredentials
    const gen2 = runRedd(['redis-shared.json', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(gen2.status).toBe(0);
    const gen2Payload = JSON.parse(gen2.stdout) as {
      ephemeralCredentials?: unknown;
      bundleDirs: string[];
      warnings: string[];
    };
    expect(gen2Payload.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(gen2Payload.bundleDirs[0]!, '.env.secrets'))).toBe(
      true,
    );
    expect(gen2Payload.warnings.some((w) => w.includes('Preserved'))).toBe(
      true,
    );

    // Secondary run after post-deploy dist/ cleanup emits zero-plaintext bundle (no .env.secrets)
    rmSync(join(work, 'dist'), { recursive: true, force: true });
    const gen3 = runRedd(['redis-shared.json', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(gen3.status).toBe(0);
    const gen3Payload = JSON.parse(gen3.stdout) as {
      ephemeralCredentials?: unknown;
      bundleDirs: string[];
    };
    expect(gen3Payload.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(gen3Payload.bundleDirs[0]!, '.env.secrets'))).toBe(
      false,
    );

    // --global-only init exports to global data dir without touching fresh cwd
    const freshWork = makeTmp('redd-global-init-');
    const globalInit = runRedd(
      ['init', '--global-only', '--json', '--lang', 'en'],
      { cwd: freshWork, home },
    );
    expect(globalInit.status).toBe(0);
    expect(JSON.parse(globalInit.stdout).scope).toBe('global-only');
    expect(existsSync(join(freshWork, 'deploy.schema.json'))).toBe(false);
  }, 90_000);

  test('rejects wizard --json and returns exit 130 on cancelled non-TTY wizard EOF', () => {
    const home = makeTmp('redd-home-');
    const work = makeTmp('redd-work-');

    const wizJson = runRedd(['wizard', '--json', '--lang', 'en'], {
      cwd: work,
      home,
    });
    expect(wizJson.status).toBe(1);
    const errJson = JSON.parse(wizJson.stderr) as {
      ok: boolean;
      error: { code: string };
    };
    expect(errJson.ok).toBe(false);
    expect(errJson.error.code).toBe('CONFIG_ERROR');

    const eofWiz = runRedd(['wizard', '--lang', 'en'], {
      cwd: work,
      home,
      input: '',
    });
    expect(eofWiz.status).toBe(130);
  }, 60_000);
});

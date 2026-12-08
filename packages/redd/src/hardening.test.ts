import { afterEach, describe, expect, test } from 'bun:test';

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
import { pathToFileURL } from 'node:url';

import {
  ConfigError,
  TemplateRenderError,
  assertSafeStateDir,
  assertSafeStateFile,
  copyTemplateFile,
  generateBundle,
  joinRawUncollapsed,
  parseSshInput,
  readPackageVersion,
  renderTemplate,
  resolveServerBackupDir,
  resolveServerStackDir,
  resolveTemplateFilePath,
  resolveTemplateRoot,
  withStateLock,
} from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const d = mkdtempSync(join(tmpdir(), 'redd-harden-'));
  tmpDirs.push(d);
  return d;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
});

describe('renderTemplate & locale blocks', () => {
  test('selects locale blocks and allows Go/Helm format expressions', () => {
    const tmpl =
      '{{#zh}}中文{{/zh}}{{#en}}English{{/en}} PORT={{PORT}} {{.Names}}';
    expect(renderTemplate('t.tmpl', tmpl, { PORT: 6479 }, 'zh')).toBe(
      '中文 PORT=6479 {{.Names}}',
    );
    expect(renderTemplate('t.tmpl', tmpl, { PORT: 6479 }, 'en')).toBe(
      'English PORT=6479 {{.Names}}',
    );
  });

  test('throws TemplateRenderError on missing or leftover braces', () => {
    expect(() => renderTemplate('t.tmpl', 'A={{MISSING}}', {}, 'en')).toThrow(
      TemplateRenderError,
    );
    expect(() => renderTemplate('t.tmpl', 'A={{BAD_SYNTAX', {}, 'en')).toThrow(
      TemplateRenderError,
    );
  });
});

describe('state-guard & lock hardening', () => {
  test('blocks win32 device and drive-relative paths across platforms', () => {
    expect(() => assertSafeStateDir('\\\\?\\C:\\evil', 'en', 'win32')).toThrow(
      ConfigError,
    );
    expect(() => assertSafeStateDir('C:relative', 'en', 'win32')).toThrow(
      ConfigError,
    );
    expect(() =>
      assertSafeStateFile('\\\\.\\pipe\\foo', 'en', 'win32'),
    ).toThrow(ConfigError);
    expect(joinRawUncollapsed('C:\\work', '\\sub', 'win32')).toBe('C:\\sub');
    expect(joinRawUncollapsed('C:rel', 'sub', 'win32')).toBe('C:rel\\sub');
  });

  test('rejects symlinked lock file and tampered lock file', () => {
    if (process.platform === 'win32') return;
    const work = makeTmp();
    const real = join(work, 'real.json');
    writeFileSync(real, '{}');
    symlinkSync(real, join(work, 'redis-cache.lock.json'));

    expect(() =>
      generateBundle({
        workDir: work,
        globalStateDir: join(work, '.xdg-state'),
        manifest: {
          mode: 'single',
          name: 'cache',
          apps: [{ name: 'app', user: 'appuser' }],
          nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
        },
      }),
    ).toThrow(ConfigError);

    const work2 = makeTmp();
    writeFileSync(
      join(work2, 'redis-cache.lock.json'),
      JSON.stringify({
        schemaVersion: 2,
        tool: 'redd',
        fingerprint: '../bad',
        adminPassword: 'abc',
      }),
    );
    expect(() =>
      generateBundle({
        workDir: work2,
        globalStateDir: join(work2, '.xdg-state'),
        manifest: {
          mode: 'single',
          name: 'cache',
          apps: [{ name: 'app', user: 'appuser' }],
          nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
        },
      }),
    ).toThrow(ConfigError);
  });

  test('reclaims stale dead-PID lock and rejects live-PID conflict', () => {
    const work = makeTmp();
    const stateFile = join(work, 'single-cache.state.json');
    writeFileSync(
      `${stateFile}.lock`,
      'pid=999999\ntoken=deadbeef12345678\ncreatedAt=2025-01-01T00:00:00.000Z\n',
    );
    const ran = withStateLock(stateFile, () => 'ok');
    expect(ran).toBe('ok');

    writeFileSync(
      `${stateFile}.lock`,
      `pid=${process.pid}\ntoken=abcdef0123456789\ncreatedAt=${new Date().toISOString()}\n`,
    );
    const tryAcquire = () => withStateLock(stateFile, () => 'nope', 'en');
    expect(tryAcquire).toThrow(ConfigError);
  });
});

describe('ssh parsing & idempotent server path helpers', () => {
  test('parses ssh command with port and identity file while rejecting shell metachars and -F/-J', () => {
    const parsed = parseSshInput(
      'ssh -p 2222 -i ~/.ssh/id_ed25519 -N ops@10.0.0.2',
    );
    expect(parsed.target).toBe('ops@10.0.0.2');
    expect(parsed.port).toBe(2222);
    expect(parsed.rsyncRshFlag).toContain('-p 2222');

    expect(() => parseSshInput('ops@10.0.0.2; rm -rf /')).toThrow(ConfigError);
    expect(() => parseSshInput('ssh -J jump ops@10.0.0.2')).toThrow(
      ConfigError,
    );
  });

  test('computes idempotent backup and stack dirs', () => {
    const b1 = resolveServerBackupDir(
      '/var/backups/redd',
      'redis',
      'cache',
      'aabbccddeeff',
    );
    expect(b1).toBe('/var/backups/redd/redis-cache-aabbccddeeff');
    expect(resolveServerBackupDir(b1, 'redis', 'cache', 'aabbccddeeff')).toBe(
      b1,
    );

    const s1 = resolveServerStackDir(
      '/opt/stacks/redis-cache',
      '/home/ops',
      'redis-cache-aabbccddeeff',
      'redis',
      'cache',
      'aabbccddeeff',
    );
    expect(s1).toBe('/opt/stacks/redis-cache-aabbccddeeff');
  });
});

describe('assets template path & package version hardening', () => {
  test('resolveTemplateFilePath blocks traversal, absolute, drive-prefixed, and NUL inputs', () => {
    const base = makeTmp();
    mkdirSync(join(base, 'podman'), { recursive: true });
    writeFileSync(join(base, 'podman/env.tmpl'), 'PORT=6479\n');

    expect(resolveTemplateFilePath(base, 'podman/.env.tmpl')).toBe(
      join(base, 'podman/env.tmpl'),
    );

    const badNames = [
      '',
      '   ',
      '../secret',
      'a/../../secret',
      '..\\..\\secret',
      '/etc/passwd',
      'C:\\Windows\\win.ini',
      'a\0b',
    ];
    for (const bad of badNames) {
      let caught: unknown;
      try {
        resolveTemplateFilePath(base, bad, 'en');
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ConfigError);
      expect(/[\u4E00-\u9FFF]/.test((caught as Error).message)).toBe(false);
    }
  });

  test('resolveTemplateRoot ignores blank overrideDir, falls back to source template, and reports missing dir', () => {
    const pkg = makeTmp();
    mkdirSync(join(pkg, 'src'), { recursive: true });
    mkdirSync(join(pkg, 'template/podman'), { recursive: true });
    mkdirSync(join(pkg, 'template/helm'), { recursive: true });
    writeFileSync(join(pkg, 'package.json'), '{"version":" 1.2.3 "}\n');
    writeFileSync(join(pkg, 'template/podman/podman-compose.yml.tmpl'), 'x\n');
    writeFileSync(join(pkg, 'template/helm/Chart.yaml'), 'name: r\n');

    const modUrl = pathToFileURL(join(pkg, 'src/assets.ts')).href;
    expect(resolveTemplateRoot('   ', modUrl, 'en')).toBe(
      join(pkg, 'template'),
    );
    expect(readPackageVersion(modUrl)).toBe('1.2.3');

    const brokenPkg = makeTmp();
    mkdirSync(join(brokenPkg, 'src'), { recursive: true });
    writeFileSync(join(brokenPkg, 'package.json'), '{not-json');
    const brokenModUrl = pathToFileURL(join(brokenPkg, 'src/assets.ts')).href;
    expect(readPackageVersion(brokenModUrl)).toBe('0.1.0');
    let missingErr: unknown;
    try {
      resolveTemplateRoot(undefined, brokenModUrl, 'en');
    } catch (err) {
      missingErr = err;
    }
    expect(missingErr).toBeInstanceOf(Error);
    expect(/[\u4E00-\u9FFF]/.test((missingErr as Error).message)).toBe(false);

    const blankVerPkg = makeTmp();
    mkdirSync(join(blankVerPkg, 'src'), { recursive: true });
    writeFileSync(join(blankVerPkg, 'package.json'), '{"version":"   "}\n');
    expect(
      readPackageVersion(
        pathToFileURL(join(blankVerPkg, 'src/assets.ts')).href,
      ),
    ).toBe('0.1.0');
  });

  test('copyTemplateFile writes atomically, rejects symlink targets, and cleans up on error', () => {
    const dir = makeTmp();
    const tplDir = join(dir, 'tpl');
    const outDir = join(dir, 'out');
    mkdirSync(tplDir, { recursive: true });
    mkdirSync(outDir, { recursive: true });
    writeFileSync(join(tplDir, '_helmignore'), '*.swp\n');

    const target = join(outDir, '.helmignore');
    copyTemplateFile(tplDir, '.helmignore', target, 'en');
    expect(readFileSync(target, 'utf8')).toBe('*.swp\n');

    expect(() =>
      copyTemplateFile(tplDir, '../escape', join(outDir, 'bad'), 'en'),
    ).toThrow(ConfigError);

    expect(() =>
      copyTemplateFile(tplDir, '.helmignore', join(dir, 'nope/x'), 'en'),
    ).toThrow();

    if (process.platform !== 'win32') {
      const victim = join(dir, 'victim.txt');
      writeFileSync(victim, 'keep');
      const linkTarget = join(outDir, 'sym.txt');
      symlinkSync(victim, linkTarget);
      expect(() =>
        copyTemplateFile(tplDir, '.helmignore', linkTarget, 'en'),
      ).toThrow(ConfigError);
      expect(readFileSync(victim, 'utf8')).toBe('keep');
    }
  });
});

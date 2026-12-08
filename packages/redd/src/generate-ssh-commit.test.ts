import { afterEach, describe, expect, test } from 'bun:test';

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
import { join } from 'node:path';

import {
  ConfigError,
  type DeployManifest,
  type InstanceLock,
  TemplateRenderError,
  deriveRemoteHome,
  generateBundle,
  parseSshInput,
  renderTemplate,
  resolveServerBackupDir,
  resolveServerStackDir,
} from './index.ts';
import {
  commitStagedBundles,
  formatWin32CredentialNotice,
} from './state-commit.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-gsc-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const hasCjk = (s: string): boolean => /[\u4E00-\u9FFF]/.test(s);

const validManifest: DeployManifest = {
  mode: 'single',
  name: 'bom-test',
  apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
  nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }],
};

describe('generateBundle manifest loading, BOM, rotate & notice hardening', () => {
  test('loads UTF-8 BOM manifest from disk, rejects corrupt JSON, and ignores blank templateDir', () => {
    const work = makeTmp();
    writeFileSync(
      join(work, 'redis.json'),
      `\uFEFF${JSON.stringify(validManifest)}`,
      'utf8',
    );
    const preview = generateBundle({
      workDir: work,
      globalStateDir: join(work, '.xdg-state'),
      templateDir: '   ',
      dryRun: true,
      locale: 'en',
    });
    expect(preview.deployId).toBe('single-bom-test');
    expect(preview.warnings.every((w) => !hasCjk(w))).toBe(true);

    writeFileSync(join(work, 'broken.json'), '{bad json', 'utf8');
    let jsonErr: unknown;
    try {
      generateBundle({
        workDir: work,
        globalStateDir: join(work, '.xdg-state'),
        manifestPath: 'broken.json',
        dryRun: true,
        locale: 'en',
      });
    } catch (err) {
      jsonErr = err;
    }
    expect(jsonErr).toBeInstanceOf(ConfigError);
    expect(hasCjk((jsonErr as Error).message)).toBe(false);
  });

  test('rejects invalid rotate mode and emits rotate-all warning in dryRun and real run', () => {
    const work = makeTmp();
    let badRotateErr: unknown;
    const gState = join(work, '.xdg-state');
    try {
      generateBundle({
        workDir: work,
        globalStateDir: gState,
        manifest: validManifest,
        rotate: 'app' as never,
        dryRun: true,
        locale: 'en',
      });
    } catch (err) {
      badRotateErr = err;
    }
    expect(badRotateErr).toBeInstanceOf(ConfigError);
    expect(hasCjk((badRotateErr as Error).message)).toBe(false);

    const first = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: validManifest,
      locale: 'en',
    });
    const dryRotateAll = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: validManifest,
      rotate: 'all',
      dryRun: true,
      locale: 'en',
    });
    expect(dryRotateAll.warnings.some((w) => w.includes('--rotate-all'))).toBe(
      true,
    );

    const rotated = generateBundle({
      workDir: work,
      globalStateDir: gState,
      manifest: validManifest,
      rotate: 'all',
      locale: 'en',
    });
    expect(rotated.warnings.some((w) => w.includes('--rotate-all'))).toBe(true);
    expect(rotated.fingerprint).toBe(first.fingerprint);
    expect(hasCjk(formatWin32CredentialNotice('en'))).toBe(false);
    expect(formatWin32CredentialNotice('zh')).toContain('icacls');
  });
});

describe('ssh.ts parsing & remote path hardening', () => {
  test('parses valid ssh forms (-p2222, -l, -L) and rejects injection, extra commands, traversal, and bad flags', () => {
    const p1 = parseSshInput(
      'ssh -p2222 -l ops -L 8080:127.0.0.1:80 -N 10.0.0.2',
      'sshTarget',
      'en',
    );
    expect(p1.target).toBe('ops@10.0.0.2');
    expect(p1.port).toBe(2222);

    const invalidCases = [
      '',
      '   ',
      'ssh ops@10.0.0.2 whoami',
      'ops@10.0.0.1 ops@10.0.0.2',
      'ssh -p 0 ops@10.0.0.2',
      'ssh -p 70000 ops@10.0.0.2',
      'ssh -p',
      'ssh -i',
      'ssh -i ../../../etc/shadow ops@10.0.0.2',
      'ssh -i bad*key ops@10.0.0.2',
      'ssh -l -evil 10.0.0.2',
      'ssh -l bad! 10.0.0.2',
      'ssh -F/tmp/evil ops@10.0.0.2',
      'ssh -Jjump ops@10.0.0.2',
      'ssh -o StrictHostKeyChecking=no ops@10.0.0.2',
      'ssh -N',
      'ops@bad!host',
      'ops@10.0.0.2\x00evil',
    ];
    for (const raw of invalidCases) {
      let caught: unknown;
      try {
        parseSshInput(raw, 'sshTarget', 'en');
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ConfigError);
      expect(hasCjk((caught as Error).message)).toBe(false);
    }
  });

  test('deriveRemoteHome, resolveServerBackupDir, and resolveServerStackDir handle edge paths safely', () => {
    expect(deriveRemoteHome('/home/ops/backups', 'linux')).toBe('/home/ops');
    expect(deriveRemoteHome('/root/backups', 'linux')).toBe('/root');
    expect(deriveRemoteHome('/root', 'linux')).toBe('/root');
    expect(deriveRemoteHome('/var/backups', 'linux')).toBeUndefined();
    expect(deriveRemoteHome('/Users/..', 'macos')).toBeUndefined();
    expect(deriveRemoteHome('/home/.', 'linux')).toBeUndefined();

    expect(
      resolveServerBackupDir(
        '/var/backups/redis-cache-aabbccddeeff',
        'redis',
        'cache',
        'aabbccddeeff',
        'node1',
      ),
    ).toBe('/var/backups/redis-cache-aabbccddeeff-node1');
    expect(
      resolveServerBackupDir(
        '/var/backups/redis-cache-aabbccddeeff/sub',
        'redis',
        'cache',
        'aabbccddeeff',
      ),
    ).toBe('/var/backups/redis-cache-aabbccddeeff/sub');
    expect(
      resolveServerBackupDir(
        '/var/backups/redis-cache',
        'redis',
        'cache',
        'aabbccddeeff',
      ),
    ).toBe('/var/backups/redis-cache-aabbccddeeff');

    expect(
      resolveServerStackDir(
        '/opt/stacks/redis-cache-aabbccddeeff-node1',
        '/home/ops',
        'redis-cache-aabbccddeeff-node1',
        'redis',
        'cache',
        'aabbccddeeff',
      ),
    ).toBe('/opt/stacks/redis-cache-aabbccddeeff-node1');
    expect(
      resolveServerStackDir(
        '/opt/custom',
        '/home/ops',
        'redis-cache-aabbccddeeff',
        'redis',
        'cache',
        'aabbccddeeff',
      ),
    ).toBe('/opt/custom/redis-cache-aabbccddeeff');
  });
});

describe('state-commit rollback & symlink guard + render prototype isolation', () => {
  const sampleLock = (fp: string): InstanceLock => ({
    schemaVersion: 2,
    tool: 'redd',
    mode: 'single',
    name: 'demo',
    stackPrefix: 'redis',
    fingerprint: fp,
    persistence: 'memory-only',
    targets: [],
    adminUsername: 'admin',
    backupUsername: 'backup',
    probeUsername: 'probe',
    replUsername: 'repl',
    sentinelUsername: 'sentinel',
    provisionedApps: [{ name: 'api', user: 'apiuser' }],
    updatedAt: '2026-12-08T00:00:00.000Z',
  });

  test('rolls back swapped bundles and restores lock file when a later swap fails', () => {
    const base = makeTmp();
    const outDir = join(base, 'out');
    const staging = join(outDir, '.stage');
    const stateDir = join(base, 'state');
    const b1 = join(outDir, 'b1');
    const b2 = join(outDir, 'b2');
    mkdirSync(b1, { recursive: true });
    mkdirSync(join(staging, 'b1'), { recursive: true });
    mkdirSync(stateDir, { recursive: true });
    writeFileSync(join(b1, 'ver.txt'), 'old-b1');
    writeFileSync(join(staging, 'b1', 'ver.txt'), 'new-b1');

    const lockFile = join(stateDir, 'redis-demo.lock.json');
    const prevLock = sampleLock('aaaa1111bbbb');
    const nextLock = sampleLock('cccc2222dddd');
    writeFileSync(lockFile, `${JSON.stringify(prevLock, null, 2)}\n`);

    expect(() =>
      commitStagedBundles({
        stagingOutDir: staging,
        outDir,
        bundleDirs: [b1, b2],
        lockFile,
        prevLock,
        nextLock,
        forbiddenSecrets: [],
        locale: 'en',
      }),
    ).toThrow();

    expect(readFileSync(join(b1, 'ver.txt'), 'utf8')).toBe('old-b1');
    expect(JSON.parse(readFileSync(lockFile, 'utf8')).fingerprint).toBe(
      'aaaa1111bbbb',
    );
  });

  test('rejects symlinked targetDir and targetDir escaping outDir without touching external targets', () => {
    const base = makeTmp();
    const outDir = join(base, 'out');
    const staging = join(outDir, '.stage');
    const outside = join(base, 'outside');
    const stateDir = join(base, 'state');
    mkdirSync(join(staging, 'b1'), { recursive: true });
    mkdirSync(outside, { recursive: true });
    mkdirSync(stateDir, { recursive: true });
    writeFileSync(join(outside, 'keep.txt'), 'untouched');

    const lockFile = join(stateDir, 'redis-demo.lock.json');
    const nextLock = sampleLock('cccc2222dddd');
    expect(() =>
      commitStagedBundles({
        stagingOutDir: staging,
        outDir,
        bundleDirs: [join(outside, 'b1')],
        lockFile,
        prevLock: null,
        nextLock,
        forbiddenSecrets: [],
        locale: 'en',
      }),
    ).toThrow(ConfigError);
    expect(existsSync(lockFile)).toBe(false);

    if (process.platform !== 'win32') {
      const symTarget = join(outDir, 'b1');
      symlinkSync(outside, symTarget);
      expect(() =>
        commitStagedBundles({
          stagingOutDir: staging,
          outDir,
          bundleDirs: [symTarget],
          lockFile,
          prevLock: null,
          nextLock,
          forbiddenSecrets: [],
          locale: 'en',
        }),
      ).toThrow(ConfigError);
      expect(readFileSync(join(outside, 'keep.txt'), 'utf8')).toBe('untouched');
    }

    const protoVars = Object.create({ SECRET_PROTO: 'leaked' }) as Record<
      string,
      string | number
    >;
    expect(() =>
      renderTemplate('p.tmpl', 'X={{SECRET_PROTO}}', protoVars, 'en'),
    ).toThrow(TemplateRenderError);
    expect(renderTemplate('l.tmpl', 'V={{VAL}}', { VAL: '$&$$' }, 'en')).toBe(
      'V=$&$$',
    );
  });
});

import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { stdin, stdout } from 'node:process';
import { fileURLToPath } from 'node:url';

import { ConfigError } from '@iyowei/redd';

import { setReddLocale } from './i18n.ts';
import {
  assertSafeManifestSavePath,
  writeManifestAtomic,
} from './wizard-save.ts';
import { parseAppsInput, validateAppsInput } from './wizard-steps.ts';
import {
  normalizeManifestFileNameInput,
  runWizard,
  validateManifestFileName,
  validateManifestFileNameInput,
} from './wizard.ts';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SRC_CLI = join(PKG_ROOT, 'src/cli.ts');

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'redd-wiz-test-'): string => {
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
    CI_SKIP_UPDATE_CHECK: '1',
  };
};

type PromptScript = string | readonly string[];

const scheduleChunks = (chunks: readonly string[], idx: number): void => {
  if (idx >= chunks.length) return;
  queueMicrotask(() => {
    stdin.emit('data', Buffer.from(chunks[idx]!, 'utf8'));
    scheduleChunks(chunks, idx + 1);
  });
};

const runWithScriptedTty = async <T>(
  scripts: PromptScript[],
  fn: () => Promise<T>,
): Promise<T> => {
  const queue = [...scripts];
  const origInTTY = stdin.isTTY;
  const origOutTTY = stdout.isTTY;
  const origWrite = stdout.write.bind(stdout);
  const origResume = stdin.resume.bind(stdin);
  const origPause = stdin.pause.bind(stdin);
  const origOn = stdin.on.bind(stdin);
  const origLog = console.log;
  const origTerm = process.env.TERM;
  const origNoColor = process.env.NO_COLOR;
  process.env.TERM = 'xterm-256color';
  process.env.NO_COLOR = '1';
  Object.defineProperty(stdin, 'isTTY', { value: true, configurable: true });
  Object.defineProperty(stdout, 'isTTY', { value: true, configurable: true });
  (stdout as { write: typeof stdout.write }).write = (() =>
    true) as typeof stdout.write;
  (stdin as { resume: typeof stdin.resume }).resume = (() =>
    stdin) as typeof stdin.resume;
  (stdin as { pause: typeof stdin.pause }).pause = (() =>
    stdin) as typeof stdin.pause;
  (stdin as { on: typeof stdin.on }).on = ((
    event: string | symbol,
    listener: (...args: unknown[]) => void,
  ) => {
    const ret = origOn(event, listener);
    if (event === 'data') {
      const next = queue.shift();
      let chunks: readonly string[];
      if (next === undefined) chunks = ['\u0003'];
      else if (typeof next === 'string') chunks = [next];
      else chunks = next;
      scheduleChunks(chunks, 0);
    }
    return ret;
  }) as typeof stdin.on;
  console.log = () => {};
  try {
    return await fn();
  } finally {
    console.log = origLog;
    (stdin as { on: typeof stdin.on }).on = origOn;
    (stdout as { write: typeof stdout.write }).write = origWrite;
    (stdin as { resume: typeof stdin.resume }).resume = origResume;
    (stdin as { pause: typeof stdin.pause }).pause = origPause;
    Object.defineProperty(stdin, 'isTTY', {
      value: origInTTY,
      configurable: true,
    });
    Object.defineProperty(stdout, 'isTTY', {
      value: origOutTTY,
      configurable: true,
    });
    if (origTerm === undefined) delete process.env.TERM;
    else process.env.TERM = origTerm;
    if (origNoColor === undefined) delete process.env.NO_COLOR;
    else process.env.NO_COLOR = origNoColor;
  }
};

describe('wizard-save path guards & atomic write', () => {
  test('rejects empty, NUL, device, drive-relative, trailing-sep, and symlink/non-regular paths', () => {
    const dir = makeTmp('redd-save-');
    expect(() => assertSafeManifestSavePath(dir, '   ')).toThrow(ConfigError);
    expect(() => assertSafeManifestSavePath(dir, 'deploy\0.json')).toThrow(
      ConfigError,
    );
    expect(() => assertSafeManifestSavePath(`${dir}\0`, 'deploy.json')).toThrow(
      ConfigError,
    );
    expect(() => assertSafeManifestSavePath(dir, '\\\\.\\foo.json')).toThrow(
      ConfigError,
    );
    expect(() => assertSafeManifestSavePath(dir, '//?/foo.json')).toThrow(
      ConfigError,
    );
    expect(() => assertSafeManifestSavePath(dir, 'sub/')).toThrow(ConfigError);
    expect(() => assertSafeManifestSavePath(dir, 'sub/..')).toThrow(
      ConfigError,
    );
    expect(() =>
      assertSafeManifestSavePath('C:\\work', 'C:rel.json', 'win32'),
    ).toThrow(ConfigError);

    // Win32 & POSIX anchoring paths (use injected ENOENT lstat to avoid real SMB/FS lookups on win32)
    const probed: string[] = [];
    const missingLstat = ((p: Parameters<typeof lstatSync>[0]) => {
      probed.push(String(p));
      const err = new Error('ENOENT') as NodeJS.ErrnoException;
      err.code = 'ENOENT';
      throw err;
    }) as typeof lstatSync;
    const probeAnchor = (
      wd: string,
      sf: string,
      plat: NodeJS.Platform,
      cwd: string,
    ): string[] => {
      probed.length = 0;
      assertSafeManifestSavePath(wd, sf, plat, { cwd, lstat: missingLstat });
      return [...probed];
    };
    expect(
      probeAnchor('', 'nonexistent-deploy.json', 'linux', '/work'),
    ).toEqual(['/work', '/work/nonexistent-deploy.json']);
    expect(
      probeAnchor('rel-dir', 'sub/../deploy.json', 'linux', '/work'),
    ).toEqual([
      '/work',
      '/work/rel-dir',
      '/work/rel-dir/sub',
      '/work/rel-dir/deploy.json',
    ]);
    expect(
      probeAnchor('C:\\work', '\\sub\\deploy.json', 'win32', 'D:\\repo'),
    ).toEqual(['C:\\sub', 'C:\\sub\\deploy.json']);
    expect(
      probeAnchor('\\\\srv\\share', '\\deploy.json', 'win32', 'D:\\repo'),
    ).toEqual(['\\\\srv\\share\\deploy.json']);
    expect(
      probeAnchor('\\rel-root', 'deploy.json', 'win32', 'D:\\repo'),
    ).toEqual(['D:\\rel-root', 'D:\\rel-root\\deploy.json']);
    expect(
      probeAnchor('rel-win', 'D:\\abs\\deploy.json', 'win32', 'C:\\repo'),
    ).toEqual(['D:\\abs', 'D:\\abs\\deploy.json']);

    mkdirSync(join(dir, 'asdir'));
    expect(() => assertSafeManifestSavePath(dir, 'asdir')).toThrow(ConfigError);
    writeFileSync(join(dir, 'asfile'), 'x');
    expect(() => assertSafeManifestSavePath(dir, 'asfile/deploy.json')).toThrow(
      ConfigError,
    );

    if (process.platform !== 'win32') {
      const outside = makeTmp('redd-save-out-');
      symlinkSync(outside, join(dir, 'symdir'));
      expect(() =>
        assertSafeManifestSavePath(dir, 'symdir/deploy.json'),
      ).toThrow(ConfigError);
      expect(() =>
        assertSafeManifestSavePath(dir, 'symdir/../deploy.json'),
      ).toThrow(ConfigError);
      symlinkSync(join(outside, 'miss.json'), join(dir, 'dangling.json'));
      expect(() => assertSafeManifestSavePath(dir, 'dangling.json')).toThrow(
        ConfigError,
      );
    }

    const okPath = join(dir, 'saved.json');
    writeManifestAtomic(okPath, '{"ok":true}\n');
    expect(readFileSync(okPath, 'utf8')).toBe('{"ok":true}\n');
    expect(() =>
      writeManifestAtomic(join(dir, 'no-such-dir', 'a.json'), '{}'),
    ).toThrow();
  });

  test('validateManifestFileName and validateAppsInput reject unsafe inputs', () => {
    setReddLocale('en');
    expect(validateManifestFileName('')).not.toBeNull();
    expect(validateManifestFileName('\\\\.\\foo.json')).not.toBeNull();
    expect(validateManifestFileName('deploy\nfoo.json')).not.toBeNull();
    expect(validateManifestFileName('bad:name.json')).not.toBeNull();
    expect(validateManifestFileName('configs/prod.json')).toBeNull();
    expect(validateManifestFileName('C:\\work\\prod.json')).toBeNull();

    expect(normalizeManifestFileNameInput('woz-redis-deploy')).toEqual({
      path: 'woz-redis-deploy.json',
      appendedJson: true,
    });
    expect(normalizeManifestFileNameInput('woz-redis-deploy.json')).toEqual({
      path: 'woz-redis-deploy.json',
      appendedJson: false,
    });
    expect(validateManifestFileNameInput('woz-redis-deploy')).toBeNull();
    expect(validateManifestFileNameInput('woz.')).not.toBeNull();
    expect(validateManifestFileNameInput('configs/')).not.toBeNull();
    expect(validateManifestFileNameInput('.json')).not.toBeNull();

    expect(validateAppsInput('   ')).not.toBeNull();
    expect(validateAppsInput('a:u1,a:u2')).not.toBeNull();
    expect(validateAppsInput('a:u1,b:u1')).not.toBeNull();
    expect(parseAppsInput('a:u1:pfx:v1:,b:u2:')).toEqual([
      { name: 'a', user: 'u1', keyPrefix: 'pfx:v1:' },
      { name: 'b', user: 'u2' },
    ]);
  });
});

describe('runWizard 4-step end-to-end flows', () => {
  test('Podman single saves manifest with $schema, then honors overwrite decline/accept', async () => {
    setReddLocale('en');
    const work = makeTmp('redd-wiz-single-');
    writeFileSync(join(work, 'deploy.schema.json'), '{}');

    const r1 = await runWithScriptedTty(
      [
        '1\r', // mode: single
        '\r', // name: shared
        '\r', // port: recommended
        '1\r', // hw: 1c2g
        '1\r', // workload: cache
        '1\r', // persistence: memory-only
        '\r', // apps: default
        '1\r', // os: linux
        '\r', // bindIp: 127.0.0.1
        '\r', // backupDir: default
        '\r', // sshTarget: empty
        'y\r', // save manifest: yes
        '\r', // filename: redis-shared.json
      ],
      () => runWizard(work),
    );
    expect(r1.manifest.mode).toBe('single');
    expect(r1.manifest.$schema).toBe('./deploy.schema.json');
    expect(r1.manifestPath).toBe(join(work, 'redis-shared.json'));
    expect(existsSync(join(work, 'redis-shared.json'))).toBe(true);
    writeFileSync(join(work, 'redis-shared.json'), '{"sentinel":"keep"}\n');

    await runWithScriptedTty(
      [
        '1\r',
        '\r',
        '\r',
        '2\r', // hw: 2c4g
        '2\r', // workload: balanced
        '3\r', // persistence: rdb
        '\r',
        '2\r', // os: macos
        '\r',
        '\r',
        '\r',
        '3\r', // conflict action: keep existing & skip saving
      ],
      () => runWizard(work, 'redis-shared.json', false),
    );
    expect(readFileSync(join(work, 'redis-shared.json'), 'utf8')).toBe(
      '{"sentinel":"keep"}\n',
    );

    const winRes = await runWithScriptedTty(
      [
        '1\r', // mode: single
        'win-local\r', // name
        '\r', // port: recommended
        '1\r', // hw: 1c2g
        '1\r', // workload: cache
        '1\r', // persistence: memory-only
        '\r', // apps: default
        '3\r', // os: windows
        '\r', // bindIp: 127.0.0.1
        '\r', // backupDir: default Windows path
        '\r', // sshTarget: empty (local deploy)
        'n\r', // one-off (skip save)
      ],
      () => runWizard(work),
    );
    expect(winRes.manifest.mode).toBe('single');
    expect(winRes.manifest.nodes?.[0]?.os).toBe('windows');
    expect(winRes.manifest.nodes?.[0]?.backupDir).toMatch(/^[A-Za-z]:\\/);

    // Interactive auto-.json append + confirm (decline first, then confirm revised name)
    await runWithScriptedTty(
      [
        '1\r', // mode: single
        'cache\r', // name
        '\r', // port
        '1\r', // hw: 1c2g
        '1\r', // workload: cache
        '1\r', // persistence: memory-only
        '\r', // apps
        '1\r', // os: linux
        '\r', // bindIp
        '\r', // backupDir
        '\r', // sshTarget
        'y\r', // save manifest: yes
        'woz-redis-deploy\r', // omitted .json -> auto-appends .json
        'n\r', // re-enter instead of confirming
        'woz-redis-final\r', // second name without .json
        'y\r', // confirm saving woz-redis-final.json
      ],
      () => runWizard(work),
    );
    expect(existsSync(join(work, 'woz-redis-deploy.json'))).toBe(false);
    expect(existsSync(join(work, 'woz-redis-final.json'))).toBe(true);
  });

  test('Podman sentinel enforces unique node bindIp, custom hardware, SSH validation, and dryRun', async () => {
    setReddLocale('en');
    const work = makeTmp('redd-wiz-sentinel-');
    await expect(runWizard(work, 'bad.yaml', false)).rejects.toThrow(
      ConfigError,
    );

    const { manifest } = await runWithScriptedTty(
      [
        '2\r', // mode: sentinel
        'prod-ha\r', // name
        ['99\r', '\u00156480\r'], // port retry then valid
        '4\r', // hw: custom
        ['0.1\r', '\u00154\r'], // cpu retry then 4
        ['0.1\r', '\u00158\r'], // mem retry then 8
        ['1\r', '\u001580\r'], // disk retry then 80
        '3\r', // workload: write-heavy
        '4\r', // persistence: hybrid
        '\r', // apps: default
        // Node 1
        '1\r',
        '10.0.0.11\r',
        '\r',
        ['bad ssh target\r', '\u0015ops@10.0.0.11\r'],
        // Node 2 (duplicate bindIp 10.0.0.11 rejected, retries with 10.0.0.12)
        '1\r',
        ['10.0.0.11\r', '\u001510.0.0.12\r'],
        '\r',
        '\r',
        // Node 3
        '1\r',
        '10.0.0.13\r',
        '\r',
        '\r',
      ],
      () => runWizard(work, 'redis-ha.json', true),
    );
    expect(manifest.mode).toBe('sentinel');
    expect(manifest.port).toBe(6480);
    expect(manifest.hardware).toEqual({
      cpuCores: 4,
      memoryGb: 8,
      diskGb: 80,
      workload: 'write-heavy',
    });
    expect(manifest.nodes).toHaveLength(3);
    expect(manifest.nodes?.[0]?.sshTarget).toBe('ops@10.0.0.11');
    expect(manifest.nodes?.[1]?.bindIp).toBe('10.0.0.12');
    expect(existsSync(join(work, 'redis-ha.json'))).toBe(false);
  });

  test('K8s sentinel collects namespace/storageClass and non-TTY CLI wizard completes dry-run', async () => {
    setReddLocale('en');
    const work = makeTmp('redd-wiz-k8s-');
    const { manifest: k8sManifest } = await runWithScriptedTty(
      [
        '4\r', // mode: k8s-sentinel
        'k8s-cache\r',
        '\r',
        '3\r', // hw: 4c8g
        '4\r', // workload: read-heavy
        '2\r', // persistence: aof
        '\r',
        'redis-ns\r', // namespace
        'fast-ssd\r', // storageClass
        'n\r', // one-off (skip saving)
      ],
      () => runWizard(work),
    );
    expect(k8sManifest.mode).toBe('k8s-sentinel');
    expect(k8sManifest.k8s).toEqual({
      namespace: 'redis-ns',
      storageClass: 'fast-ssd',
      podAntiAffinity: 'hard',
    });

    const home = makeTmp('redd-wiz-home-');
    const cliWork = makeTmp('redd-wiz-cli-');
    const piped = ['3', 'demo', '', '1', '1', '1', '', 'data', ''].join('\n');
    const res = spawnSync(
      process.execPath,
      [SRC_CLI, 'wizard', '--dry-run', '--lang', 'en'],
      {
        cwd: cliWork,
        env: buildIsolatedEnv(home),
        encoding: 'utf8',
        input: `${piped}\n`,
        stdio: ['pipe', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(res.status).toBe(0);
    expect(/[\u4e00-\u9fff]/.test(res.stdout)).toBe(false);
    expect(res.stdout).toContain('Dry-Run Preview');
  }, 30_000);
});

import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { ConfigError, type DeployManifest, generateBundle } from './index.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-boot-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const sampleManifest = (
  backupDir: string,
  extraApps: DeployManifest['apps'] = [],
): DeployManifest => ({
  mode: 'single',
  name: 'shared',
  hardware: { cpuCores: 1, memoryGb: 2, diskGb: 20, workload: 'cache' },
  persistence: 'memory-only',
  port: 25317,
  apps: [{ name: 'links', user: 'links', keyPrefix: 'links' }, ...extraApps],
  nodes: [{ os: 'macos', bindIp: '127.0.0.1', backupDir, sshTarget: 'woz' }],
});

describe('pre-deployment secret preservation, stale removal warning, and --bootstrap', () => {
  test('preserves existing dist/.env.secrets verbatim across non-sensitive pre-deploy edits, strips stale secrets on incremental/rotate, and supports --bootstrap', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const mPath = join(work, 'redis-shared.json');
    writeFileSync(
      mPath,
      JSON.stringify(sampleManifest('/Users/ops/srv/backups/redis-shared')),
    );

    const r1 = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });
    const secretsPath = join(r1.bundleDirs[0]!, '.env.secrets');
    expect(existsSync(secretsPath)).toBe(true);
    const initialSecretsBody = readFileSync(secretsPath, 'utf8');

    // Pre-deployment fix: update backupDir WITHOUT deleting dist/ -> preserves exact .env.secrets!
    writeFileSync(
      mPath,
      JSON.stringify(sampleManifest('/Users/iyowei/srv/backups/redis-shared')),
    );
    const r2 = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(r2.fingerprint).toBe(r1.fingerprint);
    expect(r2.ephemeralCredentials).toBeUndefined();
    expect(r2.backupDirs[0]).toBe(
      `/Users/iyowei/srv/backups/redis-shared-${r1.fingerprint}`,
    );
    expect(existsSync(secretsPath)).toBe(true);
    expect(readFileSync(secretsPath, 'utf8')).toBe(initialSecretsBody);
    expect(
      r2.warnings.some(
        (w) => w.includes('Preserved') && w.includes('.env.secrets'),
      ),
    ).toBe(true);

    // Incremental app addition makes old .env.secrets stale -> strips it and warns with --bootstrap
    writeFileSync(
      mPath,
      JSON.stringify(
        sampleManifest('/Users/iyowei/srv/backups/redis-shared', [
          { name: 'metrics', user: 'metricsro', readOnly: true },
        ]),
      ),
    );
    const rInc = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(existsSync(secretsPath)).toBe(false);
    expect(
      rInc.warnings.some(
        (w) =>
          w.includes('.env.secrets') &&
          w.includes('--bootstrap') &&
          w.includes('redis-shared.lock.json'),
      ),
    ).toBe(true);

    // Re-run with bootstrap: true -> keeps fingerprint, re-emits .env.secrets + fresh credentials + initial upload
    const rBoot = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      bootstrap: true,
      locale: 'en',
    });
    expect(rBoot.fingerprint).toBe(r1.fingerprint);
    expect(rBoot.bundleDirs).toEqual(r1.bundleDirs);
    expect(rBoot.ephemeralCredentials?.reason).toBe('initial');
    expect(rBoot.ephemeralCredentials?.cleanupHint).toBeTruthy();
    expect(existsSync(secretsPath)).toBe(true);
    expect(readFileSync(secretsPath, 'utf8')).toContain(
      rBoot.ephemeralCredentials!.system!.admin!.password,
    );
    expect(rBoot.nextSteps[0]).not.toContain("--exclude='.env.secrets'");
    expect(rBoot.warnings.some((w) => w.includes('--bootstrap'))).toBe(true);

    // Symlink at .env.secrets must never be preserved across update
    if (process.platform !== 'win32') {
      const outside = join(work, 'outside.txt');
      writeFileSync(outside, 'DO_NOT_COPY\n');
      rmSync(secretsPath);
      symlinkSync(outside, secretsPath);
      const rSym = generateBundle({
        workDir: work,
        manifestPath: mPath,
        globalStateDir: gState,
        locale: 'en',
      });
      expect(existsSync(join(rSym.bundleDirs[0]!, '.env.secrets'))).toBe(false);
    }

    expect(() =>
      generateBundle({
        workDir: work,
        manifestPath: mPath,
        globalStateDir: gState,
        bootstrap: true,
        rotate: 'apps',
        locale: 'en',
      }),
    ).toThrow(ConfigError);
  });

  test('preserves existing K8s create-secret.sh verbatim with 0700 mode on non-sensitive secondary update', () => {
    const work = makeTmp();
    const gState = join(work, '.xdg-state');
    const mPath = join(work, 'redis-k8s.json');
    const k8sManifest: DeployManifest = {
      mode: 'k8s-single',
      name: 'k8sboot',
      apps: [{ name: 'orders', user: 'orderapp', keyPrefix: 'orders:' }],
      k8s: { namespace: 'prod-redis' },
    };
    writeFileSync(mPath, JSON.stringify(k8sManifest));

    const r1 = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });
    const secretSh = join(r1.bundleDirs[0]!, 'create-secret.sh');
    expect(existsSync(secretSh)).toBe(true);
    const body1 = readFileSync(secretSh, 'utf8');

    const r2 = generateBundle({
      workDir: work,
      manifestPath: mPath,
      globalStateDir: gState,
      locale: 'en',
    });
    expect(existsSync(secretSh)).toBe(true);
    expect(readFileSync(secretSh, 'utf8')).toBe(body1);
    if (process.platform !== 'win32') {
      expect(statSync(secretSh).mode % 0o1000).toBe(0o700);
    }
    expect(
      r2.warnings.some(
        (w) => w.includes('Preserved') && w.includes('create-secret.sh'),
      ),
    ).toBe(true);
  });
});

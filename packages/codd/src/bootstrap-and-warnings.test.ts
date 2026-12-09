import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ConfigError, type DeployManifest, generateBundle } from './index.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'codd-boot-')));
  tempDirs.push(dir);
  return dir;
};

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15_000);

const sampleManifest = (
  backupDir: string,
  extraApps: DeployManifest['apps'] = [],
): DeployManifest => ({
  mode: 'single',
  name: 'shared',
  hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32, workload: 'balanced' },
  apps: [{ db: 'orders', user: 'ordersu' }, ...extraApps],
  nodes: [{ os: 'macos', bindIp: '127.0.0.1', backupDir, sshTarget: 'woz' }],
});

describe('首次部署前凭据保留、过期清理告警与 --bootstrap', () => {
  test('纯非敏感二次更新原样保留既有 dist/.env.secrets, 增量/轮换清理过期凭据并提示 --bootstrap', () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'xdg-state');
    const mPath = join(dir, 'mongodb-shared.json');
    writeFileSync(
      mPath,
      JSON.stringify(sampleManifest('/Users/ops/srv/backups'), null, 2),
      'utf8',
    );

    const r1 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
    });
    const secretsPath = join(r1.bundleDirs[0]!, '.env.secrets');
    expect(existsSync(secretsPath)).toBe(true);
    const initialSecretsBody = readFileSync(secretsPath, 'utf8');

    // 部署前修正 backupDir 重跑 -> 原样保留首次 .env.secrets (不作废已存口令)
    writeFileSync(
      mPath,
      JSON.stringify(sampleManifest('/Users/iyowei/srv/backups'), null, 2),
      'utf8',
    );
    const r2 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
    });
    expect(r2.fingerprint).toBe(r1.fingerprint);
    expect(r2.ephemeralCredentials).toBeUndefined();
    expect(r2.backupDirs[0]).toBe(
      `/Users/iyowei/srv/backups/mongo-shared-${r1.fingerprint}`,
    );
    expect(existsSync(secretsPath)).toBe(true);
    expect(readFileSync(secretsPath, 'utf8')).toBe(initialSecretsBody);
    expect(
      r2.warnings.some(
        (w) => w.includes('Preserved') && w.includes('.env.secrets'),
      ),
    ).toBe(true);

    // 增量新增业务库时旧 .env.secrets 已过期 -> 清理并告警指引 --bootstrap
    writeFileSync(
      mPath,
      JSON.stringify(
        sampleManifest('/Users/iyowei/srv/backups', [
          { db: 'analytics', user: 'anau' },
        ]),
        null,
        2,
      ),
      'utf8',
    );
    const rInc = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
    });
    expect(existsSync(secretsPath)).toBe(false);
    expect(
      rInc.warnings.some(
        (w) =>
          w.includes('.env.secrets') &&
          w.includes('--bootstrap') &&
          w.includes('mongodb-shared.lock.json'),
      ),
    ).toBe(true);

    // --bootstrap 保留指纹重出全套初始凭据
    const rBoot = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      bootstrap: true,
      locale: 'en',
    });
    expect(rBoot.fingerprint).toBe(r1.fingerprint);
    expect(rBoot.bundleDirs).toEqual(r1.bundleDirs);
    expect(rBoot.ephemeralCredentials?.reason).toBe('initial');
    expect(existsSync(secretsPath)).toBe(true);
    expect(readFileSync(secretsPath, 'utf8')).toContain(
      rBoot.ephemeralCredentials!.system!.root!.password,
    );
    expect(rBoot.nextSteps[0]).not.toContain("--exclude='.env.secrets'");
    expect(rBoot.warnings.some((w) => w.includes('--bootstrap'))).toBe(true);

    if (process.platform !== 'win32') {
      const outside = join(dir, 'outside.txt');
      writeFileSync(outside, 'DO_NOT_COPY\n');
      rmSync(secretsPath);
      symlinkSync(outside, secretsPath);
      const rSym = generateBundle({
        workDir: dir,
        manifestPath: mPath,
        globalStateDir: stateDir,
        templateDir: SOURCE_TEMPLATE_ROOT,
        locale: 'en',
      });
      expect(existsSync(join(rSym.bundleDirs[0]!, '.env.secrets'))).toBe(false);
    }

    expect(() =>
      generateBundle({
        workDir: dir,
        manifestPath: mPath,
        globalStateDir: stateDir,
        templateDir: SOURCE_TEMPLATE_ROOT,
        bootstrap: true,
        rotate: 'all',
        locale: 'en',
      }),
    ).toThrow(ConfigError);
  });

  test('K8s 纯非敏感二次更新原样保留既有 create-secret.sh 与 0700 权限', () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'xdg-state');
    const mPath = join(dir, 'mongodb-k8s.json');
    const k8sManifest: DeployManifest = {
      mode: 'k8s-single',
      name: 'k8sboot',
      apps: [{ db: 'orders', user: 'ordersu' }],
      k8s: { namespace: 'prod' },
    };
    writeFileSync(mPath, JSON.stringify(k8sManifest, null, 2), 'utf8');

    const r1 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      locale: 'en',
    });
    const secretSh = join(r1.bundleDirs[0]!, 'create-secret.sh');
    expect(existsSync(secretSh)).toBe(true);
    const body1 = readFileSync(secretSh, 'utf8');

    const r2 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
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

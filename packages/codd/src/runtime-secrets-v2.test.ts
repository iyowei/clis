/**
 * `@iyowei/codd` v2 运行期验收测试 (§5.3):
 * 覆盖 Makefile 无顶层 SECRETS、真实 `make check-env`/`add-extra-app`/`apply-secrets`、
 * K8s 二次零明文更新与增量 `patch-secret-apps.sh`、以及 `codd migrate --to` 4 级鉴权与 root 降级。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type DeployManifest,
  MigrateError,
  generateBundle,
  loadCoddMigrationTarget,
} from './index.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (prefix = 'codd-rt-v2-'): string => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  tempDirs.push(dir);
  return dir;
};

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 50,
    });
  }
}, 30_000);

const resolveMakeBin = (): string => {
  if (
    process.platform === 'darwin' &&
    existsSync('/Library/Developer/CommandLineTools/usr/bin/make')
  ) {
    return '/Library/Developer/CommandLineTools/usr/bin/make';
  }
  return '/usr/bin/make';
};

const baseManifest = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'single',
  name: 'shared',
  hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32, workload: 'balanced' },
  apps: [{ db: 'orders', user: 'ordersu' }],
  nodes: [{ os: 'linux', bindIp: '127.0.0.1', backupDir: '/home/ops/bak' }],
  ...overrides,
});

describe('§5.3 Podman Makefile 运行期安全门禁', () => {
  test('Makefile 禁止顶层 -include SECRETS; 真实 make 验证 check-env / add-extra-app / apply-secrets', () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'state');
    const rInit = generateBundle({
      workDir: dir,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      manifest: baseManifest({
        name: 'mktest',
        nodes: [
          {
            os: 'linux',
            bindIp: '127.0.0.1',
            backupDir:
              process.platform === 'win32'
                ? '/home/ops/backups'
                : join(dir, 'backups'),
          },
        ],
      }),
    });
    const bDir = rInit.bundleDirs[0]!;
    const makefile = readFileSync(join(bDir, 'Makefile'), 'utf8');
    expect(makefile).not.toMatch(/^-?include\s+.*SECRETS/m);
    expect(makefile).toContain('add-extra-app:');
    expect(makefile).toContain('apply-secrets:');

    if (process.platform === 'win32') return;
    const makeBin = resolveMakeBin();

    const addOk = spawnSync(makeBin, ['-C', bDir, 'add-extra-app'], {
      input: 'analytics:anau:SuperSecret999\n',
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(addOk.status, addOk.stderr).toBe(0);
    expect(readFileSync(join(bDir, '.env.secrets'), 'utf8')).toContain(
      'MONGO_EXTRA_APPS=analytics:anau:SuperSecret999',
    );
    expect(statSync(join(bDir, '.env.secrets')).mode % 0o1000).toBe(0o600);

    const addDup = spawnSync(makeBin, ['-C', bDir, 'add-extra-app'], {
      input: 'analytics:anau:OtherSecret777\n',
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(addDup.status).not.toBe(0);
    expect(`${addDup.stdout}${addDup.stderr}`).not.toContain('OtherSecret777');

    const applyOk = spawnSync(makeBin, ['-C', bDir, 'apply-secrets'], {
      input: 'MONGO_BACKUP_PASSWORD=RotatedBackupPass456\n',
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(applyOk.status, applyOk.stderr).toBe(0);
    expect(readFileSync(join(bDir, '.env.secrets'), 'utf8')).toContain(
      'MONGO_BACKUP_PASSWORD=RotatedBackupPass456',
    );
    expect(statSync(join(bDir, '.env.secrets')).mode % 0o1000).toBe(0o600);

    const applyBadKey = spawnSync(makeBin, ['-C', bDir, 'apply-secrets'], {
      input: 'EVIL_INJECTED_KEY=SecretShouldNotLeak888\n',
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(applyBadKey.status).not.toBe(0);
    expect(`${applyBadKey.stdout}${applyBadKey.stderr}`).not.toContain(
      'SecretShouldNotLeak888',
    );

    const fakeBin = join(dir, 'bin');
    mkdirSync(fakeBin, { recursive: true });
    for (const binName of ['podman', 'podman-compose']) {
      const fakePath = join(fakeBin, binName);
      writeFileSync(fakePath, '#!/bin/sh\nexit 0\n', { mode: 0o755 });
      chmodSync(fakePath, 0o755);
    }
    const checkEnvPath = `${fakeBin}:${process.env.PATH ?? ''}`;

    // 先验证正常 `.env` + `.env.secrets` 通过 check-env 并收紧 .env.secrets 为 0600
    chmodSync(join(bDir, '.env.secrets'), 0o644);
    const okCheck = spawnSync(makeBin, ['-C', bDir, 'check-env'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, PATH: checkEnvPath },
      timeout: 20_000,
    });
    expect(okCheck.status, `${okCheck.stdout}${okCheck.stderr}`).toBe(0);
    expect(statSync(join(bDir, '.env.secrets')).mode % 0o1000).toBe(0o600);

    const envOrig = readFileSync(join(bDir, '.env'), 'utf8');
    writeFileSync(
      join(bDir, '.env'),
      `${envOrig}\nMONGO_INITDB_ROOT_PASSWORD=LeakedInEnv\n`,
      'utf8',
    );
    const leakCheck = spawnSync(makeBin, ['-C', bDir, 'check-env'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, PATH: checkEnvPath },
      timeout: 20_000,
    });
    expect(leakCheck.status).not.toBe(0);
    expect(`${leakCheck.stdout}${leakCheck.stderr}`).not.toContain(
      'LeakedInEnv',
    );
    expect(`${leakCheck.stdout}${leakCheck.stderr}`).toContain('.env.secrets');
    writeFileSync(join(bDir, '.env'), envOrig, 'utf8');

    const secretsOrig = readFileSync(join(bDir, '.env.secrets'), 'utf8');
    writeFileSync(
      join(bDir, '.env.secrets'),
      secretsOrig.replace(
        /MONGO_EXTRA_APPS=.*/,
        'MONGO_EXTRA_APPS=bad_db:badu:DoNotEchoPwd123:extra',
      ),
      { mode: 0o600 },
    );
    const badExtraCheck = spawnSync(makeBin, ['-C', bDir, 'check-env'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, PATH: checkEnvPath },
      timeout: 20_000,
    });
    expect(badExtraCheck.status).not.toBe(0);
    expect(`${badExtraCheck.stdout}${badExtraCheck.stderr}`).not.toContain(
      'DoNotEchoPwd123',
    );
    expect(`${badExtraCheck.stdout}${badExtraCheck.stderr}`).toContain(
      'MONGO_EXTRA_APPS',
    );

    // 无冒号的原始误填密码亦严禁通过 cut -d: -f1 原样回显
    writeFileSync(
      join(bDir, '.env.secrets'),
      secretsOrig.replace(
        /MONGO_EXTRA_APPS=.*/,
        'MONGO_EXTRA_APPS=RawSecretWithoutColon999',
      ),
      { mode: 0o600 },
    );
    const noColonCheck = spawnSync(makeBin, ['-C', bDir, 'check-env'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, PATH: checkEnvPath },
      timeout: 20_000,
    });
    expect(noColonCheck.status).not.toBe(0);
    expect(`${noColonCheck.stdout}${noColonCheck.stderr}`).not.toContain(
      'RawSecretWithoutColon999',
    );
    expect(`${noColonCheck.stdout}${noColonCheck.stderr}`).toContain(
      '<redacted>',
    );
  }, 60_000);
});

describe('§5.3 K8s 零明文更新与 codd migrate --to 运行期鉴权', () => {
  test('K8s 二次更新不生成 create-secret.sh; 增量新增生成零明文 patch-secret-apps.sh 且通过 bash -n', () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'state');
    const mPath = join(dir, 'mongodb-k8s.json');
    const m1: DeployManifest = {
      mode: 'k8s-single',
      name: 'k8sdb',
      apps: [{ db: 'orders', user: 'ordersu' }],
      k8s: { namespace: 'prod' },
    };
    writeFileSync(mPath, JSON.stringify(m1, null, 2), 'utf8');

    const r1 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const kDir = r1.bundleDirs[0]!;
    expect(existsSync(join(kDir, 'create-secret.sh'))).toBe(true);
    expect(readFileSync(join(kDir, 'deploy.sh'), 'utf8')).toContain('NotFound');

    // 模拟首次部署并清理本地 dist/ 后二次更新 -> 不重新生成 create-secret.sh
    rmSync(kDir, { recursive: true, force: true });
    const r2 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(existsSync(join(r2.bundleDirs[0]!, 'create-secret.sh'))).toBe(false);
    expect(existsSync(join(r2.bundleDirs[0]!, 'patch-secret-apps.sh'))).toBe(
      false,
    );

    const m3: DeployManifest = {
      ...m1,
      apps: [
        { db: 'orders', user: 'ordersu' },
        { db: 'logs', user: 'logsu' },
      ],
    };
    writeFileSync(mPath, JSON.stringify(m3, null, 2), 'utf8');
    const r3 = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const kDir3 = r3.bundleDirs[0]!;
    expect(existsSync(join(kDir3, 'create-secret.sh'))).toBe(false);
    expect(existsSync(join(kDir3, 'patch-secret-apps.sh'))).toBe(true);
    const patchSh = readFileSync(join(kDir3, 'patch-secret-apps.sh'), 'utf8');
    const logsPwd = r3.ephemeralCredentials?.apps?.[0]?.password ?? '';
    expect(logsPwd).toBeTruthy();
    expect(patchSh).not.toContain(logsPwd);
    if (process.platform !== 'win32') {
      const check = spawnSync(
        'bash',
        ['-n', join(kDir3, 'patch-secret-apps.sh')],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(check.status, check.stderr).toBe(0);
    }
  }, 30_000);

  test('codd migrate --to 无业务库密码时阶段 4 降级以 root 验真并发出告警, 缺失 root 密码报 INVALID_ARGUMENT', async () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'state');
    const mPath = join(dir, 'mongodb-mig.json');
    writeFileSync(
      mPath,
      JSON.stringify(
        baseManifest({
          name: 'mig',
          apps: [{ db: 'links', user: 'linksapp' }],
        }),
      ),
      'utf8',
    );
    generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });

    expect(() =>
      loadCoddMigrationTarget({
        manifestPath: mPath,
        workDir: dir,
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        env: {},
      }),
    ).toThrow(MigrateError);

    const verifyUris: string[] = [];
    const sampleItems = [
      {
        name: 'items',
        type: 'collection' as const,
        docCount: 1,
        options: {},
        indexes: [{ name: '_id_', v: 2, key: { _id: 1 } }],
      },
    ];
    const backend: ToolBackend = {
      info: { backend: 'local-bin' },
      requiresRemoteArchiveTransfer: false,
      async runMongoshJson<T>(req: {
        uri: string;
        script: string;
        side: 'source' | 'target';
      }): Promise<T> {
        if (!req.script.includes('buildInfo')) {
          verifyUris.push(req.uri);
          return { db: 'links', collections: sampleItems } as T;
        }
        const isSrc = req.side === 'source';
        return {
          version: isSrc ? '7.0.14' : '9.0.8',
          hello: {
            setName: isSrc ? null : 'rs0',
            hosts: [],
            msg: null,
            isWritablePrimary: true,
            secondary: false,
            primary: null,
          },
          databases: {
            [isSrc ? 'huso' : 'links']: {
              db: isSrc ? 'huso' : 'links',
              collections: isSrc ? sampleItems : [],
              dataSizeBytes: 64,
              storageSizeBytes: 64,
            },
          },
        } as T;
      },
      async runMongodump() {
        return { stderr: '' };
      },
      async runMongorestore() {
        return { stderr: '' };
      },
      async runStreamDumpRestore() {
        return {
          bytesStreamed: 128,
          sha256: 'a'.repeat(64),
          restoreStderr: '',
        };
      },
    };

    const res = await runMigratePipeline(
      {
        source: { kind: 'uri', uri: 'mongodb://127.0.0.1:27017/huso' },
        target: {
          kind: 'codd-manifest',
          manifestPath: mPath,
          workDir: dir,
          env: { CODD_TO_PASSWORD: 'RootOnlySecret123' },
        },
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        stream: true,
        minFreeMb: 1,
        locale: 'en',
      },
      { resolveBackend: async () => backend },
    );
    expect(res.ok).toBe(true);
    expect(res.reconciled[0]!.verifiedWithUser).toBe('root');
    expect(res.reconciled[0]!.verifiedWithAuthSource).toBe('admin');
    expect(verifyUris[0]).toContain('root:');
    expect(res.warnings.some((w) => w.includes('CODD_TO_APP_PASSWORD'))).toBe(
      true,
    );
  });
});

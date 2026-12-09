/**
 * `@iyowei/codd` v2 无敏状态与分权凭据架构 §5.1 & §5.2 验收测试:
 * 覆盖零明文落盘红线、4 场景一次性凭据矩阵、主库锚定、多实例同目录隔离、跨目录复用与前缀去重。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ConfigError, type DeployManifest, generateBundle } from './index.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (prefix = 'codd-v2-'): string => {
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

const collectAllFiles = (dir: string): string[] => {
  const out: string[] = [];
  if (!existsSync(dir)) return out;
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    const st = statSync(p);
    if (st.isDirectory()) out.push(...collectAllFiles(p));
    else if (st.isFile()) out.push(p);
  }
  return out;
};

const collectSecrets = (res: ReturnType<typeof generateBundle>): string[] => {
  const ec = res.ephemeralCredentials;
  if (!ec) return [];
  const out: string[] = [];
  if (ec.keyFile) out.push(ec.keyFile);
  if (ec.system) {
    for (const acc of Object.values(ec.system)) {
      if (acc.password) out.push(acc.password);
    }
  }
  if (ec.apps) {
    for (const app of ec.apps) {
      if (app.password) out.push(app.password);
    }
  }
  return out;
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

describe('§5.1 安全红线: 零明文落盘、4 场景矩阵、主库锚定与清单告警', () => {
  test('锁文件/全局索引/二次更新产物 100% 零明文凭据, 且 4 场景 ephemeralCredentials 精确触发', () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'xdg-state');
    const mPath = join(dir, 'mongodb-shared.json');
    const m1 = baseManifest({
      mode: 'replica-set',
      nodes: [
        { os: 'linux', bindIp: '10.8.0.11', backupDir: '/home/ops/bak' },
        { os: 'linux', bindIp: '10.8.0.12', backupDir: '/home/ops/bak' },
        { os: 'linux', bindIp: '10.8.0.13', backupDir: '/home/ops/bak' },
      ],
    });
    writeFileSync(mPath, JSON.stringify(m1, null, 2), 'utf8');

    // 场景 0: --dry-run 绝不返回 ephemeralCredentials 且零写盘
    const rDry = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      dryRun: true,
    });
    expect(rDry.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(dir, 'mongodb-shared.lock.json'))).toBe(false);
    expect(existsSync(join(dir, 'dist'))).toBe(false);

    // 场景 1: 首次创建 -> ephemeralCredentials(initial) + .env.secrets (0600)
    const rInit = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rInit.ephemeralCredentials?.reason).toBe('initial');
    expect(rInit.ephemeralCredentials?.system?.root?.password).toBeTruthy();
    expect(rInit.ephemeralCredentials?.system?.backup?.password).toBeTruthy();
    expect(rInit.ephemeralCredentials?.keyFile).toBeTruthy();
    expect(rInit.ephemeralCredentials?.apps).toHaveLength(1);
    expect(existsSync(join(dir, '.codd-state'))).toBe(false);

    const initSecrets = collectSecrets(rInit);
    expect(initSecrets.length).toBeGreaterThanOrEqual(4);
    const lockText = readFileSync(rInit.lockFile, 'utf8');
    const indexText = readFileSync(rInit.globalIndexFile, 'utf8');
    for (const s of initSecrets) {
      expect(lockText).not.toContain(s);
      expect(indexText).not.toContain(s);
    }
    for (const bDir of rInit.bundleDirs) {
      expect(existsSync(join(bDir, '.env.secrets'))).toBe(true);
      expect(readFileSync(join(bDir, '.env'), 'utf8')).not.toContain(
        'MONGO_INITDB_ROOT_PASSWORD',
      );
      if (process.platform !== 'win32') {
        expect(statSync(join(bDir, '.env.secrets')).mode % 0o1000).toBe(0o600);
      }
    }

    // 场景 2: 首次上线清理 dist/ 后的二次更新 (无新账号) -> dist/ 零 .env.secrets 且零任何初始密码残留, ephemeralCredentials=undefined
    rmSync(join(dir, 'dist'), { recursive: true, force: true });
    const m2 = {
      ...m1,
      hardware: {
        cpuCores: 4,
        memoryGb: 8,
        diskGb: 100,
        workload: 'balanced' as const,
      },
    };
    writeFileSync(mPath, JSON.stringify(m2, null, 2), 'utf8');
    const rUpdate = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rUpdate.fingerprint).toBe(rInit.fingerprint);
    expect(rUpdate.ephemeralCredentials).toBeUndefined();
    for (const f of collectAllFiles(join(dir, 'dist'))) {
      expect(f.endsWith('.env.secrets')).toBe(false);
      expect(f.endsWith('.credentials.txt')).toBe(false);
      const body = readFileSync(f, 'utf8');
      for (const s of initSecrets) expect(body).not.toContain(s);
    }

    // 场景 3: 增量新增业务库 -> ephemeralCredentials 仅含新增库, dist/ 仍零 .env.secrets
    const m3 = {
      ...m2,
      apps: [
        { db: 'analytics', user: 'anau' }, // 故意把新库放第 0 位, 验主库锚定不被挪动!
        { db: 'orders', user: 'ordersu' },
      ],
    };
    writeFileSync(mPath, JSON.stringify(m3, null, 2), 'utf8');
    const rInc = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rInc.ephemeralCredentials?.reason).toBe('incremental');
    expect(rInc.ephemeralCredentials?.system).toBeUndefined();
    expect(rInc.ephemeralCredentials?.keyFile).toBeUndefined();
    expect(rInc.ephemeralCredentials?.apps?.map((a) => a.id)).toEqual([
      'analytics',
    ]);
    // 主库 orders 依然锚定在 MONGO_APP_DATABASE
    const envAfterReorder = readFileSync(
      join(rInc.bundleDirs[0]!, '.env'),
      'utf8',
    );
    expect(envAfterReorder).toContain('MONGO_APP_DATABASE=orders');
    expect(existsSync(join(rInc.bundleDirs[0]!, '.env.secrets'))).toBe(false);

    // 删除主业务库必须抛 ConfigError
    const mDropPrimary = { ...m3, apps: [{ db: 'analytics', user: 'anau' }] };
    writeFileSync(mPath, JSON.stringify(mDropPrimary, null, 2), 'utf8');
    expect(() =>
      generateBundle({
        workDir: dir,
        manifestPath: mPath,
        globalStateDir: stateDir,
        templateDir: SOURCE_TEMPLATE_ROOT,
      }),
    ).toThrow(ConfigError);

    // 移除非主业务库 analytics -> 放行但告警提醒清理服务器 .env.secrets
    writeFileSync(mPath, JSON.stringify(m2, null, 2), 'utf8');
    const rRemoved = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rRemoved.warnings.some((w) => w.includes('analytics'))).toBe(true);

    // 场景 4a: --rotate 只轮换 apps + backup, 绝不生成 root / keyFile, 不写 .env.secrets
    const rRot = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      rotate: 'apps',
    });
    expect(rRot.ephemeralCredentials?.reason).toBe('rotate');
    expect(rRot.ephemeralCredentials?.system?.root).toBeUndefined();
    expect(rRot.ephemeralCredentials?.keyFile).toBeUndefined();
    expect(rRot.ephemeralCredentials?.system?.backup?.password).toBeTruthy();
    expect(existsSync(join(rRot.bundleDirs[0]!, '.env.secrets'))).toBe(false);

    // 场景 4b: --rotate-all 生成全套 (含 root + keyFile), 但仍不写 .env.secrets
    const rRotAll = generateBundle({
      workDir: dir,
      manifestPath: mPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      rotate: 'all',
    });
    expect(rRotAll.ephemeralCredentials?.reason).toBe('rotate-all');
    expect(rRotAll.ephemeralCredentials?.system?.root?.password).toBeTruthy();
    expect(rRotAll.ephemeralCredentials?.keyFile).toBeTruthy();
    expect(existsSync(join(rRotAll.bundleDirs[0]!, '.env.secrets'))).toBe(
      false,
    );

    // 清单含明文密码时在正常与 --dry-run 下都发出告警
    const mPlain = baseManifest({
      name: 'plainwarn',
      auth: { rootPassword: 'PlainRootPassword123' },
    });
    const rPlainDry = generateBundle({
      workDir: dir,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      manifest: mPlain,
      dryRun: true,
    });
    expect(
      rPlainDry.warnings.some((w) => w.includes('auth.rootPassword')),
    ).toBe(true);
  });
});

describe('§5.2 多实例同目录隔离、跨目录复用与前缀去重', () => {
  test('同目录同 name 多清单各持独立伴生锁与指纹; 不同 cwd 运行同一清单复用伴生锁; 前缀自动去重', () => {
    const dir = makeTempDir();
    const otherCwd = makeTempDir('codd-other-cwd-');
    const stateDir = join(dir, 'state');

    const mA = join(dir, 'mongodb-shared-hz.json');
    const mB = join(dir, 'mongodb-shared-sh.json');
    writeFileSync(
      mA,
      JSON.stringify(baseManifest({ name: 'shared', port: 27117 })),
      'utf8',
    );
    writeFileSync(
      mB,
      JSON.stringify(baseManifest({ name: 'shared', port: 27118 })),
      'utf8',
    );

    const rA = generateBundle({
      workDir: dir,
      manifestPath: mA,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const rB = generateBundle({
      workDir: dir,
      manifestPath: mB,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rA.lockFile).toBe(join(dir, 'mongodb-shared-hz.lock.json'));
    expect(rB.lockFile).toBe(join(dir, 'mongodb-shared-sh.lock.json'));
    expect(rA.fingerprint).not.toBe(rB.fingerprint);

    // 从另一 cwd 运行同一绝对路径清单 -> 复用原伴生锁与原指纹, 不在 otherCwd 留锁
    const rFromOther = generateBundle({
      workDir: otherCwd,
      manifestPath: mA,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rFromOther.fingerprint).toBe(rA.fingerprint);
    expect(rFromOther.lockFile).toBe(rA.lockFile);
    expect(readdirSync(otherCwd)).toEqual([]);

    // 前缀去重: name='mongo' -> mongo-<fp>; name='mongodb-prod' -> mongo-prod-<fp>
    const rDedupe1 = generateBundle({
      workDir: dir,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      manifest: baseManifest({ name: 'mongo', port: 27119 }),
    });
    expect(basename(rDedupe1.bundleDirs[0]!)).toBe(
      `mongo-${rDedupe1.fingerprint}`,
    );
    const rDedupe2 = generateBundle({
      workDir: dir,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
      manifest: baseManifest({ name: 'mongodb-prod', port: 27120 }),
    });
    expect(basename(rDedupe2.bundleDirs[0]!)).toBe(
      `mongo-prod-${rDedupe2.fingerprint}`,
    );
  });

  test('--global-only 首次落盘锁文件名与指纹严格一致; auth.existingSecret 零凭据且不产出 patch-secret-apps.sh; 二次改 backupDir/stackDir 生效', () => {
    const dir = makeTempDir();
    const stateDir = join(dir, 'state');
    const outDir = join(dir, 'dist');

    // 1. --global-only lock filename matches its own fingerprint
    const rGlobal = generateBundle({
      workDir: dir,
      outDir,
      globalStateDir: stateDir,
      globalOnly: true,
      templateDir: SOURCE_TEMPLATE_ROOT,
      manifest: baseManifest({ name: 'gonly', port: 27131 }),
    });
    expect(basename(rGlobal.lockFile)).toBe(`${rGlobal.fingerprint}.lock.json`);
    const gLock = JSON.parse(readFileSync(rGlobal.lockFile, 'utf8')) as {
      fingerprint: string;
    };
    expect(gLock.fingerprint).toBe(rGlobal.fingerprint);
    const gIndex = JSON.parse(
      readFileSync(rGlobal.globalIndexFile, 'utf8'),
    ) as { entries: Record<string, { lockPath: string }> };
    expect(gIndex.entries[rGlobal.fingerprint]?.lockPath).toBe(
      rGlobal.lockFile,
    );

    // 2. auth.existingSecret suppresses ephemeralCredentials, create-secret.sh & patch-secret-apps.sh
    const extPath = join(dir, 'mongodb-ext.json');
    const extManifest1: DeployManifest = {
      mode: 'k8s-single',
      name: 'extdb',
      apps: [{ db: 'orders', user: 'ordersu' }],
      auth: { existingSecret: 'vault-mongo-secret' },
      k8s: { namespace: 'prod' },
    };
    writeFileSync(extPath, JSON.stringify(extManifest1), 'utf8');
    const rExt1 = generateBundle({
      workDir: dir,
      manifestPath: extPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rExt1.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(rExt1.bundleDirs[0]!, 'create-secret.sh'))).toBe(
      false,
    );

    writeFileSync(
      extPath,
      JSON.stringify({
        ...extManifest1,
        apps: [
          { db: 'orders', user: 'ordersu' },
          { db: 'billing', user: 'billu' },
        ],
      }),
      'utf8',
    );
    const rExt2 = generateBundle({
      workDir: dir,
      manifestPath: extPath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rExt2.ephemeralCredentials).toBeUndefined();
    expect(existsSync(join(rExt2.bundleDirs[0]!, 'patch-secret-apps.sh'))).toBe(
      false,
    );

    // 3. Secondary update respects explicit backupDir / stackDir edits while preserving fingerprint & bundleDirName
    const movePath = join(dir, 'mongodb-move.json');
    const moveM1 = baseManifest({
      name: 'move',
      port: 27132,
      nodes: [
        {
          os: 'linux',
          bindIp: '127.0.0.1',
          backupDir: '/var/backups/old',
          stackDir: '/opt/stacks/old',
        },
      ],
    });
    writeFileSync(movePath, JSON.stringify(moveM1), 'utf8');
    const rMove1 = generateBundle({
      workDir: dir,
      manifestPath: movePath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    const moveM2: DeployManifest = {
      ...moveM1,
      nodes: [
        {
          os: 'linux',
          bindIp: '127.0.0.1',
          backupDir: '/mnt/nvme/backups',
          stackDir: '/srv/stacks-v2',
        },
      ],
    };
    writeFileSync(movePath, JSON.stringify(moveM2), 'utf8');
    const rMove2 = generateBundle({
      workDir: dir,
      manifestPath: movePath,
      globalStateDir: stateDir,
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    expect(rMove2.fingerprint).toBe(rMove1.fingerprint);
    expect(rMove2.backupDirs[0]).toBe(
      `/mnt/nvme/backups/mongo-move-${rMove1.fingerprint}`,
    );
    expect(rMove2.nextSteps.join('\n')).toContain(
      `/srv/stacks-v2/mongo-move-${rMove1.fingerprint}`,
    );
  });
});

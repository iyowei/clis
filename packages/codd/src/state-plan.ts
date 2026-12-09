/**
 * `codd` 四场景无敏状态机与凭据计划器 (内部模块):
 * 1. 首次创建 / `--new-fingerprint`: 生成全套凭据并允许产出首次 `.env.secrets` / `create-secret.sh`
 * 2. 二次无敏更新: 零新凭据、`dist/` 100% 无敏、`ephemeralCredentials` 严格省略
 * 3. 增量新增业务库: 仅给新增库生成一次性凭据、`dist/` 100% 无敏
 * 4. `--rotate` / `--rotate-all`: 仅生成受控/全量一次性凭据、`dist/` 100% 无敏 (绝不覆盖线上 `.env.secrets`)
 */
import {
  type CoddAppDiff,
  type CoddInstanceLockV2,
  diffCoddApps,
} from '@iyowei/db-state';

import { type CoddLocale, loc } from './locale.ts';
import {
  randomAlnumSecret,
  randomFingerprint,
  randomKeyFile,
} from './state.ts';
import {
  type AppInput,
  ConfigError,
  type DeployManifest,
  type EphemeralCredentialReason,
  type InstanceLock,
  type RotateMode,
} from './types.ts';

export type GenerationScenario =
  'initial' | 'update' | 'incremental' | 'rotate' | 'rotate-all';

export interface CoddCredentialPlan {
  scenario: GenerationScenario;
  /** 仅无伴生锁或显式 `--new-fingerprint` 时为 true (决定是否重新派生指纹与目录锚点; `--bootstrap` 保留原指纹时为 false) */
  isFreshFingerprint: boolean;
  fingerprint: string;
  rootUsername: string;
  backupUsername: string;
  /** 按首次主业务库锚定重排后的有效应用列表 (主库恒在索引 0) */
  orderedApps: AppInput[];
  primaryAppDb: string;
  /** 仅首次场景为 true (允许写出 `.env.secrets` 或 K8s `create-secret.sh`) */
  emitSecrets: boolean;
  ephemeralReason?: EphemeralCredentialReason;
  /** 本次新生成的凭据 (仅非空字段对应本次新生成项, 绝不落盘锁文件) */
  generatedRootPassword?: string;
  generatedBackupPassword?: string;
  generatedKeyFile?: string;
  generatedAppPasswords: Record<string, string>;
  appDiff: CoddAppDiff;
  /** 用于写锁前物理红线扫描的本次全部明文值 */
  forbiddenSecrets: string[];
  warnings: string[];
}

const reorderWithPrimaryFirst = (
  apps: readonly AppInput[],
  primaryAppDb: string,
): AppInput[] => {
  const primary = apps.find((a) => a.db === primaryAppDb);
  if (!primary) return [...apps];
  return [primary, ...apps.filter((a) => a.db !== primaryAppDb)];
};

const collectSecrets = (plan: {
  generatedRootPassword?: string;
  generatedBackupPassword?: string;
  generatedKeyFile?: string;
  generatedAppPasswords: Record<string, string>;
}): string[] => {
  const out: string[] = [];
  if (plan.generatedRootPassword) out.push(plan.generatedRootPassword);
  if (plan.generatedBackupPassword) out.push(plan.generatedBackupPassword);
  if (plan.generatedKeyFile) out.push(plan.generatedKeyFile);
  for (const pwd of Object.values(plan.generatedAppPasswords)) {
    if (pwd) out.push(pwd);
  }
  return out;
};

/** 基于现有伴生锁 (或 null)、清单与旗标推导本次生成场景与一次性凭据计划 */
export function planCoddCredentials(opts: {
  prevLock: InstanceLock | null;
  manifest: DeployManifest;
  rotate: RotateMode;
  newFingerprint: boolean;
  bootstrap?: boolean;
  reservedFingerprint?: string;
  locale?: CoddLocale;
}): CoddCredentialPlan {
  const {
    prevLock,
    manifest,
    rotate,
    newFingerprint,
    bootstrap = false,
    reservedFingerprint,
    locale,
  } = opts;
  if (bootstrap && rotate !== 'none') {
    throw new ConfigError(
      loc(
        locale,
        '--bootstrap 仅用于尚未首次部署的实例重新生成初始凭据, 不能与 --rotate / --rotate-all 同时使用',
        '--bootstrap is only for re-emitting initial bundles before first deployment and cannot be combined with --rotate or --rotate-all',
      ),
    );
  }
  const warnings: string[] = [];
  const isFreshFingerprint = prevLock === null || newFingerprint;
  const isInitial = isFreshFingerprint || bootstrap;

  const rootUsername =
    manifest.auth?.rootUsername ??
    (!isFreshFingerprint ? prevLock.rootUsername : undefined) ??
    'root';
  const backupUsername =
    manifest.auth?.backupUsername ??
    (!isFreshFingerprint ? prevLock.backupUsername : undefined) ??
    'backup';

  const appDiff = diffCoddApps(
    isInitial ? null : (prevLock as CoddInstanceLockV2),
    manifest.apps.map((a) => ({ db: a.db, user: a.user })),
  );

  if (!isInitial && appDiff.primaryMissing) {
    throw new ConfigError(
      loc(
        locale,
        `主业务库 '${prevLock.primaryAppDb}' 已在伴生锁中锚定 (对应服务器 .env.secrets 的 MONGO_APP_PASSWORD), 不能直接从清单删除。如需彻底重建请保留主库或显式传 --new-fingerprint 部署全新实例`,
        `Primary app database '${prevLock.primaryAppDb}' is anchored in the lock file (bound to server MONGO_APP_PASSWORD) and cannot be removed directly. Keep it in apps[] or pass --new-fingerprint for a fresh instance`,
      ),
    );
  }

  let primaryAppDb = manifest.apps[0]!.db;
  if (
    !isFreshFingerprint &&
    manifest.apps.some((a) => a.db === prevLock.primaryAppDb)
  ) {
    primaryAppDb = prevLock.primaryAppDb;
  }
  const orderedApps = reorderWithPrimaryFirst(manifest.apps, primaryAppDb);
  const fingerprint = isFreshFingerprint
    ? (reservedFingerprint ?? randomFingerprint())
    : prevLock.fingerprint;

  if (!isInitial && appDiff.removed.length > 0) {
    const removedList = appDiff.removed.map((a) => a.db).join(', ');
    warnings.push(
      loc(
        locale,
        `清单移除了伴生锁中已有的附加业务库 (${removedList}): 服务器 .env.secrets 中 MONGO_EXTRA_APPS 仍含该条目且 backup.ts 会继续备份; 如需彻底下线请手动清理服务器 .env.secrets 并在 mongosh 中删除对应账号`,
        `Manifest removed previously provisioned extra app(s) (${removedList}): server .env.secrets still lists them in MONGO_EXTRA_APPS and backup.ts will continue backing them up; remove them from server .env.secrets and drop users via mongosh to decommission`,
      ),
    );
  }
  if (!isInitial && appDiff.userChanged.length > 0 && rotate === 'none') {
    const changed = appDiff.userChanged
      .map((c) => `${c.db} (${c.prevUser} -> ${c.nextUser})`)
      .join(', ');
    warnings.push(
      loc(
        locale,
        `检测到已有业务库用户名变更 (${changed}): 请通过 --rotate 生成新凭据, 或在服务器通过 make apply-secrets 更新 .env.secrets 后执行 make init 同步新账号`,
        `Detected username change for existing app(s) (${changed}): run with --rotate to mint new credentials or update .env.secrets via 'make apply-secrets' and run 'make init'`,
      ),
    );
  }

  const generatedAppPasswords: Record<string, string> = Object.create(
    null,
  ) as Record<string, string>;
  let generatedRootPassword: string | undefined;
  let generatedBackupPassword: string | undefined;
  let generatedKeyFile: string | undefined;
  let scenario: GenerationScenario;
  let ephemeralReason: EphemeralCredentialReason | undefined;
  let emitSecrets = false;
  const usesExternalSecret =
    (manifest.mode === 'k8s-single' || manifest.mode === 'k8s-rs') &&
    Boolean(
      manifest.k8s?.existingSecret?.trim() ||
      manifest.auth?.existingSecret?.trim(),
    );

  if (usesExternalSecret) {
    scenario = isInitial ? 'initial' : 'update';
  } else if (isInitial) {
    scenario = 'initial';
    ephemeralReason = 'initial';
    emitSecrets = true;
    if (bootstrap && !isFreshFingerprint) {
      warnings.push(
        loc(
          locale,
          `已启用 --bootstrap: 保留既有指纹 ${fingerprint} 并重新生成全套初始凭据与 .env.secrets / create-secret.sh。仅适用于尚未首次部署到服务器的实例; 若服务器已在线运行, 严禁覆盖远端凭据文件, 请改用 --rotate / --rotate-all`,
          `--bootstrap enabled: retained fingerprint ${fingerprint} and re-emitted a full initial credential set (.env.secrets / create-secret.sh). Use ONLY before first deployment; never overwrite live server secrets — use --rotate or --rotate-all instead`,
        ),
      );
    }
    generatedRootPassword =
      manifest.auth?.rootPassword ?? randomAlnumSecret(12);
    generatedBackupPassword =
      manifest.auth?.backupPassword ?? randomAlnumSecret(12);
    const needKeyFile =
      manifest.mode === 'replica-set' ||
      manifest.mode === 'k8s-rs' ||
      manifest.mode === 'k8s-single' ||
      (manifest.auth?.keyFile?.trim() ?? '') !== '';
    if (needKeyFile) {
      generatedKeyFile = manifest.auth?.keyFile?.trim() || randomKeyFile();
    }
    for (const app of orderedApps) {
      generatedAppPasswords[app.db] = app.password ?? randomAlnumSecret(12);
    }
  } else if (rotate === 'all') {
    scenario = 'rotate-all';
    ephemeralReason = 'rotate-all';
    warnings.push(
      loc(
        locale,
        '已启用 --rotate-all 生成含 root 与 keyFile 在内的全套新凭据: dist/ 不包含 .env.secrets 以防误覆盖线上卷; 请仅在受控切换窗口通过 make apply-secrets 与集群内改密完成轮换',
        '--rotate-all minted a full credential set including root and keyFile; dist/ omits .env.secrets to protect live volumes — apply only via controlled rotation (make apply-secrets + in-cluster password update)',
      ),
    );
    generatedRootPassword =
      manifest.auth?.rootPassword ?? randomAlnumSecret(12);
    generatedBackupPassword =
      manifest.auth?.backupPassword ?? randomAlnumSecret(12);
    generatedKeyFile = manifest.auth?.keyFile?.trim() || randomKeyFile();
    for (const app of orderedApps) {
      generatedAppPasswords[app.db] = app.password ?? randomAlnumSecret(12);
    }
  } else if (rotate === 'apps') {
    scenario = 'rotate';
    ephemeralReason = 'rotate';
    // 铁律: --rotate 绝不动 rootPassword 与 keyFile
    generatedBackupPassword =
      manifest.auth?.backupPassword ?? randomAlnumSecret(12);
    for (const app of orderedApps) {
      generatedAppPasswords[app.db] = app.password ?? randomAlnumSecret(12);
    }
  } else if (appDiff.added.length > 0) {
    scenario = 'incremental';
    ephemeralReason = 'incremental';
    const addedSet = new Set(appDiff.added.map((a) => a.db));
    for (const app of orderedApps) {
      if (addedSet.has(app.db)) {
        generatedAppPasswords[app.db] = app.password ?? randomAlnumSecret(12);
      }
    }
  } else {
    scenario = 'update';
  }

  return {
    scenario,
    isFreshFingerprint,
    fingerprint,
    rootUsername,
    backupUsername,
    orderedApps,
    primaryAppDb,
    emitSecrets,
    ...(ephemeralReason !== undefined ? { ephemeralReason } : {}),
    ...(generatedRootPassword !== undefined ? { generatedRootPassword } : {}),
    ...(generatedBackupPassword !== undefined
      ? { generatedBackupPassword }
      : {}),
    ...(generatedKeyFile !== undefined ? { generatedKeyFile } : {}),
    generatedAppPasswords,
    appDiff,
    forbiddenSecrets: collectSecrets({
      generatedRootPassword,
      generatedBackupPassword,
      generatedKeyFile,
      generatedAppPasswords,
    }),
    warnings,
  };
}

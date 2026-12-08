/**
 * `redd` 四场景无敏状态机与凭据计划器 (内部模块):
 * 1. 首次创建 / `--new-fingerprint`: 生成全套系统与业务 ACL 凭据并允许产出首次 `.env.secrets` / `create-secret.sh`
 * 2. 二次无敏更新: 零新凭据、`dist/` 100% 无敏、`ephemeralCredentials` 严格省略
 * 3. 增量新增业务 ACL 角色: 仅给新增角色生成一次性凭据、`dist/` 100% 无敏
 * 4. `--rotate` / `--rotate-all`:
 *    - `--rotate` (`apps`): 仅轮换 `apps[]` + `backup` + `probe`, 绝不触碰 `admin` / `repl` / `sentinel`
 *    - `--rotate-all` (`all`): 轮换全部账号 (`admin` / `backup` / `probe` / `repl` / `sentinel` / `apps[]`), `dist/` 仍省略 `.env.secrets`
 */
import {
  type ReddAppDiff,
  type ReddInstanceLockV2,
  diffReddApps,
} from '@iyowei/db-state';

import { type ReddLocale, loc } from './locale.ts';
import { randomAlnumSecret, randomFingerprint } from './state.ts';
import {
  ConfigError,
  type DeployManifest,
  type EphemeralCredentialReason,
  type InstanceLock,
  type RotateMode,
} from './types.ts';

export type GenerationScenario =
  'initial' | 'update' | 'incremental' | 'rotate' | 'rotate-all';

export interface ReddCredentialPlan {
  scenario: GenerationScenario;
  fingerprint: string;
  adminUsername: string;
  backupUsername: string;
  probeUsername: string;
  replUsername: string;
  sentinelUsername: string;
  /** 仅首次且非外部托管 Secret 时为 true (允许写出 `.env.secrets` 或 K8s `create-secret.sh`) */
  emitSecrets: boolean;
  ephemeralReason?: EphemeralCredentialReason;
  generatedAdminPassword?: string;
  generatedBackupPassword?: string;
  generatedProbePassword?: string;
  generatedReplPassword?: string;
  generatedSentinelPassword?: string;
  generatedAppPasswords: Record<string, string>;
  appDiff: ReddAppDiff;
  /** 用于写锁前物理红线扫描的本次全部明文值 */
  forbiddenSecrets: string[];
  warnings: string[];
}

const collectSecrets = (plan: {
  generatedAdminPassword?: string;
  generatedBackupPassword?: string;
  generatedProbePassword?: string;
  generatedReplPassword?: string;
  generatedSentinelPassword?: string;
  generatedAppPasswords: Record<string, string>;
}): string[] => {
  const out: string[] = [];
  for (const s of [
    plan.generatedAdminPassword,
    plan.generatedBackupPassword,
    plan.generatedProbePassword,
    plan.generatedReplPassword,
    plan.generatedSentinelPassword,
  ]) {
    if (s) out.push(s);
  }
  for (const pwd of Object.values(plan.generatedAppPasswords)) {
    if (pwd) out.push(pwd);
  }
  return out;
};

const assertDistinctMergedUsers = (opts: {
  manifest: DeployManifest;
  adminUsername: string;
  backupUsername: string;
  probeUsername: string;
  replUsername: string;
  sentinelUsername: string;
  locale?: ReddLocale;
}): void => {
  const { manifest, locale } = opts;
  const systemRoles: ReadonlyArray<readonly [string, string]> = [
    ['admin', opts.adminUsername],
    ['backup', opts.backupUsername],
    ['probe', opts.probeUsername],
    ['repl', opts.replUsername],
    ['sentinel', opts.sentinelUsername],
  ];
  const seen = new Map<string, string>();
  for (const [role, user] of systemRoles) {
    const existing = seen.get(user);
    if (existing !== undefined) {
      throw new ConfigError(
        loc(
          locale,
          `合并伴生锁后的系统 ACL 用户名存在冲突: '${user}' 同时分配给了 ${existing} 与 ${role} (请在清单中显式指定不同的 auth.*Username)`,
          `Merged system ACL username conflict: '${user}' is assigned to both ${existing} and ${role} (set distinct auth.*Username values in manifest)`,
        ),
      );
    }
    seen.set(user, role);
  }
  for (const app of manifest.apps) {
    const conflictRole = seen.get(app.user);
    if (conflictRole !== undefined) {
      throw new ConfigError(
        loc(
          locale,
          `业务角色 '${app.name}' 的 ACL 用户名 '${app.user}' 与合并伴生锁后的系统角色 ${conflictRole} 冲突`,
          `Application '${app.name}' ACL username '${app.user}' conflicts with merged system role '${conflictRole}'`,
        ),
      );
    }
  }
};

const pushDiffWarnings = (
  appDiff: ReddAppDiff,
  rotate: RotateMode,
  warnings: string[],
  locale?: ReddLocale,
): void => {
  if (appDiff.removed.length > 0) {
    const removedList = appDiff.removed.map((a) => a.name).join(', ');
    warnings.push(
      loc(
        locale,
        `清单移除了伴生锁中已有的业务 ACL 角色 (${removedList}): 更新 users.acl.tmpl 并执行 make acl-reload 后该账号将立即吊销, 请同步清理服务器 .env.secrets 中对应 REDIS_APP_PASSWORDS 条目`,
        `Manifest removed previously provisioned app ACL role(s) (${removedList}): syncing users.acl.tmpl and running 'make acl-reload' will revoke them; clean the stale entries from server .env.secrets as well`,
      ),
    );
  }
  if (appDiff.aclChanged.length > 0 && rotate === 'none') {
    const changedList = appDiff.aclChanged.map((c) => c.name).join(', ');
    warnings.push(
      loc(
        locale,
        `检测到已有业务角色 ACL 规则或用户名变更 (${changedList}): 同步 users.acl.tmpl 后请在目标机执行 make acl-reload (Windows 执行 .\\redd.cmd acl-reload) 使新权限生效`,
        `Detected ACL rule or username change for existing role(s) (${changedList}): after syncing users.acl.tmpl, run 'make acl-reload' (or '.\\redd.cmd acl-reload' on Windows) to apply`,
      ),
    );
  }
};

/** 基于现有伴生锁 (或 null)、清单与旗标推导本次生成场景与一次性凭据计划 */
export function planReddCredentials(opts: {
  prevLock: InstanceLock | null;
  manifest: DeployManifest;
  rotate: RotateMode;
  newFingerprint: boolean;
  reservedFingerprint?: string;
  locale?: ReddLocale;
}): ReddCredentialPlan {
  const {
    prevLock,
    manifest,
    rotate,
    newFingerprint,
    reservedFingerprint,
    locale,
  } = opts;
  const warnings: string[] = [];
  const isInitial = prevLock === null || newFingerprint;

  const adminUsername =
    manifest.auth?.adminUsername ??
    (!isInitial ? prevLock.adminUsername : undefined) ??
    'admin';
  const backupUsername =
    manifest.auth?.backupUsername ??
    (!isInitial ? prevLock.backupUsername : undefined) ??
    'backup';
  const probeUsername =
    manifest.auth?.probeUsername ??
    (!isInitial ? prevLock.probeUsername : undefined) ??
    'probe';
  const replUsername =
    manifest.auth?.replUsername ??
    (!isInitial ? prevLock.replUsername : undefined) ??
    'repl';
  const sentinelUsername =
    manifest.auth?.sentinelUsername ??
    (!isInitial ? prevLock.sentinelUsername : undefined) ??
    'sentinel';

  assertDistinctMergedUsers({
    manifest,
    adminUsername,
    backupUsername,
    probeUsername,
    replUsername,
    sentinelUsername,
    locale,
  });

  const appDiff = diffReddApps(
    isInitial ? null : (prevLock as ReddInstanceLockV2),
    manifest.apps.map((a) => ({
      name: a.name,
      user: a.user,
      ...(a.keyPrefix ? { keyPrefix: a.keyPrefix } : {}),
      ...(a.readOnly !== undefined ? { readOnly: a.readOnly } : {}),
    })),
  );
  const fingerprint = isInitial
    ? (reservedFingerprint ?? randomFingerprint())
    : prevLock.fingerprint;

  if (!isInitial) {
    pushDiffWarnings(appDiff, rotate, warnings, locale);
  }

  const generatedAppPasswords: Record<string, string> = Object.create(
    null,
  ) as Record<string, string>;
  let generatedAdminPassword: string | undefined;
  let generatedBackupPassword: string | undefined;
  let generatedProbePassword: string | undefined;
  let generatedReplPassword: string | undefined;
  let generatedSentinelPassword: string | undefined;
  let scenario: GenerationScenario;
  let ephemeralReason: EphemeralCredentialReason | undefined;
  let emitSecrets = false;

  const isK8s =
    manifest.mode === 'k8s-single' || manifest.mode === 'k8s-sentinel';
  const isSentinel =
    manifest.mode === 'sentinel' || manifest.mode === 'k8s-sentinel';
  const usesExternalSecret =
    isK8s &&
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
    generatedAdminPassword =
      manifest.auth?.adminPassword ?? randomAlnumSecret(12);
    generatedBackupPassword =
      manifest.auth?.backupPassword ?? randomAlnumSecret(12);
    generatedProbePassword =
      manifest.auth?.probePassword ?? randomAlnumSecret(12);
    if (isSentinel) {
      generatedReplPassword =
        manifest.auth?.replPassword ?? randomAlnumSecret(12);
      generatedSentinelPassword =
        manifest.auth?.sentinelPassword ?? randomAlnumSecret(12);
    }
    for (const app of manifest.apps) {
      generatedAppPasswords[app.name] = app.password ?? randomAlnumSecret(12);
    }
  } else if (rotate === 'all') {
    scenario = 'rotate-all';
    ephemeralReason = 'rotate-all';
    warnings.push(
      loc(
        locale,
        '已启用 --rotate-all 生成含 admin / repl / sentinel 在内的全套新凭据: dist/ 不包含 .env.secrets 以防误覆盖线上卷; 请在受控切换窗口通过 make apply-secrets 与 make acl-reload 完成平滑轮换 (Sentinel 节点须同步更新后重启)',
        '--rotate-all minted a full credential set including admin, repl, and sentinel; dist/ omits .env.secrets to protect live volumes — apply via controlled rotation (make apply-secrets && make acl-reload; restart Sentinel if enabled)',
      ),
    );
    generatedAdminPassword =
      manifest.auth?.adminPassword ?? randomAlnumSecret(12);
    generatedBackupPassword =
      manifest.auth?.backupPassword ?? randomAlnumSecret(12);
    generatedProbePassword =
      manifest.auth?.probePassword ?? randomAlnumSecret(12);
    if (isSentinel) {
      generatedReplPassword =
        manifest.auth?.replPassword ?? randomAlnumSecret(12);
      generatedSentinelPassword =
        manifest.auth?.sentinelPassword ?? randomAlnumSecret(12);
    }
    for (const app of manifest.apps) {
      generatedAppPasswords[app.name] = app.password ?? randomAlnumSecret(12);
    }
  } else if (rotate === 'apps') {
    scenario = 'rotate';
    ephemeralReason = 'rotate';
    // 铁律: --rotate 绝不动 admin / repl / sentinel
    generatedBackupPassword =
      manifest.auth?.backupPassword ?? randomAlnumSecret(12);
    generatedProbePassword =
      manifest.auth?.probePassword ?? randomAlnumSecret(12);
    for (const app of manifest.apps) {
      generatedAppPasswords[app.name] = app.password ?? randomAlnumSecret(12);
    }
  } else if (appDiff.added.length > 0) {
    scenario = 'incremental';
    ephemeralReason = 'incremental';
    const addedSet = new Set(appDiff.added.map((a) => a.name));
    for (const app of manifest.apps) {
      if (addedSet.has(app.name)) {
        generatedAppPasswords[app.name] = app.password ?? randomAlnumSecret(12);
      }
    }
  } else {
    scenario = 'update';
  }

  return {
    scenario,
    fingerprint,
    adminUsername,
    backupUsername,
    probeUsername,
    replUsername,
    sentinelUsername,
    emitSecrets,
    ...(ephemeralReason !== undefined ? { ephemeralReason } : {}),
    ...(generatedAdminPassword !== undefined ? { generatedAdminPassword } : {}),
    ...(generatedBackupPassword !== undefined
      ? { generatedBackupPassword }
      : {}),
    ...(generatedProbePassword !== undefined ? { generatedProbePassword } : {}),
    ...(generatedReplPassword !== undefined ? { generatedReplPassword } : {}),
    ...(generatedSentinelPassword !== undefined
      ? { generatedSentinelPassword }
      : {}),
    generatedAppPasswords,
    appDiff,
    forbiddenSecrets: collectSecrets({
      generatedAdminPassword,
      generatedBackupPassword,
      generatedProbePassword,
      generatedReplPassword,
      generatedSentinelPassword,
      generatedAppPasswords,
    }),
    warnings,
  };
}

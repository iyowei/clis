/**
 * Kubernetes (Helm) 自包含部署包渲染器 (内部模块, 不进入公开 `.d.ts`):
 * 支持 `k8s-single` (1 副本 StatefulSet) 与 `k8s-sentinel` (3 副本 Redis StatefulSet + 3 副本 Sentinel StatefulSet)。
 * 物理铁律: 仅「首次创建且未指定 existingSecret」时写出 `create-secret.sh` (`0700`) 且 `deploy.sh` 仅在 Secret
 * 明确 `NotFound` 时执行; 二次更新 / 增量新增 / 轮换 / `existingSecret` 100% 省略 `create-secret.sh`,
 * 增量新增场景提供零明文 `patch-secret-apps.sh` (从 stdin/TTY 读取新角色口令并补丁合并 Secret `users.acl`)。
 */
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

import { formatDefaultReleaseName } from '@iyowei/db-state';

import { formatAppAclRuleSuffix, renderUsersAclPlaintext } from './acl.ts';
import { readTemplateFile, resolveTemplateFilePath } from './assets.ts';
import { escapePosixSingleQuoted } from './emit-podman-helpers.ts';
import type { ComputedSizing } from './formulas.ts';
import { type ReddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import type { ReddCredentialPlan } from './state-plan.ts';
import { assertSafeStateDir, writeSecretFile } from './state.ts';
import type {
  DeployManifest,
  InstanceLock,
  K8sTargetSummary,
} from './types.ts';

export interface K8sEmitContext {
  helmTplDir: string;
  outDir: string;
  stagingOutDir?: string;
  deployId: string;
  manifest: DeployManifest;
  sizing: ComputedSizing;
  plan: ReddCredentialPlan;
  prevLock: InstanceLock | null;
  bundleDirs: string[];
  nextSteps: string[];
  locale?: ReddLocale;
  platform?: NodeJS.Platform;
}

export interface K8sEmitOutput {
  target: K8sTargetSummary;
  appUrisByName: Record<string, string[]>;
  emittedCreateSecret: boolean;
}

const writeLf = (targetPath: string, content: string): void => {
  writeFileSync(targetPath, content.replaceAll('\r\n', '\n'), 'utf8');
};

const copyPortableHelmChart = (
  helmTplDir: string,
  targetChartDir: string,
): void => {
  mkdirSync(join(targetChartDir, 'templates'), { recursive: true });
  writeLf(
    join(targetChartDir, 'Chart.yaml'),
    readTemplateFile(helmTplDir, 'Chart.yaml'),
  );
  writeLf(
    join(targetChartDir, 'values.yaml'),
    readTemplateFile(helmTplDir, 'values.yaml'),
  );

  const helmIgnoreSrc = resolveTemplateFilePath(helmTplDir, '.helmignore');
  if (existsSync(helmIgnoreSrc)) {
    writeLf(
      join(targetChartDir, '.helmignore'),
      readFileSync(helmIgnoreSrc, 'utf8'),
    );
  }

  for (const entry of readdirSync(join(helmTplDir, 'templates'))) {
    if (
      entry.endsWith('.yaml') ||
      entry.endsWith('.tpl') ||
      entry === 'NOTES.txt'
    ) {
      writeLf(
        join(targetChartDir, 'templates', entry),
        readFileSync(join(helmTplDir, 'templates', entry), 'utf8'),
      );
    }
  }
};

/** 解析 K8s 目标摘要 (供 `dryRun` 冲突检测与正式渲染共用, 已有伴生锁时优先沿用原 `releaseName`) */
export const resolveK8sTarget = (opts: {
  manifest: DeployManifest;
  fingerprint: string;
  prevLock: InstanceLock | null;
  newFingerprint: boolean;
}): K8sTargetSummary => {
  const { manifest, fingerprint, prevLock, newFingerprint } = opts;
  const stackPrefix = manifest.stackPrefix ?? 'redis';
  const port = manifest.port ?? 6479;
  const sentinelPort = manifest.sentinelPort ?? 26479;
  const isSentinel = manifest.mode === 'k8s-sentinel';
  const ns = manifest.k8s?.namespace ?? 'data';
  const prevK8s =
    prevLock !== null && !newFingerprint && prevLock.targets[0]?.kind === 'k8s'
      ? prevLock.targets[0]
      : undefined;
  const defaultRelease =
    prevK8s?.releaseName ??
    formatDefaultReleaseName(stackPrefix, manifest.name, fingerprint, 43);
  const releaseName = manifest.k8s?.releaseName ?? defaultRelease;
  const explicitExistingSecret =
    manifest.k8s?.existingSecret?.trim() ||
    manifest.auth?.existingSecret?.trim() ||
    '';
  const usesExternalSecret = explicitExistingSecret.length > 0;
  const secretName = usesExternalSecret
    ? explicitExistingSecret
    : `${releaseName}-auth`;
  const serviceType = manifest.k8s?.serviceType ?? 'ClusterIP';
  const nodePort =
    serviceType === 'NodePort' ? (manifest.k8s?.nodePort ?? 30479) : undefined;
  const sentinelNodePort =
    isSentinel && serviceType === 'NodePort'
      ? (manifest.k8s?.sentinelNodePort ?? 30579)
      : undefined;

  return {
    kind: 'k8s',
    namespace: ns,
    releaseName,
    secretName,
    usesExternalSecret,
    port,
    ...(nodePort !== undefined ? { nodePort } : {}),
    ...(isSentinel ? { sentinelPort } : {}),
    ...(sentinelNodePort !== undefined ? { sentinelNodePort } : {}),
  };
};

const buildNotFoundSafeSecretStep = (
  ns: string,
  secretName: string,
  locale?: ReddLocale,
): string => {
  const reuseMsg = loc(
    locale,
    `Secret ${secretName} 已存在于命名空间 ${ns}, 跳过 create-secret.sh 复用线上凭据`,
    `Secret ${secretName} already exists in namespace ${ns}; skipping create-secret.sh to preserve live credentials`,
  );
  return [
    `if err_out="$(kubectl -n "${ns}" get secret "${secretName}" 2>&1)"; then`,
    `  echo "${reuseMsg}"`,
    "elif printf '%s' \"$err_out\" | grep -qi 'NotFound'; then",
    '  "$SCRIPT_DIR/create-secret.sh"',
    'else',
    '  printf \'%s\\n\' "$err_out" >&2',
    '  exit 1',
    'fi',
  ].join('\n');
};

const buildK8sValuesVars = (opts: {
  ctx: K8sEmitContext;
  replicaCount: number;
  isSentinel: boolean;
  secretName: string;
}): Record<string, string | number> => {
  const { ctx, replicaCount, isSentinel, secretName } = opts;
  const { deployId, manifest, sizing, plan } = ctx;
  const persistenceEnabled = sizing.persistence !== 'memory-only';
  const defaultAntiAffinity = replicaCount > 1 ? 'hard' : 'soft';
  return {
    DEPLOY_ID: deployId,
    FINGERPRINT: plan.fingerprint,
    HARDWARE_SUMMARY: sizing.hardwareSummary,
    FORMULA_SUMMARY: sizing.formulaSummary,
    REPLICA_COUNT: replicaCount,
    SENTINEL_ENABLED: isSentinel ? 'true' : 'false',
    SENTINEL_MASTER_NAME: manifest.masterName ?? 'mymaster',
    SENTINEL_PORT: manifest.sentinelPort ?? 26479,
    SENTINEL_NODE_PORT: manifest.k8s?.sentinelNodePort ?? 30579,
    STOP_GRACE_PERIOD: sizing.stopGracePeriodSec,
    TZ: manifest.tz ?? 'Asia/Shanghai',
    IMAGE_REPOSITORY: manifest.imageName ?? 'redis',
    IMAGE_TAG: manifest.imageTag ?? '8.12.1',
    EXISTING_SECRET: secretName,
    ADMIN_USERNAME: plan.adminUsername,
    PROBE_USERNAME: plan.probeUsername,
    BACKUP_USERNAME: plan.backupUsername,
    REPL_USERNAME: plan.replUsername,
    SENTINEL_USERNAME: plan.sentinelUsername,
    SERVICE_TYPE: manifest.k8s?.serviceType ?? 'ClusterIP',
    PORT: manifest.port ?? 6479,
    NODE_PORT: manifest.k8s?.nodePort ?? 30479,
    CPU_LIMIT: sizing.cpuLimit,
    K8S_LIMIT_MEMORY: sizing.k8sLimitMemory,
    K8S_REQUEST_CPU: sizing.k8sRequestCpu,
    K8S_REQUEST_MEMORY: sizing.k8sRequestMemory,
    PERSISTENCE_ENABLED: persistenceEnabled ? 'true' : 'false',
    PERSISTENCE_MODE: sizing.persistence,
    PERSISTENCE_SIZE: sizing.persistenceSize,
    STORAGE_CLASS: manifest.k8s?.storageClass ?? '',
    ANTI_AFFINITY_ENABLED: replicaCount > 1 ? 'true' : 'false',
    ANTI_AFFINITY_TYPE: manifest.k8s?.podAntiAffinity ?? defaultAntiAffinity,
    NETWORK_POLICY_ENABLED: manifest.k8s?.enableNetworkPolicy
      ? 'true'
      : 'false',
    MAXMEMORY_BYTES: sizing.maxmemoryBytes,
    MAXMEMORY_POLICY: sizing.maxmemoryPolicy,
    DATABASES: manifest.databases ?? 16,
    IO_THREADS: sizing.ioThreads,
    IO_THREADS_DO_READS: sizing.ioThreadsDoReads ? 'yes' : 'no',
    ACTIVEDEFRAG_YN: sizing.activedefrag ? 'yes' : 'no',
    LAZYFREE_YN: sizing.lazyfree ? 'yes' : 'no',
    JEMALLOC_BG_YN: sizing.jemallocBgThread ? 'yes' : 'no',
    MAXCLIENTS: sizing.maxclients,
    TCP_BACKLOG: sizing.tcpBacklog,
    REPL_BACKLOG_SIZE_MB: sizing.replBacklogSizeMb,
    REPL_BUF_HARD_MB: sizing.clientOutputBufferReplicaHardMb,
    REPL_BUF_SOFT_MB: sizing.clientOutputBufferReplicaSoftMb,
    AUTO_AOF_REWRITE_MIN_SIZE_MB: sizing.autoAofRewriteMinSizeMb,
    SLOWLOG_US: sizing.slowlogLogSlowerThanUs,
    HZ: sizing.hz,
  };
};

/** 渲染并写出自包含 Kubernetes Helm 部署目录 (`<outDir>/<release>[-<fp>]-k8s/`) */
export const emitK8sBundle = (ctx: K8sEmitContext): K8sEmitOutput => {
  const { helmTplDir, outDir, deployId, manifest, plan, prevLock } = ctx;
  const port = manifest.port ?? 6479;
  const sentinelPort = manifest.sentinelPort ?? 26479;
  const masterName = manifest.masterName ?? 'mymaster';
  const isSentinel = manifest.mode === 'k8s-sentinel';
  const replicaCount = isSentinel ? 3 : 1;

  const target = resolveK8sTarget({
    manifest,
    fingerprint: plan.fingerprint,
    prevLock,
    newFingerprint: plan.scenario === 'initial',
  });
  const { namespace: ns, releaseName, secretName, usesExternalSecret } = target;

  const k8sDirName = releaseName.includes(plan.fingerprint)
    ? `${releaseName}-k8s`
    : `${releaseName}-${plan.fingerprint}-k8s`;
  const k8sDir = join(outDir, k8sDirName);
  const writeDir =
    ctx.stagingOutDir !== undefined
      ? join(ctx.stagingOutDir, k8sDirName)
      : k8sDir;
  if (ctx.stagingOutDir === undefined) {
    assertSafeStateDir(writeDir, ctx.locale);
    rmSync(writeDir, { recursive: true, force: true });
  }
  mkdirSync(writeDir, { recursive: true });
  ctx.bundleDirs.push(k8sDir);

  copyPortableHelmChart(helmTplDir, join(writeDir, 'chart'));

  const valuesRendered = renderTemplate(
    'values.generated.yaml.tmpl',
    readTemplateFile(helmTplDir, 'values.generated.yaml.tmpl'),
    buildK8sValuesVars({ ctx, replicaCount, isSentinel, secretName }),
    ctx.locale,
  );
  writeLf(join(writeDir, 'values.generated.yaml'), valuesRendered);

  const writeExec = (name: string, body: string): void =>
    writeSecretFile(join(writeDir, name), body, 0o700, ctx.locale);

  const emittedCreateSecret = plan.emitSecrets && !usesExternalSecret;
  if (emittedCreateSecret) {
    const usersAcl = renderUsersAclPlaintext({
      deployId,
      manifest,
      plan,
      locale: ctx.locale,
    });
    const aclBase64 = Buffer.from(usersAcl, 'utf8').toString('base64');
    const secretRendered = renderTemplate(
      'create-secret.sh.tmpl',
      readTemplateFile(helmTplDir, 'create-secret.sh.tmpl'),
      {
        SECRET_NOTICE: '',
        NAMESPACE: ns,
        SECRET_NAME: secretName,
        USERS_ACL_B64: aclBase64,
        ADMIN_PASSWORD: plan.generatedAdminPassword!,
        PROBE_PASSWORD: plan.generatedProbePassword!,
        BACKUP_PASSWORD: plan.generatedBackupPassword!,
        REPL_PASSWORD: plan.generatedReplPassword ?? '',
        SENTINEL_PASSWORD: plan.generatedSentinelPassword ?? '',
      },
      ctx.locale,
    );
    writeExec('create-secret.sh', secretRendered);
  }

  const secretStep = emittedCreateSecret
    ? buildNotFoundSafeSecretStep(ns, secretName, ctx.locale)
    : [
        loc(
          ctx.locale,
          `# 复用集群既有 Secret (${secretName}), 仅校验存在性绝不覆写`,
          `# Reusing existing cluster Secret (${secretName}); verify existence without overwriting`,
        ),
        `kubectl -n "${ns}" get secret "${secretName}" >/dev/null`,
      ].join('\n');

  const deployRendered = renderTemplate(
    'deploy.sh.tmpl',
    readTemplateFile(helmTplDir, 'deploy.sh.tmpl'),
    {
      SECRET_STEP: secretStep,
      RELEASE_NAME: releaseName,
      NAMESPACE: ns,
    },
    ctx.locale,
  );
  writeExec('deploy.sh', deployRendered);

  const emitPatchHelper =
    plan.scenario === 'incremental' && !usesExternalSecret;
  if (emitPatchHelper) {
    const addedSet = new Set(plan.appDiff.added.map((a) => a.name));
    const addedApps = manifest.apps.filter((a) => addedSet.has(a.name));
    const rulesTable = addedApps
      .map((a) => `${a.user} ${formatAppAclRuleSuffix(a)}`)
      .join('\n');
    const patchRendered = renderTemplate(
      'patch-secret-apps.sh.tmpl',
      readTemplateFile(helmTplDir, 'patch-secret-apps.sh.tmpl'),
      {
        DEPLOY_ID: deployId,
        NAMESPACE: ns,
        SECRET_NAME: secretName,
        RELEASE_NAME: releaseName,
        REDIS_PORT: port,
        ADMIN_USER: plan.adminUsername,
        REPLICA_COUNT: replicaCount,
        ADDED_ROLES_HINT: addedApps
          .map((a) => `${a.name}(${a.user})`)
          .join(', '),
        ADDED_ACL_RULES_TABLE: rulesTable,
      },
      ctx.locale,
    );
    writeExec('patch-secret-apps.sh', patchRendered);
  }

  const appUrisByName: Record<string, string[]> = {};
  const sentinelSvc = `${releaseName}-sentinel.${ns}.svc.cluster.local:${sentinelPort}`;
  for (const app of manifest.apps) {
    const pwd = plan.generatedAppPasswords[app.name];
    if (!pwd) continue;
    appUrisByName[app.name] = isSentinel
      ? [`redis+sentinel://${app.user}:${pwd}@${sentinelSvc}/${masterName}/0`]
      : [
          `redis://${app.user}:${pwd}@${releaseName}.${ns}.svc.cluster.local:${port}/0`,
        ];
  }

  const platform = ctx.platform ?? process.platform;
  const formatBashPath = (absPath: string): string => {
    const arg = escapePosixSingleQuoted(
      platform === 'win32' ? absPath.replaceAll('\\', '/') : absPath,
    );
    return platform === 'win32'
      ? loc(
          ctx.locale,
          `bash ${arg} (请在 Git Bash 或 WSL 中执行)`,
          `bash ${arg} (run in Git Bash or WSL)`,
        )
      : `bash ${arg}`;
  };

  if (emitPatchHelper) {
    ctx.nextSteps.push(
      loc(
        ctx.locale,
        `[增量更新 Secret] ${formatBashPath(join(k8sDir, 'patch-secret-apps.sh'))} (从 stdin 或遮罩交互输入新增 aclUser:password)`,
        `[Patch Secret] ${formatBashPath(join(k8sDir, 'patch-secret-apps.sh'))} (supply new aclUser:password via stdin or masked prompt)`,
      ),
    );
  }
  ctx.nextSteps.push(formatBashPath(join(k8sDir, 'deploy.sh')));

  return { target, appUrisByName, emittedCreateSecret };
};

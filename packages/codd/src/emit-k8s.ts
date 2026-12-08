/**
 * Kubernetes (Helm) 自包含部署包渲染器 (支持 `k8s-single` 1 副本与 `k8s-rs` 3 副本 StatefulSet)。
 * 物理铁律: 仅在「首次创建且未指定 existingSecret」时生成 `create-secret.sh` (`0700`) 且 `deploy.sh` 仅在
 * Secret 明确 `NotFound` 时执行; 二次更新 / 增量新增 / 轮换 100% 不生成 `create-secret.sh`, 增量场景提供零明文
 * `patch-secret-apps.sh` (从 stdin/TTY 读取新凭据)。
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

import { readTemplateFile, resolveTemplateFilePath } from './assets.ts';
import { escapePosixSingleQuoted } from './emit-podman-helpers.ts';
import type { ComputedSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import type { CoddCredentialPlan } from './state-plan.ts';
import { writeSecretFile } from './state.ts';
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
  plan: CoddCredentialPlan;
  prevLock: InstanceLock | null;
  bundleDirs: string[];
  nextSteps: string[];
  locale?: CoddLocale;
}

export interface K8sEmitOutput {
  target: K8sTargetSummary;
  appUrisByDb: Record<string, string[]>;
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
    if (entry.endsWith('.yaml') || entry.endsWith('.tpl')) {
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
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const port = manifest.port ?? 27117;
  const ns = manifest.k8s?.namespace ?? 'data';
  const prevK8s =
    prevLock !== null && !newFingerprint && prevLock.targets[0]?.kind === 'k8s'
      ? prevLock.targets[0]
      : undefined;
  const defaultRelease =
    prevK8s?.releaseName ??
    formatDefaultReleaseName(stackPrefix, manifest.name, fingerprint, 50);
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
    serviceType === 'NodePort' ? (manifest.k8s?.nodePort ?? 30117) : undefined;

  return {
    kind: 'k8s',
    namespace: ns,
    releaseName,
    secretName,
    usesExternalSecret,
    port,
    ...(nodePort !== undefined ? { nodePort } : {}),
  };
};

const buildNotFoundSafeSecretStep = (
  ns: string,
  secretName: string,
  locale?: CoddLocale,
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

export const emitK8sBundle = (ctx: K8sEmitContext): K8sEmitOutput => {
  const { helmTplDir, outDir, deployId, manifest, sizing, plan, prevLock } =
    ctx;
  const imageName = manifest.imageName ?? 'mongo';
  const imageTag = manifest.imageTag ?? '9.0.8';
  const port = manifest.port ?? 27117;
  const rsName = manifest.rsName ?? 'rs0';
  const tz = manifest.tz ?? 'Asia/Shanghai';
  const replicaCount = manifest.mode === 'k8s-single' ? 1 : 3;

  const target = resolveK8sTarget({
    manifest,
    fingerprint: plan.fingerprint,
    prevLock,
    newFingerprint: plan.scenario === 'initial',
  });
  const { namespace: ns, releaseName, secretName, usesExternalSecret } = target;
  const serviceType = manifest.k8s?.serviceType ?? 'ClusterIP';
  const nodePort = manifest.k8s?.nodePort ?? 30117;
  const defaultAntiAffinity = replicaCount > 1 ? 'hard' : 'soft';
  const antiAffinity = manifest.k8s?.podAntiAffinity ?? defaultAntiAffinity;
  const storageClass = manifest.k8s?.storageClass ?? '';

  const primaryApp = plan.orderedApps[0]!;
  const extraAppsStr = plan.emitSecrets
    ? plan.orderedApps
        .slice(1)
        .map((a) => `${a.db}:${a.user}:${plan.generatedAppPasswords[a.db]!}`)
        .join(',')
    : '';

  const k8sDirName = releaseName.includes(plan.fingerprint)
    ? `${releaseName}-k8s`
    : `${releaseName}-${plan.fingerprint}-k8s`;
  const k8sDir = join(outDir, k8sDirName);
  const writeDir =
    ctx.stagingOutDir !== undefined
      ? join(ctx.stagingOutDir, k8sDirName)
      : k8sDir;
  if (ctx.stagingOutDir === undefined) {
    rmSync(writeDir, { recursive: true, force: true });
  }
  mkdirSync(writeDir, { recursive: true });
  ctx.bundleDirs.push(k8sDir);

  copyPortableHelmChart(helmTplDir, join(writeDir, 'chart'));

  const valuesRendered = renderTemplate(
    'values.generated.yaml.tmpl',
    readTemplateFile(helmTplDir, 'values.generated.yaml.tmpl'),
    {
      DEPLOY_ID: deployId,
      HARDWARE_SUMMARY: sizing.hardwareSummary,
      FORMULA_SUMMARY: sizing.formulaSummary,
      REPLICA_COUNT: replicaCount,
      STOP_GRACE_PERIOD: sizing.stopGracePeriodSec,
      TZ: tz,
      IMAGE_REPOSITORY: imageName,
      IMAGE_TAG: imageTag,
      EXISTING_SECRET: secretName,
      ROOT_USERNAME: plan.rootUsername,
      BACKUP_USERNAME: plan.backupUsername,
      APP_DATABASE: primaryApp.db,
      APP_USERNAME: primaryApp.user,
      SERVICE_TYPE: serviceType,
      PORT: port,
      NODE_PORT: nodePort,
      CPU_LIMIT: sizing.cpuLimit,
      K8S_LIMIT_MEMORY: sizing.k8sLimitMemory,
      K8S_REQUEST_CPU: sizing.k8sRequestCpu,
      K8S_REQUEST_MEMORY: sizing.k8sRequestMemory,
      PERSISTENCE_SIZE: sizing.persistenceSize,
      STORAGE_CLASS: storageClass,
      ANTI_AFFINITY_ENABLED: replicaCount > 1 ? 'true' : 'false',
      ANTI_AFFINITY_TYPE: antiAffinity,
      MAX_INCOMING_CONNECTIONS: sizing.maxIncomingConnections,
      BLOCK_COMPRESSOR: sizing.blockCompressor,
      WT_CACHE_GB: sizing.wtCacheGb,
      RS_NAME: rsName,
      OPLOG_SIZE_MB: sizing.oplogSizeMb,
      SLOW_OP_THRESHOLD_MS: sizing.slowOpThresholdMs,
    },
    ctx.locale,
  );
  writeLf(join(writeDir, 'values.generated.yaml'), valuesRendered);

  const writeExec = (name: string, body: string): void =>
    writeSecretFile(join(writeDir, name), body, 0o700, ctx.locale);

  const emittedCreateSecret = plan.emitSecrets && !usesExternalSecret;
  if (emittedCreateSecret) {
    const secretRendered = renderTemplate(
      'create-secret.sh.tmpl',
      readTemplateFile(helmTplDir, 'create-secret.sh.tmpl'),
      {
        SECRET_NOTICE: '',
        NAMESPACE: ns,
        SECRET_NAME: secretName,
        ROOT_PASSWORD: plan.generatedRootPassword!,
        APP_PASSWORD: plan.generatedAppPasswords[primaryApp.db]!,
        BACKUP_PASSWORD: plan.generatedBackupPassword!,
        EXTRA_APPS: extraAppsStr,
        KEY_FILE: plan.generatedKeyFile ?? '',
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
    const patchRendered = renderTemplate(
      'patch-secret-apps.sh.tmpl',
      readTemplateFile(helmTplDir, 'patch-secret-apps.sh.tmpl'),
      {
        NAMESPACE: ns,
        SECRET_NAME: secretName,
        PRIMARY_DB: primaryApp.db,
      },
      ctx.locale,
    );
    writeExec('patch-secret-apps.sh', patchRendered);
  }

  const appUrisByDb: Record<string, string[]> = {};
  const fqdns =
    replicaCount > 1
      ? Array.from(
          { length: replicaCount },
          (_, i) =>
            `${releaseName}-${i}.${releaseName}-headless.${ns}.svc.cluster.local:${port}`,
        ).join(',')
      : '';

  for (const app of plan.orderedApps) {
    const pwd = plan.generatedAppPasswords[app.db];
    if (!pwd) continue;
    appUrisByDb[app.db] =
      replicaCount === 1
        ? [
            `mongodb://${app.user}:${pwd}@${releaseName}.${ns}.svc.cluster.local:${port}/${app.db}?authSource=${app.db}&directConnection=true`,
          ]
        : [
            `mongodb://${app.user}:${pwd}@${fqdns}/${app.db}?replicaSet=${rsName}&authSource=${app.db}`,
          ];
  }

  const formatBashPath = (absPath: string): string => {
    const arg = escapePosixSingleQuoted(
      process.platform === 'win32' ? absPath.replaceAll('\\', '/') : absPath,
    );
    return process.platform === 'win32'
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
        `[增量更新 Secret] ${formatBashPath(join(k8sDir, 'patch-secret-apps.sh'))} (从 stdin 或遮罩交互输入新增 db:user:password)`,
        `[Patch Secret] ${formatBashPath(join(k8sDir, 'patch-secret-apps.sh'))} (supply new db:user:password via stdin or masked prompt)`,
      ),
    );
  }
  ctx.nextSteps.push(formatBashPath(join(k8sDir, 'deploy.sh')));

  return { target, appUrisByDb, emittedCreateSecret };
};

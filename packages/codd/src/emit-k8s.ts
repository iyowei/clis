/**
 * Kubernetes (Helm) 自包含部署包渲染器 (支持 `k8s-single` 1 副本与 `k8s-rs` 3 副本 StatefulSet)。
 * 上游由 `generate.ts` 调用, 下游复用 `assets.ts`、`render.ts` 与 `state.ts`。
 * 关键约束: 完整拷贝便携 `chart/` 子目录, 渲染 `values.generated.yaml` / `create-secret.sh` / `deploy.sh`
 * (后两脚本按 `0700` 原子写); 显式指定 `existingSecret` 时 `deploy.sh` 仅校验其存在, 跳过执行 `create-secret.sh` 防覆写。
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

import { readTemplateFile, resolveTemplateFilePath } from './assets.ts';
import { escapePosixSingleQuoted } from './emit-podman-helpers.ts';
import type { ComputedSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import { writeSecretFile } from './state.ts';
import type { DeployManifest, GenerateState } from './types.ts';

export interface K8sEmitContext {
  helmTplDir: string;
  outDir: string;
  stagingOutDir?: string;
  deployId: string;
  manifest: DeployManifest;
  sizing: ComputedSizing;
  state: GenerateState;
  bundleDirs: string[];
  credLines: string[];
  nextSteps: string[];
  locale?: CoddLocale;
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

/**
 * 推导默认 Helm Release 名称: 先截断前缀至 <= (50 - 1 - fp.length) 并去尾 '-',
 * 再固定拼接 -${fingerprint}, 保证永不截断指纹且派生 init-configmap/Pod 名恒 <= 63。
 */
const buildDefaultReleaseName = (
  stackPrefix: string,
  manifestName: string,
  fingerprint: string,
): string => {
  const maxPrefixLen = Math.max(1, 50 - 1 - fingerprint.length);
  const rawPrefix = `${stackPrefix}-${manifestName}`
    .slice(0, maxPrefixLen)
    .replace(/-+$/, '');
  const safePrefix = rawPrefix || 'm';
  return `${safePrefix}-${fingerprint}`;
};

/**
 * 渲染并写出自包含 Kubernetes Helm 部署目录 (`<outDir>/<release>[-<fp>]-k8s/`),
 * 同时回填 `ctx.bundleDirs`、集群内连接串 (`ctx.credLines`) 与部署命令 (`ctx.nextSteps`)。
 *
 * 关键默认值: `namespace='data'`, `serviceType='ClusterIP'`, `nodePort=30117`, `port=27117`,
 * `rsName='rs0'`, `podAntiAffinity` (多副本 `'hard'` / 单副本 `'soft'`),
 * `existingSecret` 优先取 `k8s.existingSecret` 回退 `auth.existingSecret`, 未填则用 `${releaseName}-auth`。
 *
 * ### 数据流转示例
 * ```text
 * Input:  ctx = { manifest: { mode: 'k8s-rs', name: 'app', apps: [{ db: 'shop', user: 'u' }],
 *                             k8s: { namespace: 'prod' } }, state: { fingerprint: 'a1b2c3d4e5f6', ... }, ... }
 * Step 1: 推导默认 releaseName='mongo-app-a1b2c3d4e5f6' (<=50 且不截断指纹) -> 重建 `<outDir>/<release>-k8s/`
 * Step 2: 拷贝便携 Helm chart/ -> 渲染 values.generated.yaml + create-secret.sh (0700) + deploy.sh (0700)
 * Step 3: 生成 3 副本 headless FQDN 自动切主连接串至 ctx.credLines, 写入 `bash "<k8sDir>/deploy.sh"` 至 ctx.nextSteps
 * Output: void (产物落盘至 ctx.bundleDirs)
 * ```
 */
export const emitK8sBundle = (ctx: K8sEmitContext): void => {
  const { helmTplDir, outDir, deployId, manifest, sizing, state } = ctx;
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const imageName = manifest.imageName ?? 'mongo';
  const imageTag = manifest.imageTag ?? '9.0.8';
  const port = manifest.port ?? 27117;
  const rsName = manifest.rsName ?? 'rs0';
  const tz = manifest.tz ?? 'Asia/Shanghai';

  const primaryApp = manifest.apps[0]!;
  const extraAppsStr = manifest.apps
    .slice(1)
    .map((a) => `${a.db}:${a.user}:${state.appPasswords[a.db]}`)
    .join(',');

  const replicaCount = manifest.mode === 'k8s-single' ? 1 : 3;
  const ns = manifest.k8s?.namespace ?? 'data';
  const defaultRelease = buildDefaultReleaseName(
    stackPrefix,
    manifest.name,
    state.fingerprint,
  );
  const releaseName = manifest.k8s?.releaseName ?? defaultRelease;
  const explicitExistingSecret =
    manifest.k8s?.existingSecret?.trim() ||
    manifest.auth?.existingSecret?.trim() ||
    '';
  const usesExistingSecret = explicitExistingSecret.length > 0;
  const secretName = usesExistingSecret
    ? explicitExistingSecret
    : `${releaseName}-auth`;
  const serviceType = manifest.k8s?.serviceType ?? 'ClusterIP';
  const nodePort = manifest.k8s?.nodePort ?? 30117;
  const defaultAntiAffinity = replicaCount > 1 ? 'hard' : 'soft';
  const antiAffinity = manifest.k8s?.podAntiAffinity ?? defaultAntiAffinity;
  const storageClass = manifest.k8s?.storageClass ?? '';

  const k8sDirName = releaseName.includes(state.fingerprint)
    ? `${releaseName}-k8s`
    : `${releaseName}-${state.fingerprint}-k8s`;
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
      ROOT_USERNAME: state.rootUsername,
      BACKUP_USERNAME: state.backupUsername,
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

  const secretNotice = usesExistingSecret
    ? loc(
        ctx.locale,
        '# 注意: 清单已显式指定 existingSecret, deploy.sh 不会自动执行本脚本 (以下仅保留键名占位模板供外部 Vault/ExternalSecrets 核对, 不含明文口令)。\n',
        '# Note: existingSecret is explicitly configured; deploy.sh will not execute this script (key-name placeholders only for external Vault/ExternalSecrets reference, no plaintext secrets).\n',
      )
    : '';
  const extraAppsPlaceholder = manifest.apps
    .slice(1)
    .map(
      (app) =>
        `${app.db}:${app.user}:<REPLACE_WITH_${app.db.toUpperCase()}_PASSWORD>`,
    )
    .join(',');
  const secretRendered = renderTemplate(
    'create-secret.sh.tmpl',
    readTemplateFile(helmTplDir, 'create-secret.sh.tmpl'),
    {
      SECRET_NOTICE: secretNotice,
      NAMESPACE: ns,
      SECRET_NAME: secretName,
      ROOT_PASSWORD: usesExistingSecret
        ? '<REPLACE_WITH_ROOT_PASSWORD>'
        : state.rootPassword,
      APP_PASSWORD: usesExistingSecret
        ? '<REPLACE_WITH_APP_PASSWORD>'
        : state.appPasswords[primaryApp.db]!,
      BACKUP_PASSWORD: usesExistingSecret
        ? '<REPLACE_WITH_BACKUP_PASSWORD>'
        : state.backupPassword,
      EXTRA_APPS: usesExistingSecret ? extraAppsPlaceholder : extraAppsStr,
      KEY_FILE: usesExistingSecret
        ? '<REPLACE_WITH_MONGODB_KEYFILE>'
        : state.keyFile,
    },
    ctx.locale,
  );

  const secretStep = usesExistingSecret
    ? [
        loc(
          ctx.locale,
          `# 已显式指定 existingSecret (${secretName}), 跳过执行 create-secret.sh 以免覆写外部托管 Secret (create-secret.sh 仅保留供参考)`,
          `# existingSecret (${secretName}) is explicitly configured; skipping create-secret.sh to avoid overwriting the externally managed Secret (create-secret.sh is kept for reference only)`,
        ),
        `kubectl -n "${ns}" get secret "${secretName}" >/dev/null`,
      ].join('\n')
    : '"$SCRIPT_DIR/create-secret.sh"';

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

  writeLf(join(writeDir, 'values.generated.yaml'), valuesRendered);
  const writeExec = (name: string, body: string): void =>
    writeSecretFile(join(writeDir, name), body, 0o700, ctx.locale);
  writeExec('create-secret.sh', secretRendered);
  writeExec('deploy.sh', deployRendered);

  if (replicaCount === 1) {
    ctx.credLines.push(
      loc(
        ctx.locale,
        '# K8s 单副本集群内连接串:',
        '# K8s single-replica in-cluster URIs:',
      ),
    );
    for (const app of manifest.apps) {
      ctx.credLines.push(
        `mongodb://${app.user}:${state.appPasswords[app.db]}@${releaseName}.${ns}.svc.cluster.local:${port}/${app.db}?authSource=${app.db}&directConnection=true`,
      );
    }
  } else {
    const fqdns = Array.from(
      { length: replicaCount },
      (_, i) =>
        `${releaseName}-${i}.${releaseName}-headless.${ns}.svc.cluster.local:${port}`,
    ).join(',');
    ctx.credLines.push(
      loc(
        ctx.locale,
        '# K8s 3 副本高可用自动切主连接串:',
        '# K8s 3-replica HA automatic-failover URIs:',
      ),
    );
    for (const app of manifest.apps) {
      ctx.credLines.push(
        `mongodb://${app.user}:${state.appPasswords[app.db]}@${fqdns}/${app.db}?replicaSet=${rsName}&authSource=${app.db}`,
      );
    }
  }

  const deployPath = join(k8sDir, 'deploy.sh');
  const posixDeployArg = escapePosixSingleQuoted(
    process.platform === 'win32'
      ? deployPath.replaceAll('\\', '/')
      : deployPath,
  );
  ctx.nextSteps.push(
    process.platform === 'win32'
      ? loc(
          ctx.locale,
          `bash ${posixDeployArg} (请在 Git Bash 或 WSL 中执行)`,
          `bash ${posixDeployArg} (run in Git Bash or WSL)`,
        )
      : `bash ${posixDeployArg}`,
  );
};

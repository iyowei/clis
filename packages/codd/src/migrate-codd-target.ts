/**
 * `codd` 清单目标只读解析器 (`--to <manifest.json>`):
 * 只读加载清单与同目录无敏伴生锁 `<stem>.lock.json`, 执行孤儿库守卫并在内存中按 4 级优先级解析运行期凭据。
 */
import { resolve } from 'node:path';

import {
  dedupeStackNameSegment,
  formatDefaultReleaseName,
} from '@iyowei/db-state';

import { resolveToolsImageTagLiteral } from './emit-podman-image.ts';
import { computeSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import {
  type RuntimeSecretBag,
  mergeRuntimeAppPasswords,
  parseEnvSecretsText,
  parseExtraAppsString,
  readK8sSecretViaKubectl,
  readLocalPodmanSecrets,
  readRemotePodmanSecretsViaSsh,
} from './migrate-codd-secrets.ts';
import {
  type DbMapping,
  MigrateError,
  type ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import {
  deriveRemoteHome,
  parseSshInput,
  resolveServerBackupDir,
  resolveServerStackDir,
} from './ssh.ts';
import {
  assertSafeStateFile,
  deriveCompanionLockPath,
  joinRawUncollapsed,
  readInstanceLock,
  readManifestFileText,
} from './state.ts';
import type {
  DeployManifest,
  InstanceLock,
  K8sTargetSummary,
  ParsedSshTarget,
  PodmanTargetSummary,
} from './types.ts';
import { validateManifest } from './validate.ts';

export { parseEnvSecretsText };

/** 校验全部目标库均已登记在清单的 `apps` 列表中 (防 `codd` 孤儿库) */
export const assertNoOrphanCoddDatabases = (
  mappings: readonly DbMapping[],
  declaredAppDbs: readonly string[],
  manifestPath: string,
  locale?: CoddLocale,
): void => {
  const declaredSet = new Set(declaredAppDbs);
  const orphans = mappings
    .map((m) => m.toDb)
    .filter((db) => !declaredSet.has(db));
  if (orphans.length === 0) return;

  const list = orphans.join(', ');
  const existing = declaredAppDbs.join(', ');
  throw new MigrateError(
    'ORPHAN_DB_FORBIDDEN',
    loc(
      locale,
      `目标库 [${list}] 未在 ${manifestPath} 的 apps 列表中声明 (已声明业务库: [${existing}])。为防止产生无业务账号且不被定时备份覆盖的孤儿库, 已拒绝迁移。请先在清单 apps 中添加该库并执行 'codd' 重新生成、同步后运行 'make add-extra-app' 与 'make init', 或通过 --to-db 指定已有业务库名`,
      `Target database(s) [${list}] are not declared in 'apps' of ${manifestPath} (declared apps: [${existing}]). Refused to prevent creating orphan databases without app accounts or scheduled backups. Add the database to 'apps', re-run 'codd', append via 'make add-extra-app', and run 'make init', or pass --to-db with an existing declared database`,
    ),
    { orphanDbs: orphans, declaredAppDbs: [...declaredAppDbs] },
  );
};

const parseHostPortOverride = (
  raw: string,
  locale?: CoddLocale,
): { host: string; port: number } => {
  const trimmed = raw.trim();
  const idx = trimmed.lastIndexOf(':');
  if (idx <= 0 || idx === trimmed.length - 1) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `--to-host 格式非法 '${raw}', 须为 <host>:<port> (例如 127.0.0.1:27117)`,
        `Invalid --to-host '${raw}'; expected <host>:<port> (e.g. 127.0.0.1:27117)`,
      ),
    );
  }
  const host = trimmed.slice(0, idx);
  const port = Number(trimmed.slice(idx + 1));
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `--to-host 端口号非法: '${raw}'`,
        `Invalid port in --to-host: '${raw}'`,
      ),
    );
  }
  return { host, port };
};

const readExistingLockReadOnly = (
  lockFile: string,
  manifestPath: string,
  locale?: CoddLocale,
): InstanceLock => {
  let lock: InstanceLock | null;
  try {
    lock = readInstanceLock(lockFile, locale);
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new MigrateError('INVALID_ARGUMENT', detail);
  }
  if (lock === null) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `找不到目标清单对应的无敏伴生锁 ${lockFile}。请先执行 'codd ${manifestPath}' 生成目标部署包与伴生锁后再迁移`,
        `Companion lock file not found for target manifest: ${lockFile}. Run 'codd ${manifestPath}' first to generate the deployment bundle and lock file before migrating`,
      ),
    );
  }
  return lock;
};

interface LoadTargetOpts {
  manifestPath: string;
  workDir?: string;
  lockFile?: string;
  sshTargetOverride?: string;
  hostOverride?: string;
  rootPassword?: string;
  appPasswords?: Record<string, string>;
  env?: Record<string, string | undefined>;
  readRemoteSecrets?: (args: {
    sshTarget: ParsedSshTarget;
    stackDir: string;
  }) => string | null;
  readK8sSecret?: (args: {
    namespace: string;
    secretName: string;
  }) => Record<string, string> | null;
  allowMissingRootPassword?: boolean;
  mappings: readonly DbMapping[];
  locale?: CoddLocale;
}

interface CommonTargetContext {
  manifest: DeployManifest;
  lock: InstanceLock;
  resolvedManifestPath: string;
  lockFile: string;
  deployId: string;
  stackPrefix: string;
  port: number;
  hostPort: number;
  rsName: string;
  rootUsername: string;
  declaredAppDbs: string[];
  backupMinFreeMb: number;
  envRootPwd?: string;
  envAppPwd?: string;
}

const buildK8sMigrationTarget = (
  opts: LoadTargetOpts,
  c: CommonTargetContext,
): ResolvedCoddMigrationTarget => {
  const { manifest, lock, locale } = { ...c, locale: opts.locale };
  const k8sLock = lock.targets.find(
    (t): t is K8sTargetSummary => t.kind === 'k8s',
  );
  const ns = manifest.k8s?.namespace ?? k8sLock?.namespace ?? 'data';
  const release =
    manifest.k8s?.releaseName ??
    k8sLock?.releaseName ??
    formatDefaultReleaseName(
      c.stackPrefix,
      manifest.name,
      lock.fingerprint,
      50,
    );
  const secretName =
    manifest.k8s?.existingSecret?.trim() ||
    manifest.auth?.existingSecret?.trim() ||
    k8sLock?.secretName ||
    `${release}-auth`;

  if (!opts.hostOverride && !opts.sshTargetOverride) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `目标清单为 Kubernetes 拓扑 (${manifest.mode})。请先建立端口转发 (kubectl -n ${ns} port-forward svc/${release} ${c.port}:${c.port}) 并传入 --to-host 127.0.0.1:${c.port}`,
        `Target manifest uses Kubernetes topology (${manifest.mode}). Run 'kubectl -n ${ns} port-forward svc/${release} ${c.port}:${c.port}' first and pass --to-host 127.0.0.1:${c.port}`,
      ),
    );
  }

  let k8sData: Record<string, string> | null = null;
  if (opts.readK8sSecret !== undefined) {
    k8sData = opts.readK8sSecret({ namespace: ns, secretName });
  } else if (!c.envRootPwd) {
    k8sData = readK8sSecretViaKubectl(ns, secretName);
  }
  const bag: RuntimeSecretBag = {
    ...(k8sData?.['root-password']
      ? { rootPassword: k8sData['root-password'] }
      : {}),
    ...(k8sData?.['app-password']
      ? { primaryAppPassword: k8sData['app-password'] }
      : {}),
    extraAppPasswords: k8sData?.['extra-apps']
      ? parseExtraAppsString(k8sData['extra-apps'])
      : {},
  };
  const rootPassword =
    c.envRootPwd || bag.rootPassword || manifest.auth?.rootPassword || '';
  if (!rootPassword && !opts.allowMissingRootPassword) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `未能自动读取目标 K8s Secret (${ns}/${secretName}) 中的 root 密码; 请通过环境变量 CODD_TO_PASSWORD 传入目标 root 密码 (或在交互终端运行以遮罩输入)`,
        `Could not read root password from target K8s Secret (${ns}/${secretName}); pass it via CODD_TO_PASSWORD (or run interactively in a TTY)`,
      ),
    );
  }

  const apps = mergeRuntimeAppPasswords({
    manifest,
    primaryAppDb: lock.primaryAppDb,
    mappings: opts.mappings,
    bag,
    explicitAppPasswords: opts.appPasswords,
    envAppPassword: c.envAppPwd,
  });
  const override = opts.hostOverride
    ? parseHostPortOverride(opts.hostOverride, locale)
    : { host: '127.0.0.1', port: c.port };
  const sshParsed = opts.sshTargetOverride
    ? parseSshInput(opts.sshTargetOverride, '--to-ssh', locale)
    : undefined;

  return {
    deployId: c.deployId,
    mode: manifest.mode,
    name: manifest.name,
    fingerprint: lock.fingerprint,
    manifestPath: c.resolvedManifestPath,
    lockFile: c.lockFile,
    primaryAppDb: lock.primaryAppDb,
    port: override.port,
    hostPort: override.port,
    connectHost: override.host,
    rsName: c.rsName,
    rootUsername: c.rootUsername,
    rootPassword,
    apps,
    declaredAppDbs: c.declaredAppDbs,
    namespace: ns,
    secretName,
    ...(sshParsed ? { sshTarget: sshParsed } : {}),
    backupMinFreeMb: c.backupMinFreeMb,
  };
};

const buildPodmanMigrationTarget = (
  opts: LoadTargetOpts,
  c: CommonTargetContext,
): ResolvedCoddMigrationTarget => {
  const { manifest, lock, locale } = { ...c, locale: opts.locale };
  const primaryNode = manifest.nodes![0]!;
  const podmanLock = lock.targets.find(
    (t): t is PodmanTargetSummary => t.kind === 'podman',
  );
  const nodeName =
    primaryNode.name || (manifest.mode === 'single' ? 'main' : 'node1');
  const nodeSuffix = manifest.mode === 'replica-set' ? nodeName : undefined;
  const baseSeg = dedupeStackNameSegment(c.stackPrefix, manifest.name);
  const dirName =
    podmanLock?.bundleDirName ??
    (manifest.mode === 'single'
      ? `${baseSeg}-${lock.fingerprint}`
      : `${baseSeg}-${lock.fingerprint}-${nodeName}`);
  const backupDir =
    podmanLock?.backupDir ??
    resolveServerBackupDir(
      primaryNode.backupDir,
      c.stackPrefix,
      manifest.name,
      lock.fingerprint,
      nodeSuffix,
    );
  const remoteHome = deriveRemoteHome(backupDir, primaryNode.os) ?? '~';
  const stackDir =
    podmanLock?.stackDir ??
    (primaryNode.stackDir
      ? resolveServerStackDir(
          primaryNode.stackDir,
          remoteHome,
          dirName,
          c.stackPrefix,
          manifest.name,
          lock.fingerprint,
        )
      : `${remoteHome}/srv/stacks/${dirName}`);

  const rawSsh = opts.sshTargetOverride ?? primaryNode.sshTarget;
  const sshTarget = rawSsh
    ? parseSshInput(rawSsh, 'sshTarget', locale)
    : undefined;

  let rawSecretsText: string | null = null;
  if (sshTarget) {
    if (opts.readRemoteSecrets !== undefined) {
      rawSecretsText = opts.readRemoteSecrets({ sshTarget, stackDir });
    } else if (!c.envRootPwd) {
      rawSecretsText = readRemotePodmanSecretsViaSsh(sshTarget, stackDir);
    }
  } else {
    rawSecretsText = readLocalPodmanSecrets(stackDir);
  }
  const bag: RuntimeSecretBag = rawSecretsText
    ? parseEnvSecretsText(rawSecretsText)
    : { extraAppPasswords: {} };

  const rootPassword =
    c.envRootPwd || bag.rootPassword || manifest.auth?.rootPassword || '';
  if (!rootPassword && !opts.allowMissingRootPassword) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `未能自动读取目标服务器 ${stackDir}/.env.secrets 中的 root 密码; 请通过环境变量 CODD_TO_PASSWORD 传入目标 root 密码 (或在交互终端运行以遮罩输入)`,
        `Could not read root password from target ${stackDir}/.env.secrets; pass it via CODD_TO_PASSWORD (or run interactively in a TTY)`,
      ),
    );
  }

  const apps = mergeRuntimeAppPasswords({
    manifest,
    primaryAppDb: lock.primaryAppDb,
    mappings: opts.mappings,
    bag,
    explicitAppPasswords: opts.appPasswords,
    envAppPassword: c.envAppPwd,
  });
  const bindIp = primaryNode.bindIp ?? '127.0.0.1';
  const defaultConnectHost = bindIp === '0.0.0.0' ? '127.0.0.1' : bindIp;
  const override = opts.hostOverride
    ? parseHostPortOverride(opts.hostOverride, locale)
    : undefined;
  const imageTag = manifest.imageTag ?? '9.0.8';
  const networkMode = manifest.networkMode ?? 'bridge';
  const containerName = `${c.stackPrefix}-${lock.fingerprint}`;
  const containerHost =
    manifest.mode === 'single' &&
    networkMode === 'bridge' &&
    Boolean(manifest.multiNetAlias)
      ? containerName
      : 'mongo';

  return {
    deployId: c.deployId,
    mode: manifest.mode,
    name: manifest.name,
    fingerprint: lock.fingerprint,
    manifestPath: c.resolvedManifestPath,
    lockFile: c.lockFile,
    primaryAppDb: lock.primaryAppDb,
    port: c.port,
    hostPort: override ? override.port : c.hostPort,
    connectHost: override ? override.host : defaultConnectHost,
    rsName: c.rsName,
    rootUsername: c.rootUsername,
    rootPassword,
    apps,
    declaredAppDbs: c.declaredAppDbs,
    nodeOs: primaryNode.os,
    ...(sshTarget ? { sshTarget } : {}),
    stackDir,
    backupDir,
    containerName,
    containerHost,
    toolsImage: `${c.stackPrefix}-tools:${resolveToolsImageTagLiteral(imageTag)}`,
    podmanBin:
      primaryNode.podmanBin ??
      (primaryNode.os === 'macos' ? '/opt/homebrew/bin/podman' : 'podman'),
    networkName: `${c.stackPrefix}-${lock.fingerprint}-net`,
    networkMode,
    backupMinFreeMb: c.backupMinFreeMb,
  };
};

/** 只读加载 `codd` 目标清单与 `<stem>.lock.json` 并按优先级在内存中解析运行期凭据 */
export const loadCoddMigrationTarget = (
  opts: LoadTargetOpts,
): ResolvedCoddMigrationTarget => {
  const { locale } = opts;
  const env = opts.env ?? process.env;
  const rawBase = opts.workDir ?? process.cwd();
  const rawManifestPath = joinRawUncollapsed(rawBase, opts.manifestPath);
  assertSafeStateFile(rawManifestPath, locale);
  const resolvedManifestPath = resolve(rawBase, opts.manifestPath);

  let manifest: DeployManifest;
  try {
    manifest = JSON.parse(
      readManifestFileText(resolvedManifestPath, locale),
    ) as DeployManifest;
  } catch (err) {
    if (err instanceof MigrateError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `读取目标清单失败 (${resolvedManifestPath}): ${detail}`,
        `Failed to load target manifest (${resolvedManifestPath}): ${detail}`,
      ),
    );
  }
  validateManifest(manifest, locale);

  const declaredAppDbs = manifest.apps.map((a) => a.db);
  assertNoOrphanCoddDatabases(
    opts.mappings,
    declaredAppDbs,
    resolvedManifestPath,
    locale,
  );

  if (opts.lockFile) {
    assertSafeStateFile(joinRawUncollapsed(rawBase, opts.lockFile), locale);
  }
  const lockFile = opts.lockFile
    ? resolve(rawBase, opts.lockFile)
    : deriveCompanionLockPath(resolvedManifestPath);
  const lock = readExistingLockReadOnly(lockFile, resolvedManifestPath, locale);

  const port = manifest.port ?? 27117;
  const hw = manifest.hardware ?? {
    cpuCores: 2,
    memoryGb: 2,
    diskGb: 32,
    workload: 'balanced' as const,
  };
  const common: CommonTargetContext = {
    manifest,
    lock,
    resolvedManifestPath,
    lockFile,
    deployId: `${manifest.mode}-${manifest.name}`,
    stackPrefix: manifest.stackPrefix ?? lock.stackPrefix ?? 'mongo',
    port,
    hostPort: manifest.hostPort ?? port,
    rsName: manifest.rsName ?? 'rs0',
    rootUsername: manifest.auth?.rootUsername ?? lock.rootUsername,
    declaredAppDbs,
    backupMinFreeMb:
      manifest.backupMinFreeMb ?? computeSizing(hw, locale).backupMinFreeMb,
    envRootPwd: opts.rootPassword?.trim() || env.CODD_TO_PASSWORD?.trim(),
    envAppPwd: env.CODD_TO_APP_PASSWORD?.trim(),
  };

  return manifest.mode === 'k8s-single' || manifest.mode === 'k8s-rs'
    ? buildK8sMigrationTarget(opts, common)
    : buildPodmanMigrationTarget(opts, common);
};

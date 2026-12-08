/**
 * Podman 部署包渲染器 (支持 `single` 单节点与 `replica-set` 3 物理节点高可用副本集)。
 * 严格分离 `.env` (0644 纯无敏, 随时安全覆写) 与 `.env.secrets` (0600 凭据, 仅首次创建时产出)。
 */
import { chmodSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { readTemplateFile } from './assets.ts';
import {
  type ResolvedPodmanNode,
  buildMongodBindLine,
  buildNetworkFragments,
  buildPodmanAppUris,
  computeRsMemberHost,
  emitMacosPlist,
  formatScenarioPostSteps,
  formatUploadNextStep,
  writeLfFile,
} from './emit-podman-helpers.ts';
import {
  buildToolsPackageFiles,
  formatBlockCompressorReason,
  resolveMongoImageSep,
  resolveToolsImageTagExpr,
} from './emit-podman-image.ts';
import { resolvePodmanNodesAndTargets } from './emit-podman-nodes.ts';
import type { ComputedSizing, HardwareSpec } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import { parseSshInput } from './ssh.ts';
import type { CoddCredentialPlan } from './state-plan.ts';
import { writeSecretFile } from './state.ts';
import type {
  AppInput,
  DeployManifest,
  InstanceLock,
  NetworkMode,
  PodmanTargetSummary,
} from './types.ts';
import { IPV4_RE } from './validate.ts';

export { resolvePodmanNodesAndTargets };

const STATIC_PODMAN_FILES = [
  'init.js',
  '.dockerignore',
  'lib.ts',
  'backup.ts',
  'drill.ts',
  'restore.ts',
  'tune-linux-host.sh',
];

export interface PodmanEmitContext {
  podmanTplDir: string;
  outDir: string;
  stagingOutDir?: string;
  deployId: string;
  manifest: DeployManifest;
  hw: HardwareSpec;
  sizing: ComputedSizing;
  plan: CoddCredentialPlan;
  prevLock: InstanceLock | null;
  bundleDirs: string[];
  nextSteps: string[];
  warnings: string[];
  locale?: CoddLocale;
}

export interface PodmanEmitOutput {
  targets: PodmanTargetSummary[];
  backupDirs: string[];
  appUrisByDb: Record<string, string[]>;
}

interface PodmanTemplates {
  composeTmpl: string;
  mongodTmpl: string;
  envTmpl: string;
  envSecretsTmpl: string;
  plistTmpl: string;
  makeRendered: string;
  dockerfileRendered: string;
  bunfigRendered: string;
  toolsPkg: string;
  toolsLock: string;
}

const buildNodeSharedVars = (input: {
  ctx: PodmanEmitContext;
  node: ResolvedPodmanNode;
  stackPrefix: string;
  port: number;
  hostPort: number;
  rsName: string;
  rsRole: string;
}) => {
  const { ctx, node, stackPrefix, port, hostPort, rsName, rsRole } = input;
  const { deployId, manifest, sizing, plan } = ctx;
  const imageTag = manifest.imageTag ?? '9.0.8';
  const toolsTag = resolveToolsImageTagExpr(imageTag);
  return {
    DEPLOY_ID: deployId,
    NODE_NAME: node.nodeName,
    HARDWARE_SUMMARY: sizing.hardwareSummary,
    FORMULA_SUMMARY: sizing.formulaSummary,
    STACK_PREFIX: stackPrefix,
    FINGERPRINT: plan.fingerprint,
    CODD_LOCALE: ctx.locale === 'en' ? 'en' : 'zh',
    TZ: manifest.tz ?? 'Asia/Shanghai',
    MONGO_IMAGE_NAME: manifest.imageName ?? 'mongo',
    MONGO_IMAGE_TAG: imageTag,
    MONGO_IMAGE_SEP: resolveMongoImageSep(imageTag),
    TOOLS_IMAGE_TAG_EXPR: toolsTag.composeTagExpr,
    BUN_IMAGE: manifest.bunImage ?? 'oven/bun:1.4.5-slim',
    TOOLS_IMAGE_NAME: `${stackPrefix}-tools`,
    MONGO_BIND_IP: node.bindIp,
    MONGO_PORT: port,
    MONGO_HOST_PORT: hostPort,
    RS_NAME: rsName,
    RS_ROLE: rsRole,
    WT_CACHE_GB: sizing.wtCacheGb,
    CPU_LIMIT: sizing.cpuLimit,
    MEMORY_LIMIT: sizing.memoryLimitPodman,
    MEMORY_RESERVATION: sizing.memoryReservationPodman,
    BACKUP_CONCURRENCY: sizing.backupConcurrency,
    BACKUP_MIN_FREE_MB: manifest.backupMinFreeMb ?? sizing.backupMinFreeMb,
    BACKUP_MAX_TOTAL_MB: manifest.backupMaxTotalMb ?? sizing.backupMaxTotalMb,
    KEEP_DAILY: manifest.keepDaily ?? 7,
    KEEP_WEEKLY: manifest.keepWeekly ?? 4,
  };
};

const emitSinglePodmanNode = (opts: {
  ctx: PodmanEmitContext;
  tpls: PodmanTemplates;
  resolvedNodes: ResolvedPodmanNode[];
  idx: number;
  rsMembers: string;
  primaryApp: AppInput;
  extraAppsStr: string;
}): ReturnType<typeof parseSshInput> | null => {
  const { ctx, tpls, resolvedNodes, idx, rsMembers, primaryApp, extraAppsStr } =
    opts;
  const { podmanTplDir, outDir, deployId, manifest, hw, sizing, plan } = ctx;
  const node = resolvedNodes[idx]!;
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const port = manifest.port ?? 27117;
  const hostPort = manifest.hostPort ?? port;
  const rsName = manifest.rsName ?? 'rs0';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';

  const dirName = node.bundleDirName;
  const bundleDir = join(outDir, dirName);
  const writeDir =
    ctx.stagingOutDir !== undefined
      ? join(ctx.stagingOutDir, dirName)
      : bundleDir;
  if (ctx.stagingOutDir === undefined) {
    rmSync(writeDir, { recursive: true, force: true });
  }
  mkdirSync(writeDir, { recursive: true });
  ctx.bundleDirs.push(bundleDir);

  for (const f of STATIC_PODMAN_FILES) {
    writeLfFile(join(writeDir, f), readTemplateFile(podmanTplDir, f));
  }
  chmodSync(join(writeDir, 'tune-linux-host.sh'), 0o755);

  const peers = resolvedNodes.filter((_, j) => j !== idx);
  const rsRole = idx === 0 ? 'primary' : 'secondary';
  const net = buildNetworkFragments({
    manifest,
    networkMode,
    node,
    stackPrefix,
    fingerprint: plan.fingerprint,
    port,
    hostPort,
  });
  const rsSelfHostExtra =
    manifest.mode === 'replica-set' &&
    networkMode === 'host' &&
    !IPV4_RE.test(node.host)
      ? '      - "${RS_SELF_HOST}:${MONGO_BIND_IP}"\n'
      : '';

  const sharedVars = buildNodeSharedVars({
    ctx,
    node,
    stackPrefix,
    port,
    hostPort,
    rsName,
    rsRole,
  });

  const composeRendered = renderTemplate(
    'podman-compose.yml.tmpl',
    tpls.composeTmpl,
    {
      ...sharedVars,
      STOP_GRACE_PERIOD: sizing.stopGracePeriodSec,
      NOFILE_ULIMIT: sizing.nofileUlimit,
      LOG_MAX_SIZE: sizing.logMaxSize,
      RS_SELF_HOST_EXTRA: rsSelfHostExtra,
      MONGO_NETWORK_SECTION: net.mongoNetworkSection,
      CLIENT_NETWORK_SECTION: net.clientNetworkSection,
      TOP_NETWORKS_SECTION: net.topNetworksSection,
      MONGO_CLIENT_HOST: net.mongoClientHost,
    },
    ctx.locale,
  );
  const mongodRendered = renderTemplate(
    'mongod.conf.tmpl',
    tpls.mongodTmpl,
    {
      DEPLOY_ID: deployId,
      NODE_NAME: node.nodeName,
      BLOCK_COMPRESSOR_REASON: formatBlockCompressorReason(
        sizing.workload,
        sizing.blockCompressor,
        ctx.locale,
      ),
      MAX_CONNS_FORMULA: loc(
        ctx.locale,
        `${sizing.maxIncomingConnections} (非缓存内存安全上限)`,
        `${sizing.maxIncomingConnections} (non-cache RAM safe ceiling)`,
      ),
      OPLOG_FORMULA: loc(
        ctx.locale,
        `${sizing.oplogSizeMb} MB (磁盘 ${hw.diskGb}G x ${sizing.workload})`,
        `${sizing.oplogSizeMb} MB (disk ${hw.diskGb}G x ${sizing.workload})`,
      ),
      BLOCK_COMPRESSOR: sizing.blockCompressor,
      NET_BIND_LINE: buildMongodBindLine(networkMode, node.bindIp),
      MAX_INCOMING_CONNECTIONS: sizing.maxIncomingConnections,
      RS_NAME: rsName,
      OPLOG_SIZE_MB: sizing.oplogSizeMb,
      SLOW_OP_THRESHOLD_MS: sizing.slowOpThresholdMs,
    },
    ctx.locale,
  );
  const envRendered = renderTemplate(
    '.env.tmpl',
    tpls.envTmpl,
    {
      ...sharedVars,
      MONGO_INITDB_ROOT_USERNAME: plan.rootUsername,
      MONGO_APP_DATABASE: primaryApp.db,
      MONGO_APP_USER: primaryApp.user,
      MONGO_BACKUP_USER: plan.backupUsername,
      RS_MEMBER_HOST: computeRsMemberHost({
        manifest,
        networkMode,
        host: node.host,
        port,
        stackPrefix,
        fingerprint: plan.fingerprint,
      }),
      RS_SELF_HOST: manifest.mode === 'replica-set' ? node.host : '',
      RS_MEMBERS: rsMembers,
      RS_PEER_1: peers[0] ? `${peers[0].host}:${peers[0].bindIp}` : '',
      RS_PEER_2: peers[1] ? `${peers[1].host}:${peers[1].bindIp}` : '',
      BACKUP_DIR: node.isolatedBackupDir,
    },
    ctx.locale,
  );

  writeLfFile(join(writeDir, 'podman-compose.yml'), composeRendered);
  writeLfFile(join(writeDir, 'mongod.conf'), mongodRendered);
  writeLfFile(join(writeDir, 'Makefile'), tpls.makeRendered);
  writeLfFile(join(writeDir, 'Dockerfile'), tpls.dockerfileRendered);
  writeLfFile(join(writeDir, 'bunfig.toml'), tpls.bunfigRendered);
  writeLfFile(join(writeDir, 'package.json'), tpls.toolsPkg);
  writeLfFile(join(writeDir, 'bun.lock'), tpls.toolsLock);
  writeLfFile(join(writeDir, '.env'), envRendered);

  // 物理铁律: 仅首次创建 (emitSecrets=true) 写出 0600 .env.secrets; 二次更新/增量/轮换 dist/ 100% 无敏
  if (plan.emitSecrets) {
    const secretsRendered = renderTemplate(
      '.env.secrets.tmpl',
      tpls.envSecretsTmpl,
      {
        DEPLOY_ID: deployId,
        NODE_NAME: node.nodeName,
        MONGO_INITDB_ROOT_PASSWORD: plan.generatedRootPassword!,
        MONGO_APP_PASSWORD: plan.generatedAppPasswords[primaryApp.db]!,
        MONGO_EXTRA_APPS: extraAppsStr,
        MONGO_BACKUP_PASSWORD: plan.generatedBackupPassword!,
        MONGO_KEYFILE:
          manifest.mode === 'replica-set' ||
          (manifest.auth?.keyFile?.trim() ?? '') !== ''
            ? (plan.generatedKeyFile ?? '')
            : '',
      },
      ctx.locale,
    );
    writeSecretFile(
      join(writeDir, '.env.secrets'),
      secretsRendered,
      0o600,
      ctx.locale,
    );
  }

  if (node.os === 'macos') {
    emitMacosPlist({
      node,
      bundleDir: writeDir,
      dirName,
      stackPrefix,
      manifestName: manifest.name,
      fingerprint: plan.fingerprint,
      plistTmpl: tpls.plistTmpl,
      warnings: ctx.warnings,
      locale: ctx.locale,
    });
  }

  const parsedSsh = node.sshTarget
    ? parseSshInput(node.sshTarget, 'sshTarget', ctx.locale)
    : null;
  ctx.nextSteps.push(
    formatUploadNextStep({
      nodeName: node.nodeName,
      rsRole,
      bundleDir,
      remoteStackDir: node.remoteStackDir,
      parsedSsh,
      excludeSecrets: !plan.emitSecrets,
      locale: ctx.locale,
    }),
  );
  return parsedSsh;
};

/** 渲染并写出 Podman 部署包, 返回无敏拓扑摘要、备份目录与本次新生成账号的即用连接 URI */
export const emitPodmanBundles = (ctx: PodmanEmitContext): PodmanEmitOutput => {
  const { podmanTplDir, deployId, manifest, plan, prevLock } = ctx;
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const toolsImageName = `${stackPrefix}-tools`;
  const port = manifest.port ?? 27117;
  const hostPort = manifest.hostPort ?? port;
  const rsName = manifest.rsName ?? 'rs0';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';

  const primaryApp = plan.orderedApps[0]!;
  const extraAppsStr = plan.emitSecrets
    ? plan.orderedApps
        .slice(1)
        .map((a) => `${a.db}:${a.user}:${plan.generatedAppPasswords[a.db]!}`)
        .join(',')
    : '';

  const { toolsPkg, toolsLock } = buildToolsPackageFiles(
    podmanTplDir,
    toolsImageName,
    ctx.locale,
  );
  const imageTag = manifest.imageTag ?? '9.0.8';
  const toolsTag = resolveToolsImageTagExpr(imageTag);
  const tpls: PodmanTemplates = {
    composeTmpl: readTemplateFile(podmanTplDir, 'podman-compose.yml.tmpl'),
    mongodTmpl: readTemplateFile(podmanTplDir, 'mongod.conf.tmpl'),
    envTmpl: readTemplateFile(podmanTplDir, '.env.tmpl'),
    envSecretsTmpl: readTemplateFile(podmanTplDir, '.env.secrets.tmpl'),
    plistTmpl: readTemplateFile(podmanTplDir, 'mongo-backup.plist.tmpl'),
    makeRendered: renderTemplate(
      'Makefile.tmpl',
      readTemplateFile(podmanTplDir, 'Makefile.tmpl'),
      {
        DEPLOY_ID: deployId,
        STACK_PREFIX: stackPrefix,
        TOOLS_IMAGE_NAME: toolsImageName,
        TOOLS_IMAGE_MAKE_TAG: toolsTag.makeTagExpr,
        MONGO_PORT: port,
        MONGO_HOST_PORT: hostPort,
      },
      ctx.locale,
    ),
    dockerfileRendered: renderTemplate(
      'Dockerfile',
      readTemplateFile(podmanTplDir, 'Dockerfile'),
      {},
      ctx.locale,
    ),
    bunfigRendered: renderTemplate(
      'bunfig.toml',
      readTemplateFile(podmanTplDir, 'bunfig.toml'),
      {},
      ctx.locale,
    ),
    toolsPkg,
    toolsLock,
  };

  const { resolvedNodes, targets, backupDirs } = resolvePodmanNodesAndTargets({
    manifest,
    fingerprint: plan.fingerprint,
    prevLock,
    newFingerprint: plan.scenario === 'initial',
  });

  const rsMembers =
    manifest.mode === 'replica-set'
      ? resolvedNodes.map((n) => `${n.host}:${port}`).join(',')
      : '';

  const parsedSshes: Array<ReturnType<typeof parseSshInput> | null> = [];
  for (let idx = 0; idx < resolvedNodes.length; idx += 1) {
    parsedSshes.push(
      emitSinglePodmanNode({
        ctx,
        tpls,
        resolvedNodes,
        idx,
        rsMembers,
        primaryApp,
        extraAppsStr,
      }),
    );
  }

  ctx.nextSteps.push(
    ...formatScenarioPostSteps({
      plan,
      mode: manifest.mode as 'single' | 'replica-set',
      nodes: resolvedNodes,
      parsedSshes,
      locale: ctx.locale,
    }),
  );

  const appUrisByDb: Record<string, string[]> = {};
  for (const app of plan.orderedApps) {
    const pwd = plan.generatedAppPasswords[app.db];
    if (!pwd) continue;
    appUrisByDb[app.db] = buildPodmanAppUris({
      manifest,
      app,
      password: pwd,
      networkMode,
      stackPrefix,
      fingerprint: plan.fingerprint,
      port,
      hostPort,
      rsName,
      resolvedNodes,
    });
  }

  return { targets, backupDirs, appUrisByDb };
};

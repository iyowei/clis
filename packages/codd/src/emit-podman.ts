/**
 * Podman 部署包渲染器 (支持 `single` 单节点与 `replica-set` 3 物理节点高可用副本集)。
 * 上游由 `generate.ts` 调用, 下游复用 `assets.ts`、`render.ts`、`emit-podman-helpers.ts`、`emit-podman-image.ts`、`ssh.ts` 与 `state.ts`。
 * 关键约束: 所有文本以 LF 写盘, `.env` 走 `writeSecretFile(..., 0o600)` 原子写, `tune-linux-host.sh` 赋 `0755`,
 * 静态运维资产含 `init.js`/`.dockerignore`/`lib.ts`/`backup.ts`/`drill.ts`/`restore.ts`/`tune-linux-host.sh`, macOS 节点额外生成 `.plist` 定时备份配置。
 */
import { chmodSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { readTemplateFile } from './assets.ts';
import {
  type ResolvedPodmanNode,
  appendSingleCreds,
  buildMongodBindLine,
  buildNetworkFragments,
  computeRsMemberHost,
  emitMacosPlist,
  formatSinglePostUploadSteps,
  formatUploadNextStep,
  writeLfFile,
} from './emit-podman-helpers.ts';
import {
  buildToolsPackageFiles,
  formatBlockCompressorReason,
  resolveMongoImageSep,
  resolveToolsImageTagExpr,
} from './emit-podman-image.ts';
import type { ComputedSizing, HardwareSpec } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import {
  deriveRemoteHome,
  parseSshInput,
  resolveServerStackDir,
} from './ssh.ts';
import { writeSecretFile } from './state.ts';
import type {
  AppInput,
  DeployManifest,
  GenerateState,
  NetworkMode,
} from './types.ts';
import { IPV4_RE } from './validate.ts';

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
  state: GenerateState;
  backupDirs: string[];
  bundleDirs: string[];
  credLines: string[];
  nextSteps: string[];
  warnings: string[];
  locale?: CoddLocale;
}

interface PodmanTemplates {
  composeTmpl: string;
  mongodTmpl: string;
  envTmpl: string;
  plistTmpl: string;
  makeRendered: string;
  dockerfileRendered: string;
  bunfigRendered: string;
  toolsPkg: string;
  toolsLock: string;
}

interface SharedNodeVarsInput {
  ctx: PodmanEmitContext;
  node: ResolvedPodmanNode;
  stackPrefix: string;
  port: number;
  hostPort: number;
  rsName: string;
  rsRole: string;
}

const buildNodeSharedVars = (input: SharedNodeVarsInput) => {
  const { ctx, node, stackPrefix, port, hostPort, rsName, rsRole } = input;
  const { deployId, manifest, sizing, state } = ctx;
  const imageTag = manifest.imageTag ?? '9.0.8';
  const toolsTag = resolveToolsImageTagExpr(imageTag);
  return {
    DEPLOY_ID: deployId,
    NODE_NAME: node.nodeName,
    HARDWARE_SUMMARY: sizing.hardwareSummary,
    FORMULA_SUMMARY: sizing.formulaSummary,
    STACK_PREFIX: stackPrefix,
    FINGERPRINT: state.fingerprint,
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
}): {
  remoteStackDir: string;
  parsedSsh: ReturnType<typeof parseSshInput> | null;
} => {
  const { ctx, tpls, resolvedNodes, idx, rsMembers, primaryApp, extraAppsStr } =
    opts;
  const { podmanTplDir, outDir, deployId, manifest, hw, sizing, state } = ctx;
  const node = resolvedNodes[idx]!;
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const port = manifest.port ?? 27117;
  const hostPort = manifest.hostPort ?? port;
  const rsName = manifest.rsName ?? 'rs0';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';

  const dirName =
    manifest.mode === 'single'
      ? `${stackPrefix}-${manifest.name}-${state.fingerprint}`
      : `${stackPrefix}-${manifest.name}-${state.fingerprint}-${node.nodeName}`;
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
    fingerprint: state.fingerprint,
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
      MONGO_INITDB_ROOT_USERNAME: state.rootUsername,
      MONGO_INITDB_ROOT_PASSWORD: state.rootPassword,
      MONGO_APP_DATABASE: primaryApp.db,
      MONGO_APP_USER: primaryApp.user,
      MONGO_APP_PASSWORD: state.appPasswords[primaryApp.db]!,
      MONGO_EXTRA_APPS: extraAppsStr,
      MONGO_BACKUP_USER: state.backupUsername,
      MONGO_BACKUP_PASSWORD: state.backupPassword,
      RS_MEMBER_HOST: computeRsMemberHost({
        manifest,
        networkMode,
        host: node.host,
        port,
        stackPrefix,
        fingerprint: state.fingerprint,
      }),
      MONGO_KEYFILE:
        manifest.mode === 'replica-set' ||
        (manifest.auth?.keyFile?.trim() ?? '') !== ''
          ? state.keyFile
          : '',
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
  writeSecretFile(join(writeDir, '.env'), envRendered, 0o600, ctx.locale);

  if (node.os === 'macos') {
    emitMacosPlist({
      node,
      bundleDir: writeDir,
      dirName,
      stackPrefix,
      manifestName: manifest.name,
      fingerprint: state.fingerprint,
      plistTmpl: tpls.plistTmpl,
      warnings: ctx.warnings,
      locale: ctx.locale,
    });
  }

  const parsedSsh = node.sshTarget
    ? parseSshInput(node.sshTarget, 'sshTarget', ctx.locale)
    : null;
  const remoteStackDir = node.stackDir
    ? resolveServerStackDir(
        node.stackDir,
        deriveRemoteHome(node.isolatedBackupDir, node.os) ?? '~',
        dirName,
        stackPrefix,
        manifest.name,
        state.fingerprint,
      )
    : `~/srv/stacks/${dirName}`;
  ctx.nextSteps.push(
    formatUploadNextStep({
      nodeName: node.nodeName,
      rsRole,
      bundleDir,
      remoteStackDir,
      parsedSsh,
      locale: ctx.locale,
    }),
  );
  return { remoteStackDir, parsedSsh };
};

/**
 * 渲染并写出 Podman 部署包 (`single` 产出 1 个目录, `replica-set` 产出 3 个节点目录),
 * 同时就地回填 `ctx.bundleDirs`、`ctx.credLines`、`ctx.nextSteps` 与 `ctx.warnings`。
 *
 * 关键默认值: `stackPrefix='mongo'`, `port=27117`, `hostPort=port`, `rsName='rs0'`,
 * `networkMode='bridge'`, `tz='Asia/Shanghai'`, `imageName='mongo'`, `imageTag='9.0.8'`,
 * `bunImage='oven/bun:1.4.5-slim'`, `keepDaily=7`, `keepWeekly=4`。
 *
 * ### 数据流转示例
 * ```text
 * Input:  ctx = { manifest: { mode: 'single', name: 'app', apps: [{ db: 'shop', user: 'u' }],
 *                             nodes: [{ os: 'linux', backupDir: '/home/ops/srv/backups' }] },
 *                 state: { fingerprint: 'a1b2c3d4e5f6', ... }, sizing, outDir: '/work/dist', ... }
 * Step 1: 读取 tools.package.json / tools.bun.lock (替换包名为 `<prefix>-tools`) 及 5 份 `.tmpl` 模板
 * Step 2: 逐节点清空并重建 `<outDir>/<prefix>-<name>-<fp>[-<node>]/`: 写入 9 个静态脚本 (含 backup/restore/drill),
 *         渲染 podman-compose.yml / mongod.conf / Makefile / .env (0600), macOS 节点补写 `.plist`
 * Step 3: 按单机或副本集追加连接串至 ctx.credLines 与上传/启动指引至 ctx.nextSteps
 * Output: void (产物落盘至 ctx.bundleDirs, 凭证与指引写入 ctx)
 * ```
 */
export const emitPodmanBundles = (ctx: PodmanEmitContext): void => {
  const { podmanTplDir, deployId, manifest, state } = ctx;
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const toolsImageName = `${stackPrefix}-tools`;
  const port = manifest.port ?? 27117;
  const hostPort = manifest.hostPort ?? port;
  const rsName = manifest.rsName ?? 'rs0';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';

  const primaryApp = manifest.apps[0]!;
  const extraAppsStr = manifest.apps
    .slice(1)
    .map((a) => `${a.db}:${a.user}:${state.appPasswords[a.db]}`)
    .join(',');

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

  const resolvedNodes: ResolvedPodmanNode[] = manifest.nodes!.map((n, idx) => {
    const nodeName =
      n.name || (manifest.mode === 'single' ? 'main' : `node${idx + 1}`);
    return {
      ...n,
      nodeName,
      host: n.host || (manifest.mode === 'single' ? '127.0.0.1' : nodeName),
      bindIp: n.bindIp ?? '127.0.0.1',
      isolatedBackupDir: ctx.backupDirs[idx]!,
    };
  });

  const rsMembers =
    manifest.mode === 'replica-set'
      ? resolvedNodes.map((n) => `${n.host}:${port}`).join(',')
      : '';

  const emittedMeta: Array<{
    remoteStackDir: string;
    parsedSsh: ReturnType<typeof parseSshInput> | null;
  }> = [];
  for (let idx = 0; idx < resolvedNodes.length; idx += 1) {
    emittedMeta.push(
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

  if (manifest.mode === 'single') {
    const primaryNode = resolvedNodes[0]!;
    const primaryMeta = emittedMeta[0]!;
    appendSingleCreds({
      manifest,
      state,
      networkMode,
      stackPrefix,
      port,
      hostPort,
      rawBindIp: primaryNode.bindIp,
      credLines: ctx.credLines,
      locale: ctx.locale,
    });
    ctx.nextSteps.push(
      ...formatSinglePostUploadSteps({
        remoteStackDir: primaryMeta.remoteStackDir,
        parsedSsh: primaryMeta.parsedSsh,
        os: primaryNode.os,
        fingerprint: state.fingerprint,
        locale: ctx.locale,
      }),
    );
  } else {
    const hostsJoined = resolvedNodes.map((n) => `${n.host}:${port}`).join(',');
    ctx.credLines.push(
      loc(
        ctx.locale,
        '# 3 物理节点高可用自动切主连接串 (若 host 为节点短名, 需在业务端与各宿主配好 DNS / /etc/hosts 解析):',
        '# 3-node HA automatic-failover URIs (if using short hostnames, configure DNS or /etc/hosts on clients and hosts):',
      ),
    );
    for (const app of manifest.apps) {
      ctx.credLines.push(
        `mongodb://${app.user}:${state.appPasswords[app.db]}@${hostsJoined}/${app.db}?replicaSet=${rsName}&authSource=${app.db}`,
      );
    }
    ctx.nextSteps.push(
      loc(
        ctx.locale,
        '先在两台 secondary 节点跑 make check-env && make up, 再在 primary 节点跑 make check-env && make up',
        'Run make check-env && make up on both secondary nodes first, then on the primary node',
      ),
    );
  }
};

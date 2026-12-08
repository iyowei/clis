/**
 * Podman 部署包渲染器 (内部模块, 不进入公开 `.d.ts`):
 * 支持 `single` 单节点与 `sentinel` 3 物理节点高可用 (1 主 2 从 + 3 哨兵)。
 * 物理分离: `.env` (0644 无敏) + `users.acl.tmpl` (0644 无敏占位) + `redis.conf` (0644 无敏) + `sentinel.conf.init` (0644 无敏);
 * 仅首次场景 (`plan.emitSecrets === true`) 写出 `.env.secrets` (`0600`), 二次/增量/轮换 100% 省略 `.env.secrets`。
 */
import { chmodSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { renderUsersAclTemplate } from './acl.ts';
import { readTemplateFile } from './assets.ts';
import {
  type ResolvedPodmanNode,
  buildPodmanNodeVars,
  resolveNodeRole,
} from './emit-podman-config.ts';
import {
  buildPodmanAppUris,
  emitMacosPlist,
  formatScenarioActionSteps,
  formatUploadNextStep,
  formatWindowsUploadStep,
  writeCrlfFile,
  writeLfFile,
  writeUtf8BomCrlfFile,
} from './emit-podman-helpers.ts';
import { resolvePodmanNodesAndTargets } from './emit-podman-nodes.ts';
import type { ComputedSizing, HardwareSpec } from './formulas.ts';
import { type ReddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import { parseSshInput } from './ssh.ts';
import type { ReddCredentialPlan } from './state-plan.ts';
import { assertSafeStateDir, writeSecretFile } from './state.ts';
import type {
  DeployManifest,
  InstanceLock,
  NetworkMode,
  PodmanTargetSummary,
} from './types.ts';

export { resolvePodmanNodesAndTargets } from './emit-podman-nodes.ts';

export interface PodmanEmitContext {
  podmanTplDir: string;
  outDir: string;
  stagingOutDir?: string;
  deployId: string;
  manifest: DeployManifest;
  hw: HardwareSpec;
  sizing: ComputedSizing;
  plan: ReddCredentialPlan;
  prevLock: InstanceLock | null;
  bundleDirs: string[];
  nextSteps: string[];
  warnings: string[];
  locale?: ReddLocale;
  platform?: NodeJS.Platform;
}

export interface PodmanEmitOutput {
  targets: PodmanTargetSummary[];
  backupDirs: string[];
  appUrisByName: Record<string, string[]>;
}

interface PodmanTemplates {
  composeTmpl: string;
  redisConfTmpl: string;
  sentinelConfTmpl: string;
  envTmpl: string;
  envSecretsTmpl: string;
  makeTmpl: string;
  tuneTmpl: string;
  backupTmpl: string;
  restoreTmpl: string;
  benchTmpl: string;
  plistTmpl: string;
  ps1Tmpl: string;
  cmdTmpl: string;
}

const buildSecretsFileVars = (
  ctx: PodmanEmitContext,
  node: ResolvedPodmanNode,
): Record<string, string> => {
  const { deployId, manifest, plan } = ctx;
  const appPairs = manifest.apps
    .map((a) => `${a.name}:${plan.generatedAppPasswords[a.name] ?? ''}`)
    .join(',');
  return {
    DEPLOY_ID: deployId,
    NODE_NAME: node.nodeName,
    REDIS_ADMIN_PASSWORD: plan.generatedAdminPassword ?? '',
    REDIS_PROBE_PASSWORD: plan.generatedProbePassword ?? '',
    REDIS_BACKUP_PASSWORD: plan.generatedBackupPassword ?? '',
    REDIS_REPL_PASSWORD: plan.generatedReplPassword ?? '',
    REDIS_SENTINEL_PASSWORD: plan.generatedSentinelPassword ?? '',
    REDIS_APP_PASSWORDS: appPairs,
  };
};

const emitSinglePodmanNode = (opts: {
  ctx: PodmanEmitContext;
  tpls: PodmanTemplates;
  resolvedNodes: ResolvedPodmanNode[];
  idx: number;
  usersAclTmpl: string;
}): {
  remoteStackDir: string;
  parsedSsh: ReturnType<typeof parseSshInput> | null;
} => {
  const { ctx, tpls, resolvedNodes, idx, usersAclTmpl } = opts;
  const { outDir, manifest, plan } = ctx;
  const node = resolvedNodes[idx]!;
  const primaryNode = resolvedNodes[0]!;
  const stackPrefix = manifest.stackPrefix ?? 'redis';
  const port = manifest.port ?? 6479;
  const hostPort = manifest.hostPort ?? port;
  const sentinelPort = manifest.sentinelPort ?? 26479;
  const masterName = manifest.masterName ?? 'mymaster';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';

  const dirName = node.bundleDirName;
  const bundleDir = join(outDir, dirName);
  const writeDir =
    ctx.stagingOutDir !== undefined
      ? join(ctx.stagingOutDir, dirName)
      : bundleDir;
  if (ctx.stagingOutDir === undefined) {
    assertSafeStateDir(writeDir, ctx.locale);
    rmSync(writeDir, { recursive: true, force: true });
  }
  mkdirSync(writeDir, { recursive: true });
  ctx.bundleDirs.push(bundleDir);

  const vars = buildPodmanNodeVars({
    deployId: ctx.deployId,
    manifest,
    sizing: ctx.sizing,
    plan,
    locale: ctx.locale,
    node,
    primaryNode,
    idx,
    stackPrefix,
    port,
    hostPort,
    sentinelPort,
    masterName,
    networkMode,
  });

  writeLfFile(
    join(writeDir, 'podman-compose.yml'),
    renderTemplate(
      'podman-compose.yml.tmpl',
      tpls.composeTmpl,
      vars,
      ctx.locale,
    ),
  );
  if (node.os === 'windows') {
    writeUtf8BomCrlfFile(
      join(writeDir, 'redd.ps1'),
      renderTemplate('redd.ps1.tmpl', tpls.ps1Tmpl, vars, ctx.locale),
    );
    writeCrlfFile(
      join(writeDir, 'redd.cmd'),
      renderTemplate('redd.cmd.tmpl', tpls.cmdTmpl, vars, ctx.locale),
    );
  } else {
    writeLfFile(
      join(writeDir, 'Makefile'),
      renderTemplate('Makefile.tmpl', tpls.makeTmpl, vars, ctx.locale),
    );
    const scripts: Array<readonly [string, string, string]> = [
      ['tune-linux-host.sh', 'tune-linux-host.sh.tmpl', tpls.tuneTmpl],
      ['backup.sh', 'backup.sh.tmpl', tpls.backupTmpl],
      ['restore.sh', 'restore.sh.tmpl', tpls.restoreTmpl],
      ['bench.sh', 'bench.sh.tmpl', tpls.benchTmpl],
    ];
    for (const [outName, tmplName, tmplText] of scripts) {
      const abs = join(writeDir, outName);
      writeLfFile(abs, renderTemplate(tmplName, tmplText, vars, ctx.locale));
      chmodSync(abs, 0o755);
    }
  }

  // 所有常规配置与 ACL 模板均为 0644 零明文
  writeLfFile(
    join(writeDir, '.env'),
    renderTemplate('.env.tmpl', tpls.envTmpl, vars, ctx.locale),
  );
  writeLfFile(join(writeDir, 'users.acl.tmpl'), usersAclTmpl);
  writeLfFile(
    join(writeDir, 'redis.conf'),
    renderTemplate('redis.conf.tmpl', tpls.redisConfTmpl, vars, ctx.locale),
  );
  if (manifest.mode === 'sentinel') {
    writeLfFile(
      join(writeDir, 'sentinel.conf.init'),
      renderTemplate(
        'sentinel.conf.tmpl',
        tpls.sentinelConfTmpl,
        vars,
        ctx.locale,
      ),
    );
  }

  // 仅首次场景写出 0600 .env.secrets; 二次/增量/轮换严格省略
  if (plan.emitSecrets) {
    writeSecretFile(
      join(writeDir, '.env.secrets'),
      renderTemplate(
        '.env.secrets.tmpl',
        tpls.envSecretsTmpl,
        buildSecretsFileVars(ctx, node),
        ctx.locale,
      ),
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
  if (node.os === 'windows') {
    const targetStackDir =
      !node.stackDir && !parsedSsh ? bundleDir : node.remoteStackDir;
    const uploadStep = formatWindowsUploadStep({
      nodeName: node.nodeName,
      role: resolveNodeRole(manifest.mode, idx, true),
      bundleDir,
      targetStackDir,
      parsedSsh,
      locale: ctx.locale,
    });
    if (uploadStep !== null) {
      ctx.nextSteps.push(uploadStep);
    }
    return { remoteStackDir: targetStackDir, parsedSsh };
  }

  ctx.nextSteps.push(
    formatUploadNextStep({
      nodeName: node.nodeName,
      role: resolveNodeRole(manifest.mode, idx, true),
      bundleDir,
      remoteStackDir: node.remoteStackDir,
      parsedSsh,
      excludeSecrets: !plan.emitSecrets,
      platform: ctx.platform,
      locale: ctx.locale,
    }),
  );
  return { remoteStackDir: node.remoteStackDir, parsedSsh };
};

const formatSentinelActionStep = (opts: {
  scenario: ReddCredentialPlan['scenario'];
  resolvedNodes: readonly ResolvedPodmanNode[];
  hasAclChanged: boolean;
  locale?: ReddLocale;
}): string => {
  const { scenario, resolvedNodes, hasAclChanged, locale } = opts;
  const hasWin = resolvedNodes.some((n) => n.os === 'windows');
  const allWin = resolvedNodes.every((n) => n.os === 'windows');

  if (scenario === 'incremental') {
    if (allWin) {
      return loc(
        locale,
        '在 3 台节点 (node1/node2/node3) 同步 users.acl.tmpl 后依次通过 stdin 执行 .\\redd.cmd add-app && .\\redd.cmd acl-reload',
        'Sync users.acl.tmpl to all 3 nodes (node1/node2/node3), then run .\\redd.cmd add-app && .\\redd.cmd acl-reload on each node',
      );
    }
    return loc(
      locale,
      '在 3 台节点 (node1/node2/node3) 同步无敏产物后依次通过 stdin 执行 make add-app && make acl-reload (Windows 节点用 .\\redd.cmd)',
      'Sync non-sensitive files to all 3 nodes (node1/node2/node3), then pipe new role:password into make add-app && make acl-reload on each node (.\\redd.cmd on Windows)',
    );
  }
  if (scenario === 'rotate') {
    return loc(
      locale,
      '在 3 台节点 (node1/node2/node3) 通过 stdin 执行 make apply-secrets && make acl-reload 应用轮换凭据 (Windows 用 .\\redd.cmd; admin/repl/sentinel 保持不变)',
      'On all 3 nodes (node1/node2/node3) pipe updated keys into make apply-secrets && make acl-reload (.\\redd.cmd on Windows; admin/repl/sentinel untouched)',
    );
  }
  if (scenario === 'rotate-all') {
    return loc(
      locale,
      '全量轮换警告: 严禁直接覆盖既有 .env.secrets; 请在维护窗口在 3 台节点 (node1/node2/node3) 通过 stdin 执行 make apply-secrets && make restart (Windows 用 .\\redd.cmd), 并同步更新各 Sentinel 节点 /data/sentinel.conf 后滚动重启',
      'Full rotation warning: never overwrite live .env.secrets directly; during a maintenance window pipe updated keys into make apply-secrets && make restart on all 3 nodes (.\\redd.cmd on Windows) and update Sentinel /data/sentinel.conf before rolling restart',
    );
  }
  if (scenario === 'update') {
    const aclSuffixZh = hasAclChanged
      ? ' 并执行 make acl-reload (Windows 用 .\\redd.cmd acl-reload)'
      : '';
    const aclSuffixEn = hasAclChanged
      ? ' and run make acl-reload (.\\redd.cmd acl-reload on Windows)'
      : '';
    return loc(
      locale,
      `在 3 台节点 (node1/node2/node3) 分别执行 make up${aclSuffixZh} (远端 .env.secrets 保持不变)`,
      `Run make up${aclSuffixEn} on all 3 nodes (node1/node2/node3; remote .env.secrets untouched)`,
    );
  }
  if (allWin) {
    return loc(
      locale,
      '先在 primary 节点 (node1) 执行 .\\redd.cmd up, 随后在两台 replica 节点 (node2/node3) 执行 .\\redd.cmd up && .\\redd.cmd status',
      'Run .\\redd.cmd up on the primary node (node1) first, then run .\\redd.cmd up && .\\redd.cmd status on both replica nodes (node2/node3)',
    );
  }
  if (hasWin) {
    return loc(
      locale,
      '先在 primary 节点 (node1) 启动 (Linux/macOS 执行 make up, Windows 执行 .\\redd.cmd up), 随后在两台 replica 节点 (node2/node3) 启动并执行 status 检查',
      'Start the primary node (node1) first (make up on Linux/macOS, .\\redd.cmd up on Windows), then start both replica nodes (node2/node3) and run status',
    );
  }
  return loc(
    locale,
    '先在 primary 节点 (node1) 执行 make check-env && make up, 随后在两台 replica 节点 (node2/node3) 执行 make check-env && make up && make status',
    'Run make check-env && make up on the primary node (node1) first, then run make check-env && make up && make status on both replica nodes (node2/node3)',
  );
};

/** 渲染并写出 Podman 部署包 (`single` 1 目录 / `sentinel` 3 目录) */
export const emitPodmanBundles = (ctx: PodmanEmitContext): PodmanEmitOutput => {
  const { podmanTplDir, deployId, manifest, plan, prevLock } = ctx;
  const stackPrefix = manifest.stackPrefix ?? 'redis';
  const port = manifest.port ?? 6479;
  const hostPort = manifest.hostPort ?? port;
  const sentinelPort = manifest.sentinelPort ?? 26479;
  const masterName = manifest.masterName ?? 'mymaster';
  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';

  const tpls: PodmanTemplates = {
    composeTmpl: readTemplateFile(podmanTplDir, 'podman-compose.yml.tmpl'),
    redisConfTmpl: readTemplateFile(podmanTplDir, 'redis.conf.tmpl'),
    sentinelConfTmpl: readTemplateFile(podmanTplDir, 'sentinel.conf.tmpl'),
    envTmpl: readTemplateFile(podmanTplDir, '.env.tmpl'),
    envSecretsTmpl: readTemplateFile(podmanTplDir, '.env.secrets.tmpl'),
    makeTmpl: readTemplateFile(podmanTplDir, 'Makefile.tmpl'),
    tuneTmpl: readTemplateFile(podmanTplDir, 'tune-linux-host.sh.tmpl'),
    backupTmpl: readTemplateFile(podmanTplDir, 'backup.sh.tmpl'),
    restoreTmpl: readTemplateFile(podmanTplDir, 'restore.sh.tmpl'),
    benchTmpl: readTemplateFile(podmanTplDir, 'bench.sh.tmpl'),
    plistTmpl: readTemplateFile(podmanTplDir, 'redis-backup.plist.tmpl'),
    ps1Tmpl: readTemplateFile(podmanTplDir, 'redd.ps1.tmpl'),
    cmdTmpl: readTemplateFile(podmanTplDir, 'redd.cmd.tmpl'),
  };

  const usersAclTmpl = renderUsersAclTemplate({
    deployId,
    manifest,
    plan,
    locale: ctx.locale,
  });

  const { resolvedNodes, targets, backupDirs } = resolvePodmanNodesAndTargets({
    manifest,
    fingerprint: plan.fingerprint,
    prevLock,
    newFingerprint: plan.scenario === 'initial',
  });

  const emittedMeta: Array<{
    remoteStackDir: string;
    parsedSsh: ReturnType<typeof parseSshInput> | null;
  }> = [];
  for (let idx = 0; idx < resolvedNodes.length; idx += 1) {
    emittedMeta.push(
      emitSinglePodmanNode({ ctx, tpls, resolvedNodes, idx, usersAclTmpl }),
    );
  }

  const appUrisByName = buildPodmanAppUris({
    manifest,
    plan,
    resolvedNodes,
    stackPrefix,
    port,
    hostPort,
    sentinelPort,
    masterName,
    networkMode,
  });

  const hasAclChanged =
    plan.appDiff.aclChanged.length > 0 || plan.appDiff.removed.length > 0;
  if (manifest.mode === 'single') {
    const primaryNode = resolvedNodes[0]!;
    const primaryMeta = emittedMeta[0]!;
    ctx.nextSteps.push(
      ...formatScenarioActionSteps({
        scenario: plan.scenario,
        remoteStackDir: primaryMeta.remoteStackDir,
        parsedSsh: primaryMeta.parsedSsh,
        os: primaryNode.os,
        fingerprint: plan.fingerprint,
        hasAclChanged,
        platform: ctx.platform,
        locale: ctx.locale,
      }),
    );
  } else {
    ctx.nextSteps.push(
      formatSentinelActionStep({
        scenario: plan.scenario,
        resolvedNodes,
        hasAclChanged,
        locale: ctx.locale,
      }),
    );
  }

  return { targets, backupDirs, appUrisByName };
};

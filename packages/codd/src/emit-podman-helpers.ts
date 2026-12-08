/**
 * Podman 渲染器的纯模板辅助与交付文案工具, 由 `emit-podman.ts` 调用。
 * 覆盖 `mongod.conf` 绑定线、compose 网络拓扑片段、macOS LaunchAgent `.plist` 渲染、
 * 跨平台 (POSIX rsync / Windows scp) 四场景上传与运维指引及即用连接 URI 构造。
 */
import { writeFileSync } from 'node:fs';
import { join, posix } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import { deriveRemoteHome, resolveServerStackDir } from './ssh.ts';
import type { CoddCredentialPlan } from './state-plan.ts';
import type {
  AppInput,
  DeployManifest,
  NetworkMode,
  NodeInput,
  ParsedSshTarget,
} from './types.ts';

export interface ResolvedPodmanNode extends NodeInput {
  nodeName: string;
  host: string;
  bindIp: string;
  isolatedBackupDir: string;
  bundleDirName: string;
  remoteStackDir: string;
}

export interface NetworkFragments {
  mongoNetworkSection: string;
  clientNetworkSection: string;
  topNetworksSection: string;
  mongoClientHost: string;
}

export const toLf = (content: string): string =>
  content.replaceAll('\r\n', '\n');

export const writeLfFile = (filePath: string, content: string): void => {
  writeFileSync(filePath, toLf(content), 'utf8');
};

export const escapeXml = (str: string): string =>
  str
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&apos;');

export const buildMongodBindLine = (
  networkMode: NetworkMode,
  bindIp: string,
): string => {
  if (networkMode === 'bridge' || bindIp === '0.0.0.0') {
    return 'bindIpAll: true';
  }
  if (bindIp === '127.0.0.1') {
    return 'bindIp: "127.0.0.1"';
  }
  return `bindIp: "127.0.0.1,${bindIp}"`;
};

export const computeRsMemberHost = (opts: {
  manifest: DeployManifest;
  networkMode: NetworkMode;
  host: string;
  port: number;
  stackPrefix: string;
  fingerprint: string;
}): string => {
  if (opts.manifest.mode !== 'single') return '';
  if (opts.networkMode === 'host') return `${opts.host}:${opts.port}`;
  if (opts.manifest.multiNetAlias) {
    return `${opts.stackPrefix}-${opts.fingerprint}:${opts.port}`;
  }
  return '';
};

export const buildNetworkFragments = (opts: {
  manifest: DeployManifest;
  networkMode: NetworkMode;
  node: ResolvedPodmanNode;
  stackPrefix: string;
  fingerprint: string;
  port: number;
  hostPort: number;
}): NetworkFragments => {
  const {
    manifest,
    networkMode,
    node,
    stackPrefix,
    fingerprint,
    port,
    hostPort,
  } = opts;
  const useMultiNetAlias =
    manifest.mode === 'single' &&
    networkMode === 'bridge' &&
    Boolean(manifest.multiNetAlias);
  const aliasLines = useMultiNetAlias
    ? [`          - ${stackPrefix}-${fingerprint}`]
    : ['          - mongo', '          - ${RS_SELF_HOST:-mongo-self}'];

  if (networkMode === 'host') {
    return {
      mongoNetworkSection: '    network_mode: host',
      clientNetworkSection: '    network_mode: host',
      topNetworksSection: '',
      mongoClientHost:
        node.bindIp === '0.0.0.0'
          ? '127.0.0.1'
          : `\${MONGO_BIND_IP:-${node.bindIp}}`,
    };
  }
  return {
    mongoNetworkSection: [
      '    ports:',
      `      - "\${MONGO_BIND_IP:-${node.bindIp}}:\${MONGO_HOST_PORT:-${hostPort}}:\${MONGO_PORT:-${port}}"`,
      '    networks:',
      '      mongo-net:',
      '        aliases:',
      ...aliasLines,
    ].join('\n'),
    clientNetworkSection: ['    networks:', '      - mongo-net'].join('\n'),
    topNetworksSection: [
      '',
      'networks:',
      '  mongo-net:',
      `    name: ${stackPrefix}-\${FINGERPRINT}-net`,
      '    driver: bridge',
    ].join('\n'),
    mongoClientHost: useMultiNetAlias
      ? `${stackPrefix}-${fingerprint}`
      : 'mongo',
  };
};

const DEFAULT_MACOS_PLIST_PATHS = new Set([
  '/opt/homebrew/bin',
  '/usr/local/bin',
  '/usr/bin',
  '/bin',
  '/usr/sbin',
  '/sbin',
]);

const formatSshCommand = (parsedSsh: ParsedSshTarget): string =>
  parsedSsh.normalized.startsWith('ssh ')
    ? parsedSsh.normalized
    : `ssh ${parsedSsh.target}`;

const SAFE_BARE_TILDE_REST_RE = /^[A-Za-z0-9._/@+-]+$/;

const escapePosixDoubleQuoted = (str: string): string =>
  str
    .replaceAll('\\', '\\\\')
    .replaceAll('"', '\\"')
    .replaceAll('$', '\\$')
    .replaceAll('`', '\\`');

export const escapePosixSingleQuoted = (cmd: string): string =>
  `'${cmd.replaceAll("'", "'\\''")}'`;

const escapeWinDoubleQuoted = (str: string): string =>
  str.replaceAll('"', '\\"');

export const formatPosixDirArg = (dirPath: string): string => {
  if (dirPath.startsWith('~/')) {
    const rest = dirPath.slice(2);
    if (rest.length > 0 && SAFE_BARE_TILDE_REST_RE.test(rest)) {
      return dirPath;
    }
    return `~/"${escapePosixDoubleQuoted(rest)}"`;
  }
  return `"${escapePosixDoubleQuoted(dirPath)}"`;
};

export const formatUploadNextStep = (opts: {
  nodeName: string;
  rsRole: string;
  bundleDir: string;
  remoteStackDir: string;
  parsedSsh: ParsedSshTarget | null;
  excludeSecrets?: boolean;
  platform?: NodeJS.Platform;
  locale?: CoddLocale;
}): string => {
  const {
    nodeName,
    rsRole,
    bundleDir,
    remoteStackDir,
    parsedSsh,
    excludeSecrets = false,
    platform = process.platform,
    locale,
  } = opts;
  const excludeFlag = excludeSecrets ? "--exclude='.env.secrets' " : '';
  if (platform === 'win32') {
    const scpFlags: string[] = [];
    if (parsedSsh?.port && parsedSsh.port !== 22) {
      scpFlags.push(`-P ${parsedSsh.port}`);
    }
    if (parsedSsh?.identityFile) {
      scpFlags.push(`-i "${escapeWinDoubleQuoted(parsedSsh.identityFile)}"`);
    }
    const optStr = scpFlags.length > 0 ? `${scpFlags.join(' ')} ` : '';
    const winBundleArg = `"${escapeWinDoubleQuoted(bundleDir)}"`;
    const winRemoteDir = escapeWinDoubleQuoted(remoteStackDir);
    const remoteMkdirArg = formatPosixDirArg(remoteStackDir);
    const secretNote = excludeSecrets
      ? loc(
          locale,
          '; 远端 .env.secrets 保持不动',
          '; remote .env.secrets is preserved',
        )
      : '';
    if (parsedSsh) {
      const sshCmd = formatSshCommand(parsedSsh);
      return loc(
        locale,
        `[${nodeName}/${rsRole}] ${sshCmd} mkdir -p ${remoteMkdirArg} && scp -r ${optStr}${winBundleArg} "${parsedSsh.target}:${winRemoteDir}" (Windows 提示: 如在 Git Bash/WSL 中执行可改用 rsync${secretNote})`,
        `[${nodeName}/${rsRole}] ${sshCmd} mkdir -p ${remoteMkdirArg} && scp -r ${optStr}${winBundleArg} "${parsedSsh.target}:${winRemoteDir}" (Windows tip: use rsync in Git Bash/WSL${secretNote})`,
      );
    }
    return loc(
      locale,
      `[${nodeName}/${rsRole}] scp -r ${optStr}${winBundleArg} "<user@host>:${winRemoteDir}" (Windows 提示: 请先在目标机创建父目录, 如在 Git Bash/WSL 中执行可改用 rsync${secretNote})`,
      `[${nodeName}/${rsRole}] scp -r ${optStr}${winBundleArg} "<user@host>:${winRemoteDir}" (Windows tip: create the parent directory on the target host first, or use rsync in Git Bash/WSL${secretNote})`,
    );
  }

  const dirArg = formatPosixDirArg(remoteStackDir);
  const bundleSrcArg = `"${escapePosixDoubleQuoted(`${bundleDir}/`)}"`;
  if (parsedSsh) {
    const sshCmd = formatSshCommand(parsedSsh);
    const remoteMkdir = escapePosixSingleQuoted(`mkdir -p ${dirArg}`);
    const remoteDstArg = `"${escapePosixDoubleQuoted(`${parsedSsh.target}:${remoteStackDir}/`)}"`;
    return `[${nodeName}/${rsRole}] ${sshCmd} ${remoteMkdir} && rsync -av ${excludeFlag}${parsedSsh.rsyncRshFlag}${bundleSrcArg} ${remoteDstArg}`;
  }
  const localDstArg = formatPosixDirArg(`${remoteStackDir}/`);
  return `[${nodeName}/${rsRole}] mkdir -p ${dirArg} && rsync -av ${excludeFlag}${bundleSrcArg} ${localDstArg}`;
};

export const formatScenarioPostSteps = (opts: {
  plan: CoddCredentialPlan;
  mode: 'single' | 'replica-set';
  nodes: readonly ResolvedPodmanNode[];
  parsedSshes: ReadonlyArray<ParsedSshTarget | null>;
  locale?: CoddLocale;
}): string[] => {
  const { plan, mode, nodes, parsedSshes, locale } = opts;
  const steps: string[] = [];
  const primaryNode = nodes[0]!;
  const primarySsh = parsedSshes[0] ?? null;
  const primaryDirArg = formatPosixDirArg(primaryNode.remoteStackDir);

  if (plan.scenario === 'initial') {
    if (mode === 'single') {
      if (primarySsh) {
        const sshCmd = formatSshCommand(primarySsh);
        const remoteCmd = escapePosixSingleQuoted(
          `cd ${primaryDirArg} && make up && make status`,
        );
        steps.push(
          loc(
            locale,
            `[启动与验证] ${sshCmd} ${remoteCmd} (可选: 首次部署前执行 make tune-host 完成内核调优)`,
            `[Start & Verify] ${sshCmd} ${remoteCmd} (optional: run make tune-host before first deploy for kernel tuning)`,
          ),
        );
      } else {
        steps.push(
          loc(
            locale,
            `[启动与验证] 登录目标服务器执行: cd ${primaryDirArg} && make up && make status (可选: 首次部署前执行 make tune-host 完成内核调优)`,
            `[Start & Verify] On the target server run: cd ${primaryDirArg} && make up && make status (optional: run make tune-host before first deploy for kernel tuning)`,
          ),
        );
      }
    } else {
      steps.push(
        loc(
          locale,
          '先在两台 secondary 节点跑 make check-env && make up, 再在 primary 节点跑 make check-env && make up',
          'Run make check-env && make up on both secondary nodes first, then on the primary node',
        ),
      );
    }
    if (primaryNode.os === 'macos' && mode === 'single') {
      const plistFile = `com.codd.mongo-backup-${plan.fingerprint}.plist`;
      steps.push(
        loc(
          locale,
          `[macOS 定时备份 (可选)] 在目标 Mac 执行: mkdir -p ~/Library/LaunchAgents ~/srv/logs && cp ${primaryDirArg}/${plistFile} ~/Library/LaunchAgents/ && launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/${plistFile}`,
          `[macOS Scheduled Backup (optional)] On the target Mac run: mkdir -p ~/Library/LaunchAgents ~/srv/logs && cp ${primaryDirArg}/${plistFile} ~/Library/LaunchAgents/ && launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/${plistFile}`,
        ),
      );
    }
    return steps;
  }

  if (plan.scenario === 'update') {
    steps.push(
      loc(
        locale,
        mode === 'single'
          ? `[生效更新] cd ${primaryDirArg} && make up (远端 .env.secrets 保持不变)`
          : '[生效更新] 在全部节点分别执行 make up (远端 .env.secrets 保持不变)',
        mode === 'single'
          ? `[Apply Update] cd ${primaryDirArg} && make up (remote .env.secrets untouched)`
          : '[Apply Update] Run make up on all nodes (remote .env.secrets untouched)',
      ),
    );
    return steps;
  }

  if (plan.scenario === 'incremental') {
    const addedList = plan.appDiff.added
      .map((a) => `${a.db}:${a.user}:<password>`)
      .join(' / ');
    steps.push(
      loc(
        locale,
        `[全部节点追加凭据] 在全部节点通过 stdin 执行: printf '%s\\n' '${addedList}' | make add-extra-app (从上方一次性凭据卡片复制实际密码, 保证各节点备份一致)`,
        `[Append on All Nodes] Pipe each new entry via stdin on every node: printf '%s\\n' '${addedList}' | make add-extra-app (copy password from the one-time card above)`,
      ),
      loc(
        locale,
        `[主节点建号] 在主节点执行 1 次: cd ${primaryDirArg} && make init`,
        `[Provision on Primary] Run once on the primary node: cd ${primaryDirArg} && make init`,
      ),
    );
    return steps;
  }

  if (plan.scenario === 'rotate') {
    steps.push(
      loc(
        locale,
        '[全部节点受控轮换] 在全部节点通过 stdin 执行 make apply-secrets 更新 MONGO_BACKUP_PASSWORD / MONGO_APP_PASSWORD / MONGO_EXTRA_APPS (从上方一次性卡片复制新密码; root 与 keyFile 保持不变)',
        '[Controlled Rotation on All Nodes] Pipe updated MONGO_BACKUP_PASSWORD / MONGO_APP_PASSWORD / MONGO_EXTRA_APPS via stdin into make apply-secrets on all nodes (root & keyFile untouched)',
      ),
      loc(
        locale,
        `[主节点生效] 在主节点执行 1 次: cd ${primaryDirArg} && make init`,
        `[Activate on Primary] Run once on the primary node: cd ${primaryDirArg} && make init`,
      ),
    );
    return steps;
  }

  // rotate-all
  steps.push(
    loc(
      locale,
      '[全量轮换警告] 严禁直接覆盖既有服务器 .env.secrets; 请在维护窗口先于集群内修改 root 密码, 再在全部节点经 stdin 执行 make apply-secrets 并逐节点平滑重启',
      '[Full Rotation Warning] Never overwrite live .env.secrets via rsync; rotate root in-cluster during a maintenance window, apply via stdin to make apply-secrets on all nodes, then perform rolling restart',
    ),
  );
  return steps;
};

export const emitMacosPlist = (opts: {
  node: ResolvedPodmanNode;
  bundleDir: string;
  dirName: string;
  stackPrefix: string;
  manifestName: string;
  fingerprint: string;
  plistTmpl: string;
  warnings: string[];
  locale?: CoddLocale;
}): void => {
  const {
    node,
    bundleDir,
    dirName,
    stackPrefix,
    manifestName,
    fingerprint,
    plistTmpl,
    warnings,
    locale,
  } = opts;
  const derivedHome = deriveRemoteHome(node.isolatedBackupDir, 'macos');
  const placeholder = loc(locale, '/Users/<用户名>', '/Users/<username>');
  const home = derivedHome ?? placeholder;
  if (!derivedHome) {
    warnings.push(
      loc(
        locale,
        `macOS 节点 ${node.nodeName} 无法从 backupDir (${node.isolatedBackupDir}) 推导用户名, .plist 中已写入占位符 ${placeholder}, 部署前请手动替换`,
        `macOS node ${node.nodeName} could not infer a username from backupDir (${node.isolatedBackupDir}); wrote placeholder ${placeholder} into .plist — replace it manually before deploying`,
      ),
    );
  }
  const stackDir = resolveServerStackDir(
    node.stackDir,
    home,
    dirName,
    stackPrefix,
    manifestName,
    fingerprint,
  );
  const logPath = posix.join(
    home,
    'srv/logs',
    `mongo-backup-${fingerprint}.log`,
  );
  const podmanBin = node.podmanBin ?? '/opt/homebrew/bin/podman';
  const rawPodmanDir = podmanBin.includes('/') ? posix.dirname(podmanBin) : '';
  const podmanPathPrefix =
    rawPodmanDir &&
    rawPodmanDir !== '.' &&
    rawPodmanDir !== '/' &&
    !DEFAULT_MACOS_PLIST_PATHS.has(rawPodmanDir)
      ? `${escapeXml(rawPodmanDir)}:`
      : '';
  const plistRendered = renderTemplate(
    'mongo-backup.plist.tmpl',
    plistTmpl,
    {
      FINGERPRINT: escapeXml(fingerprint),
      PODMAN_PATH_PREFIX: podmanPathPrefix,
      STACK_DIR: escapeXml(stackDir),
      LOG_PATH: escapeXml(logPath),
    },
    locale,
  );
  writeLfFile(
    join(bundleDir, `com.codd.mongo-backup-${fingerprint}.plist`),
    plistRendered,
  );
};

export const buildPodmanAppUris = (opts: {
  manifest: DeployManifest;
  app: AppInput;
  password: string;
  networkMode: NetworkMode;
  stackPrefix: string;
  fingerprint: string;
  port: number;
  hostPort: number;
  rsName: string;
  resolvedNodes: readonly ResolvedPodmanNode[];
}): string[] => {
  const { app, password, port, resolvedNodes } = opts;
  if (opts.manifest.mode !== 'single') {
    const hostsJoined = resolvedNodes.map((n) => `${n.host}:${port}`).join(',');
    return [
      `mongodb://${app.user}:${password}@${hostsJoined}/${app.db}?replicaSet=${opts.rsName}&authSource=${app.db}`,
    ];
  }
  const uris: string[] = [];
  const primaryNode = resolvedNodes[0]!;
  if (opts.networkMode === 'bridge') {
    const bridgeHost = opts.manifest.multiNetAlias
      ? `${opts.stackPrefix}-${opts.fingerprint}`
      : 'mongo';
    uris.push(
      `mongodb://${app.user}:${password}@${bridgeHost}:${port}/${app.db}?authSource=${app.db}`,
    );
  }
  const singleHostIp =
    primaryNode.bindIp === '0.0.0.0' ? '127.0.0.1' : primaryNode.bindIp;
  uris.push(
    `mongodb://${app.user}:${password}@${singleHostIp}:${opts.hostPort}/${app.db}?authSource=${app.db}&directConnection=true`,
  );
  return uris;
};

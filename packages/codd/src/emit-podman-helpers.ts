/**
 * Podman 渲染器的纯模板辅助与交付文案工具, 由 `emit-podman.ts` 调用。
 * 覆盖 `mongod.conf` 绑定线、compose 网络拓扑片段、macOS LaunchAgent `.plist` 渲染、
 * 跨平台 (POSIX rsync / Windows scp) 上传指引、单机启动步骤与连接串汇总。
 */
import { writeFileSync } from 'node:fs';
import { join, posix } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import { deriveRemoteHome, resolveServerStackDir } from './ssh.ts';
import type {
  DeployManifest,
  GenerateState,
  NetworkMode,
  NodeInput,
  NodeOs,
  ParsedSshTarget,
} from './types.ts';

export interface ResolvedPodmanNode extends NodeInput {
  nodeName: string;
  host: string;
  bindIp: string;
  isolatedBackupDir: string;
}

export interface SingleCredsInput {
  manifest: DeployManifest;
  state: GenerateState;
  networkMode: NetworkMode;
  stackPrefix: string;
  port: number;
  hostPort: number;
  rawBindIp: string;
  credLines: string[];
  locale?: CoddLocale;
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

/**
 * 推导 mongod.conf net 段绑定配置:
 * - bridge 模式由宿主机 ports 映射控制暴露网卡, 容器内维持 bindIpAll: true;
 * - host 模式严禁默认 bindIpAll: true 架空 bindIp:
 *   - 127.0.0.1 -> 仅绑定本机回环;
 *   - 自定义私网/WireGuard IP -> 绑定 127.0.0.1,<bindIp> (保本机探活/make shell 可达且不暴露公网);
 *   - 显式 0.0.0.0 -> 尊重自定义渲染 bindIpAll: true。
 */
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

/** 生成 `podman-compose.yml` 网络配置片段与客户端连接主机名 (`multiNetAlias` 仅在 `single + bridge` 生效) */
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

/**
 * 对 POSIX 路径参数安全加引号:
 * - 以 `~/` 开头且后续仅含安全路径字符时保持裸写以保留家目录展开;
 * - 以 `~/` 开头但含空格或 `$` / `` ` `` / `"` / `\` 等字符时使用 `~/"..."` 并转义双引号内元字符;
 * - 其余路径统一双引号包裹并转义 `\`、`"`、`$`、`` ` ``。
 */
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
  platform?: NodeJS.Platform;
  locale?: CoddLocale;
}): string => {
  const {
    nodeName,
    rsRole,
    bundleDir,
    remoteStackDir,
    parsedSsh,
    platform = process.platform,
    locale,
  } = opts;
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
    if (parsedSsh) {
      const sshCmd = formatSshCommand(parsedSsh);
      return loc(
        locale,
        `[${nodeName}/${rsRole}] ${sshCmd} mkdir -p ${remoteMkdirArg} && scp -r ${optStr}${winBundleArg} "${parsedSsh.target}:${winRemoteDir}" (Windows 提示: 如在 Git Bash/WSL 中执行可改用 rsync)`,
        `[${nodeName}/${rsRole}] ${sshCmd} mkdir -p ${remoteMkdirArg} && scp -r ${optStr}${winBundleArg} "${parsedSsh.target}:${winRemoteDir}" (Windows tip: use rsync in Git Bash/WSL)`,
      );
    }
    return loc(
      locale,
      `[${nodeName}/${rsRole}] scp -r ${optStr}${winBundleArg} "<user@host>:${winRemoteDir}" (Windows 提示: 请先在目标机创建父目录, 如在 Git Bash/WSL 中执行可改用 rsync)`,
      `[${nodeName}/${rsRole}] scp -r ${optStr}${winBundleArg} "<user@host>:${winRemoteDir}" (Windows tip: create the parent directory on the target host first, or use rsync in Git Bash/WSL)`,
    );
  }

  const dirArg = formatPosixDirArg(remoteStackDir);
  const bundleSrcArg = `"${escapePosixDoubleQuoted(`${bundleDir}/`)}"`;
  if (parsedSsh) {
    const sshCmd = formatSshCommand(parsedSsh);
    const remoteMkdir = escapePosixSingleQuoted(`mkdir -p ${dirArg}`);
    const remoteDstArg = `"${escapePosixDoubleQuoted(`${parsedSsh.target}:${remoteStackDir}/`)}"`;
    return `[${nodeName}/${rsRole}] ${sshCmd} ${remoteMkdir} && rsync -av ${parsedSsh.rsyncRshFlag}${bundleSrcArg} ${remoteDstArg}`;
  }
  const localDstArg = formatPosixDirArg(`${remoteStackDir}/`);
  return `[${nodeName}/${rsRole}] mkdir -p ${dirArg} && rsync -av ${bundleSrcArg} ${localDstArg}`;
};

export const formatSinglePostUploadSteps = (opts: {
  remoteStackDir: string;
  parsedSsh: ParsedSshTarget | null;
  os: NodeOs;
  fingerprint: string;
  locale?: CoddLocale;
}): string[] => {
  const { remoteStackDir, parsedSsh, os, fingerprint, locale } = opts;
  const dirArg = formatPosixDirArg(remoteStackDir);
  const steps: string[] = [];
  if (parsedSsh) {
    const sshCmd = formatSshCommand(parsedSsh);
    const remoteCmd = escapePosixSingleQuoted(
      `cd ${dirArg} && make up && make status`,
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
        `[启动与验证] 登录目标服务器执行: cd ${dirArg} && make up && make status (可选: 首次部署前执行 make tune-host 完成内核调优)`,
        `[Start & Verify] On the target server run: cd ${dirArg} && make up && make status (optional: run make tune-host before first deploy for kernel tuning)`,
      ),
    );
  }
  if (os === 'macos') {
    const plistFile = `com.codd.mongo-backup-${fingerprint}.plist`;
    steps.push(
      loc(
        locale,
        `[macOS 定时备份 (可选)] 在目标 Mac 执行: mkdir -p ~/Library/LaunchAgents ~/srv/logs && cp ${dirArg}/${plistFile} ~/Library/LaunchAgents/ && launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/${plistFile}`,
        `[macOS Scheduled Backup (optional)] On the target Mac run: mkdir -p ~/Library/LaunchAgents ~/srv/logs && cp ${dirArg}/${plistFile} ~/Library/LaunchAgents/ && launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/${plistFile}`,
      ),
    );
  }
  return steps;
};

/** 渲染 macOS 节点每日定时备份 LaunchAgent `.plist`; 无法从 `backupDir` 推导 `/Users/<user>` 时写入占位符并追加告警 */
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

export const appendSingleCreds = (input: SingleCredsInput): void => {
  const {
    manifest,
    state,
    networkMode,
    stackPrefix,
    port,
    hostPort,
    rawBindIp,
    credLines,
    locale,
  } = input;
  if (networkMode === 'bridge') {
    const bridgeHost = manifest.multiNetAlias
      ? `${stackPrefix}-${state.fingerprint}`
      : 'mongo';
    credLines.push(
      loc(
        locale,
        `# 同网络容器连接串 (需挂 ${stackPrefix}-${state.fingerprint}-net):`,
        `# Same-network container URIs (attach to ${stackPrefix}-${state.fingerprint}-net):`,
      ),
    );
    for (const app of manifest.apps) {
      credLines.push(
        `mongodb://${app.user}:${state.appPasswords[app.db]}@${bridgeHost}:${port}/${app.db}?authSource=${app.db}`,
      );
    }
    credLines.push('');
  }
  const singleHostIp = rawBindIp === '0.0.0.0' ? '127.0.0.1' : rawBindIp;
  if (rawBindIp === '0.0.0.0') {
    credLines.push(
      loc(
        locale,
        '# 全网卡监听连接串 (本机填 127.0.0.1, 局域网或 WireGuard 远程免隧道直连直接把 127.0.0.1 换成服务器内网/WG IP):',
        '# All-interface URIs (use 127.0.0.1 locally, or replace 127.0.0.1 with the server LAN/WireGuard IP for direct remote access):',
      ),
    );
  } else if (singleHostIp === '127.0.0.1') {
    credLines.push(
      loc(
        locale,
        '# 宿主机回环连接串 (Compass 远程连请在 Advanced -> Proxy/SSH 勾 SSH with Identity File):',
        '# Host loopback URIs (for Compass remote access, enable Advanced -> Proxy/SSH -> SSH with Identity File):',
      ),
    );
  } else {
    credLines.push(
      loc(
        locale,
        `# 绑定网卡 (${singleHostIp}) 连接串:`,
        `# Bound interface (${singleHostIp}) URIs:`,
      ),
    );
  }
  for (const app of manifest.apps) {
    credLines.push(
      `mongodb://${app.user}:${state.appPasswords[app.db]}@${singleHostIp}:${hostPort}/${app.db}?authSource=${app.db}&directConnection=true`,
    );
  }
};

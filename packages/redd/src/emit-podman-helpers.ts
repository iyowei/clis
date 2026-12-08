/**
 * Podman 渲染器的纯交付文案、路径转义、URI 构建与 macOS LaunchAgent 辅助 (内部模块, 不进入公开 `.d.ts`)。
 */
import { writeFileSync } from 'node:fs';
import { join, posix, win32 } from 'node:path';

import type { ResolvedPodmanNode } from './emit-podman-config.ts';
import { type ReddLocale, loc } from './locale.ts';
import { renderTemplate } from './render.ts';
import { deriveRemoteHome, resolveServerStackDir } from './ssh.ts';
import type { GenerationScenario, ReddCredentialPlan } from './state-plan.ts';
import type {
  DeployManifest,
  NetworkMode,
  NodeOs,
  ParsedSshTarget,
} from './types.ts';

export const toLf = (content: string): string =>
  content.replaceAll('\r\n', '\n');

export const toCrlf = (content: string): string =>
  toLf(content).replaceAll('\n', '\r\n');

export const writeLfFile = (filePath: string, content: string): void => {
  writeFileSync(filePath, toLf(content), 'utf8');
};

export const writeCrlfFile = (filePath: string, content: string): void => {
  writeFileSync(filePath, toCrlf(content), 'utf8');
};

/** 写入带 UTF-8 BOM 与 CRLF 的 PowerShell 脚本 (避免中文 Windows PowerShell 5.1 按 ANSI 误解码) */
export const writeUtf8BomCrlfFile = (
  filePath: string,
  content: string,
): void => {
  writeFileSync(filePath, `\uFEFF${toCrlf(content)}`, 'utf8');
};

export const escapeXml = (str: string): string =>
  str
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&apos;');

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
  str.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, '$1$1');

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
  role: string;
  bundleDir: string;
  remoteStackDir: string;
  parsedSsh: ParsedSshTarget | null;
  excludeSecrets: boolean;
  platform?: NodeJS.Platform;
  locale?: ReddLocale;
}): string => {
  const {
    nodeName,
    role,
    bundleDir,
    remoteStackDir,
    parsedSsh,
    excludeSecrets,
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
    const trimmedBundle = bundleDir.replace(/[\\/]+$/, '');
    const trimmedRemote = remoteStackDir.replace(/\/+$/, '');
    const localBase = win32.basename(trimmedBundle);
    const remoteBase = posix.basename(trimmedRemote);
    const sameBase = localBase !== '' && localBase === remoteBase;
    const remoteParent = posix.dirname(trimmedRemote);
    const winSrc = sameBase ? trimmedBundle : `${trimmedBundle}\\.`;
    const winDst = sameBase ? `${remoteParent}/` : `${trimmedRemote}/`;
    const mkdirTarget = sameBase ? remoteParent : trimmedRemote;
    const winBundleArg = `"${escapeWinDoubleQuoted(winSrc)}"`;
    const winRemoteDst = escapeWinDoubleQuoted(winDst);
    const remoteMkdirArg = formatPosixDirArg(mkdirTarget);
    if (parsedSsh) {
      const sshCmd = formatSshCommand(parsedSsh);
      const remoteMkdirCmd = `"mkdir -p ${escapeWinDoubleQuoted(remoteMkdirArg)}"`;
      return loc(
        locale,
        `[${nodeName}/${role}] ${sshCmd} ${remoteMkdirCmd} && scp -r ${optStr}${winBundleArg} "${parsedSsh.target}:${winRemoteDst}" (Windows 提示: 如在 Git Bash/WSL 中执行可改用 rsync)`,
        `[${nodeName}/${role}] ${sshCmd} ${remoteMkdirCmd} && scp -r ${optStr}${winBundleArg} "${parsedSsh.target}:${winRemoteDst}" (Windows tip: use rsync in Git Bash/WSL)`,
      );
    }
    return loc(
      locale,
      `[${nodeName}/${role}] scp -r ${optStr}${winBundleArg} "<user@host>:${winRemoteDst}" (Windows 提示: 请先在目标机创建目录 ${mkdirTarget}, 如在 Git Bash/WSL 中执行可改用 rsync)`,
      `[${nodeName}/${role}] scp -r ${optStr}${winBundleArg} "<user@host>:${winRemoteDst}" (Windows tip: create ${mkdirTarget} on the target host first, or use rsync in Git Bash/WSL)`,
    );
  }

  const dirArg = formatPosixDirArg(remoteStackDir);
  const bundleSrcArg = `"${escapePosixDoubleQuoted(`${bundleDir}/`)}"`;
  if (parsedSsh) {
    const sshCmd = formatSshCommand(parsedSsh);
    const remoteMkdir = escapePosixSingleQuoted(`mkdir -p ${dirArg}`);
    const remoteDstArg = `"${escapePosixDoubleQuoted(`${parsedSsh.target}:${remoteStackDir}/`)}"`;
    return `[${nodeName}/${role}] ${sshCmd} ${remoteMkdir} && rsync -av ${excludeFlag}${parsedSsh.rsyncRshFlag}${bundleSrcArg} ${remoteDstArg}`;
  }
  const localDstArg = formatPosixDirArg(`${remoteStackDir}/`);
  return `[${nodeName}/${role}] mkdir -p ${dirArg} && rsync -av ${excludeFlag}${bundleSrcArg} ${localDstArg}`;
};

export const formatWindowsUploadStep = (opts: {
  nodeName: string;
  role: string;
  bundleDir: string;
  targetStackDir: string;
  parsedSsh: ParsedSshTarget | null;
  locale?: ReddLocale;
}): string | null => {
  const { nodeName, role, bundleDir, targetStackDir, parsedSsh, locale } = opts;
  const trimmedBundle = bundleDir.replace(/[\\/]+$/, '');
  if (parsedSsh) {
    const scpFlags: string[] = [];
    if (parsedSsh.port && parsedSsh.port !== 22) {
      scpFlags.push(`-P ${parsedSsh.port}`);
    }
    if (parsedSsh.identityFile) {
      scpFlags.push(`-i "${escapeWinDoubleQuoted(parsedSsh.identityFile)}"`);
    }
    const optStr = scpFlags.length > 0 ? `${scpFlags.join(' ')} ` : '';
    const winRemote = targetStackDir.replaceAll('\\', '/').replace(/\/+$/, '');
    const bundleArg = `"${escapeWinDoubleQuoted(trimmedBundle)}"`;
    return `[${nodeName}/${role}] scp -r ${optStr}${bundleArg} "${parsedSsh.target}:${escapeWinDoubleQuoted(winRemote)}"`;
  }
  if (trimmedBundle === targetStackDir.replace(/[\\/]+$/, '')) {
    return null;
  }
  const srcArg = `"${escapeWinDoubleQuoted(`${trimmedBundle}\\*`)}"`;
  const dstArg = `"${escapeWinDoubleQuoted(targetStackDir)}"`;
  return loc(
    locale,
    `[${nodeName}/${role}] 在 PowerShell 复制产物到部署目录: New-Item -ItemType Directory -Force ${dstArg} | Out-Null; Copy-Item -Recurse -Force ${srcArg} ${dstArg}`,
    `[${nodeName}/${role}] Copy bundle in PowerShell: New-Item -ItemType Directory -Force ${dstArg} | Out-Null; Copy-Item -Recurse -Force ${srcArg} ${dstArg}`,
  );
};

export const formatScenarioActionSteps = (opts: {
  scenario: GenerationScenario;
  remoteStackDir: string;
  parsedSsh: ParsedSshTarget | null;
  os: NodeOs;
  fingerprint: string;
  hasAclChanged: boolean;
  platform?: NodeJS.Platform;
  locale?: ReddLocale;
}): string[] => {
  const {
    scenario,
    remoteStackDir,
    parsedSsh,
    os,
    fingerprint,
    hasAclChanged,
    platform = process.platform,
    locale,
  } = opts;
  const steps: string[] = [];
  const isWin = os === 'windows';
  const dirArg = isWin
    ? `"${escapeWinDoubleQuoted(remoteStackDir)}"`
    : formatPosixDirArg(remoteStackDir);

  const wrapRemote = (rawCmd: string): string => {
    if (!parsedSsh) return rawCmd;
    const sshCmd = formatSshCommand(parsedSsh);
    const escaped =
      platform === 'win32'
        ? `"${escapeWinDoubleQuoted(rawCmd)}"`
        : escapePosixSingleQuoted(rawCmd);
    return `${sshCmd} ${escaped}`;
  };

  if (scenario === 'incremental') {
    const cmd = isWin
      ? `cd ${dirArg} && .\\redd.cmd add-app && .\\redd.cmd acl-reload`
      : `cd ${dirArg} && printf '%s\\n' '<role>:<password>' | make add-app && make acl-reload`;
    steps.push(
      loc(
        locale,
        `[增量生效] ${wrapRemote(cmd)} (替换为上方一次性卡片中新增的 role:password, 无需重启 Redis 容器)`,
        `[Apply New App] ${wrapRemote(cmd)} (substitute new role:password from the one-time card above; no Redis restart required)`,
      ),
    );
    return steps;
  }

  if (scenario === 'rotate') {
    const cmd = isWin
      ? `cd ${dirArg} && .\\redd.cmd apply-secrets && .\\redd.cmd acl-reload`
      : `cd ${dirArg} && make apply-secrets && make acl-reload`;
    steps.push(
      loc(
        locale,
        `[平滑轮换] ${wrapRemote(cmd)} (通过 stdin 传入上方白名单 KEY=VALUE 更新 .env.secrets 并重载 ACL; admin 密码保持不变)`,
        `[Apply Rotation] ${wrapRemote(cmd)} (pipe whitelisted KEY=VALUE lines above into apply-secrets, then reload ACL; admin password untouched)`,
      ),
    );
    return steps;
  }

  if (scenario === 'rotate-all') {
    const cmd = isWin
      ? `cd ${dirArg} && .\\redd.cmd apply-secrets && .\\redd.cmd restart`
      : `cd ${dirArg} && make apply-secrets && make restart`;
    steps.push(
      loc(
        locale,
        `[全量轮换警告] ${wrapRemote(cmd)} (严禁直接覆盖既有 .env.secrets; 因 admin 密码已变更, 请在维护窗口经 stdin 更新 .env.secrets 后重启容器以加载新凭据)`,
        `[Full Rotation Warning] ${wrapRemote(cmd)} (never overwrite live .env.secrets directly; because admin password changed, pipe updates via stdin and restart container during a maintenance window)`,
      ),
    );
    return steps;
  }

  if (scenario === 'update') {
    const cmd = isWin
      ? `cd ${dirArg} && .\\redd.cmd up${hasAclChanged ? ' && .\\redd.cmd acl-reload' : ''} && .\\redd.cmd status`
      : `cd ${dirArg} && make up${hasAclChanged ? ' && make acl-reload' : ''} && make status`;
    steps.push(
      loc(
        locale,
        `[应用更新] ${wrapRemote(cmd)} (远端 .env.secrets 保持不变)`,
        `[Apply Update] ${wrapRemote(cmd)} (existing server .env.secrets is preserved)`,
      ),
    );
    return steps;
  }

  // scenario === 'initial'
  if (isWin) {
    const rawCmd = parsedSsh
      ? `cd /d ${dirArg} && redd.cmd up && redd.cmd status`
      : `cd ${dirArg} && .\\redd.cmd up && .\\redd.cmd status`;
    steps.push(
      loc(
        locale,
        `[启动与验证] ${wrapRemote(rawCmd)} (自动兼容 Podman Desktop 与 Docker Desktop)`,
        `[Start & Verify] ${wrapRemote(rawCmd)} (supports both Podman Desktop and Docker Desktop)`,
      ),
    );
    steps.push(
      loc(
        locale,
        `[Windows 定时备份 (可选)] 在产物目录运行: .\\redd.cmd schedule-backup (注册每日 03:30 计划任务 ReddRedisBackup-${fingerprint}, 移除用 .\\redd.cmd unschedule-backup)`,
        `[Windows Scheduled Backup (optional)] In the bundle directory run: .\\redd.cmd schedule-backup (registers daily 03:30 task ReddRedisBackup-${fingerprint}; remove with .\\redd.cmd unschedule-backup)`,
      ),
    );
    return steps;
  }

  const rawCmd = `cd ${dirArg} && make up && make status`;
  steps.push(
    loc(
      locale,
      `[启动与验证] ${wrapRemote(rawCmd)} (可选: Linux 首次部署前执行 make tune-host 完成内核与 THP 调优)`,
      `[Start & Verify] ${wrapRemote(rawCmd)} (optional: run make tune-host on Linux before first deploy for sysctl & THP tuning)`,
    ),
  );
  if (os === 'macos') {
    const plistFile = `com.redd.redis-backup-${fingerprint}.plist`;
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

/** 渲染 macOS 节点每日定时备份 LaunchAgent `.plist` */
export const emitMacosPlist = (opts: {
  node: ResolvedPodmanNode;
  bundleDir: string;
  dirName: string;
  stackPrefix: string;
  manifestName: string;
  fingerprint: string;
  plistTmpl: string;
  warnings: string[];
  locale?: ReddLocale;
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
    `redis-backup-${fingerprint}.log`,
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
    'redis-backup.plist.tmpl',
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
    join(bundleDir, `com.redd.redis-backup-${fingerprint}.plist`),
    plistRendered,
  );
};

/** 按本次新生成凭据构造各业务角色的连接串映射 (供瞬态终端卡片消费) */
export const buildPodmanAppUris = (opts: {
  manifest: DeployManifest;
  plan: ReddCredentialPlan;
  resolvedNodes: readonly ResolvedPodmanNode[];
  stackPrefix: string;
  port: number;
  hostPort: number;
  sentinelPort: number;
  masterName: string;
  networkMode: NetworkMode;
}): Record<string, string[]> => {
  const {
    manifest,
    plan,
    resolvedNodes,
    stackPrefix,
    port,
    hostPort,
    sentinelPort,
    masterName,
    networkMode,
  } = opts;
  const out: Record<string, string[]> = {};
  if (manifest.mode === 'single') {
    const rawBindIp = resolvedNodes[0]!.bindIp;
    const singleHostIp = rawBindIp === '0.0.0.0' ? '127.0.0.1' : rawBindIp;
    const bridgeHost = manifest.multiNetAlias
      ? `${stackPrefix}-${plan.fingerprint}`
      : 'redis';
    for (const app of manifest.apps) {
      const pwd = plan.generatedAppPasswords[app.name];
      if (!pwd) continue;
      const uris: string[] = [];
      if (networkMode === 'bridge') {
        uris.push(`redis://${app.user}:${pwd}@${bridgeHost}:${port}/0`);
      }
      uris.push(`redis://${app.user}:${pwd}@${singleHostIp}:${hostPort}/0`);
      out[app.name] = uris;
    }
    return out;
  }

  const sentinelAddrs = resolvedNodes
    .map((n) => `${n.host}:${sentinelPort}`)
    .join(',');
  for (const app of manifest.apps) {
    const pwd = plan.generatedAppPasswords[app.name];
    if (!pwd) continue;
    out[app.name] = [
      `redis+sentinel://${app.user}:${pwd}@${sentinelAddrs}/${masterName}/0`,
    ];
  }
  return out;
};

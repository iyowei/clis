/**
 * Podman 节点配置与 Compose 片段构建器 (内部模块, 不进入公开 `.d.ts`)。
 * 负责无敏 `redis.conf` 持久化/碎片整理/复制段、容器启动期 ACL 动态拼接与 `/run/redd/probe.pass` 注入、
 * Compose 网络与 Sentinel 服务片段及节点模板变量组装。
 */
import type { ComputedSizing } from './formulas.ts';
import type { ReddLocale } from './locale.ts';
import type { ReddCredentialPlan } from './state-plan.ts';
import type { DeployManifest, NetworkMode, NodeInput } from './types.ts';

export interface ResolvedPodmanNode extends NodeInput {
  nodeName: string;
  host: string;
  bindIp: string;
  isolatedBackupDir: string;
  bundleDirName: string;
  remoteStackDir: string;
}

export interface NetworkFragments {
  redisNetworkSection: string;
  sentinelNetworkSection: string;
  topNetworksSection: string;
}

/** 根据 imageTag 形态计算 `REDIS_IMAGE_NAME` 与 `REDIS_IMAGE_TAG` 之间的连接符 */
export const resolveRedisImageSep = (imageTag: string): string => {
  if (imageTag.startsWith('@sha256:')) return '';
  if (imageTag.startsWith('sha256:')) return '@';
  return ':';
};

/** 推导节点角色名 (无嵌套三元) */
export const resolveNodeRole = (
  mode: DeployManifest['mode'],
  idx: number,
  forNextStep = false,
): string => {
  if (mode === 'single') return forNextStep ? 'single' : 'standalone';
  return idx === 0 ? 'primary' : 'replica';
};

/** 推导 `redis.conf` bind 指令 */
export const buildRedisBindLine = (
  networkMode: NetworkMode,
  bindIp: string,
): string => {
  if (networkMode === 'bridge' || bindIp === '0.0.0.0') {
    return 'bind 0.0.0.0 -::*';
  }
  if (bindIp === '127.0.0.1') return 'bind 127.0.0.1';
  return `bind 127.0.0.1 ${bindIp}`;
};

/** 按持久化模式渲染 `redis.conf` 持久化段 */
export const buildPersistenceSection = (sizing: ComputedSizing): string => {
  if (sizing.persistence === 'memory-only') {
    return ['save ""', 'appendonly no'].join('\n');
  }
  const rdbLines = ['save 900 1', 'save 300 10', 'save 60 10000'];
  const aofLines = [
    'appendonly yes',
    'appendfilename "appendonly.aof"',
    'appenddirname "appendonlydir"',
    'appendfsync everysec',
    'no-appendfsync-on-rewrite no',
    'auto-aof-rewrite-percentage 100',
    `auto-aof-rewrite-min-size ${sizing.autoAofRewriteMinSizeMb}mb`,
    'aof-load-truncated yes',
    'aof-use-rdb-preamble yes',
    'aof-timestamp-enabled no',
    'aof-rewrite-incremental-fsync yes',
  ];
  if (sizing.persistence === 'rdb') {
    return [...rdbLines, 'appendonly no'].join('\n');
  }
  if (sizing.persistence === 'aof') {
    return ['save ""', ...aofLines].join('\n');
  }
  return [...rdbLines, ...aofLines].join('\n');
};

/** 按核心/内存推导结果渲染 `activedefrag` 段 */
export const buildActiveDefragSection = (sizing: ComputedSizing): string => {
  if (!sizing.activedefrag) return 'activedefrag no';
  return [
    'activedefrag yes',
    'active-defrag-ignore-bytes 100mb',
    'active-defrag-threshold-lower 15',
    'active-defrag-threshold-upper 90',
    'active-defrag-cycle-min 1',
    'active-defrag-cycle-max 25',
  ].join('\n');
};

/** 渲染零明文主从复制区块 (Podman sentinel 模式通过 `include /run/redd/repl-auth.conf` 读取运行时口令) */
export const buildReplicationSection = (opts: {
  mode: DeployManifest['mode'];
  isPrimary: boolean;
  primaryHost: string;
  port: number;
  announceIp: string;
  replUser: string;
}): string => {
  if (opts.mode !== 'sentinel') {
    return '# Standalone mode (replication disabled)';
  }
  const lines = [
    `masteruser ${opts.replUser}`,
    'include /run/redd/repl-auth.conf',
    `replica-announce-ip ${opts.announceIp}`,
    `replica-announce-port ${opts.port}`,
    'min-replicas-to-write 1',
    'min-replicas-max-lag 10',
  ];
  if (!opts.isPrimary) {
    lines.unshift(`replicaof ${opts.primaryHost} ${opts.port}`);
  }
  return lines.join('\n');
};

/** 生成 `podman-compose.yml` 网络片段 */
export const buildNetworkFragments = (opts: {
  manifest: DeployManifest;
  networkMode: NetworkMode;
  node: ResolvedPodmanNode;
  stackPrefix: string;
  fingerprint: string;
  port: number;
  hostPort: number;
  sentinelPort: number;
}): NetworkFragments => {
  const {
    manifest,
    networkMode,
    node,
    stackPrefix,
    fingerprint,
    port,
    hostPort,
    sentinelPort,
  } = opts;
  const useMultiNetAlias =
    manifest.mode === 'single' &&
    networkMode === 'bridge' &&
    Boolean(manifest.multiNetAlias);
  const aliasLines = useMultiNetAlias
    ? [`          - ${stackPrefix}-${fingerprint}`]
    : ['          - redis', `          - ${stackPrefix}-${fingerprint}`];

  if (networkMode === 'host') {
    return {
      redisNetworkSection: '    network_mode: host',
      sentinelNetworkSection: '    network_mode: host',
      topNetworksSection: '',
    };
  }
  return {
    redisNetworkSection: [
      '    ports:',
      `      - "\${REDIS_BIND_IP:-${node.bindIp}}:\${REDIS_HOST_PORT:-${hostPort}}:\${REDIS_PORT:-${port}}"`,
      '    networks:',
      '      redis-net:',
      '        aliases:',
      ...aliasLines,
    ].join('\n'),
    sentinelNetworkSection: [
      '    ports:',
      `      - "\${REDIS_BIND_IP:-${node.bindIp}}:\${REDIS_SENTINEL_PORT:-${sentinelPort}}:\${REDIS_SENTINEL_PORT:-${sentinelPort}}"`,
      '    networks:',
      '      - redis-net',
    ].join('\n'),
    topNetworksSection: [
      '',
      'networks:',
      '  redis-net:',
      `    name: ${stackPrefix}-\${FINGERPRINT}-net`,
      '    driver: bridge',
    ].join('\n'),
  };
};

const CONTAINER_ACL_AWK =
  'BEGIN { map["__REDD_SECRET_ADMIN__"]=ENVIRON["REDIS_ADMIN_PASSWORD"]; map["__REDD_SECRET_PROBE__"]=ENVIRON["REDIS_PROBE_PASSWORD"]; map["__REDD_SECRET_BACKUP__"]=ENVIRON["REDIS_BACKUP_PASSWORD"]; map["__REDD_SECRET_REPL__"]=ENVIRON["REDIS_REPL_PASSWORD"]; map["__REDD_SECRET_SENTINEL__"]=ENVIRON["REDIS_SENTINEL_PASSWORD"]; n=split(ENVIRON["REDIS_APP_PASSWORDS"], pairs, ","); for (i=1; i<=n; i++) { if (pairs[i]=="") continue; idx=index(pairs[i], ":"); if (idx<=1) { print "ERROR: invalid REDIS_APP_PASSWORDS" > "/dev/stderr"; exit 1 } map["__REDD_SECRET_APP_" substr(pairs[i], 1, idx-1) "__"]=substr(pairs[i], idx+1) } } { line=$$0; for (tok in map) { pos=index(line, tok); if (pos>0) { if (map[tok]=="") { print "ERROR: missing secret for " tok > "/dev/stderr"; exit 1 } line=substr(line, 1, pos-1) map[tok] substr(line, pos+length(tok)) } } if (index(line, "__REDD_SECRET_")>0) { print "ERROR: unresolved ACL placeholder" > "/dev/stderr"; exit 1 } print line }';

/** 渲染 Podman redis 容器启动引导与配置挂载片段 (容器启动时从 .env.secrets 环境变量动态拼接 /run/redd/users.acl 与 /run/redd/probe.pass) */
const buildRedisBootstrapFragments = (
  isSentinel: boolean,
  mountSuffix: string,
): { commandSection: string; confVolume: string } => {
  const dropPriv = (confPath: string): string =>
    `if command -v gosu >/dev/null 2>&1; then exec gosu redis redis-server ${confPath}; elif command -v su-exec >/dev/null 2>&1; then exec su-exec redis redis-server ${confPath}; else exec redis-server ${confPath}; fi`;
  const lines = [
    '        umask 077',
    '        mkdir -p /run/redd',
    `        awk '${CONTAINER_ACL_AWK}' /usr/local/etc/redis/users.acl.tmpl > /run/redd/users.acl`,
    `        printf '%s' "$$REDIS_PROBE_PASSWORD" > /run/redd/probe.pass`,
  ];
  if (isSentinel) {
    lines.push(
      '        if [ ! -f /data/redis.conf ]; then cp /usr/local/etc/redis/redis.conf.init /data/redis.conf; fi',
      `        printf 'masterauth "%s"\\n' "$$REDIS_REPL_PASSWORD" > /run/redd/repl-auth.conf`,
      '        chown -R 999:999 /run/redd /data',
      '        chmod 0700 /run/redd',
      '        chmod 0600 /run/redd/users.acl /run/redd/probe.pass /run/redd/repl-auth.conf /data/redis.conf',
      `        ${dropPriv('/data/redis.conf')}`,
    );
    return {
      commandSection: [
        '    command:',
        '      - sh',
        '      - -ec',
        '      - |',
        ...lines,
      ].join('\n'),
      confVolume: `./redis.conf:/usr/local/etc/redis/redis.conf.init:ro${mountSuffix}`,
    };
  }
  lines.push(
    '        cp /usr/local/etc/redis/redis.conf /run/redd/redis.conf',
    '        chown -R 999:999 /run/redd /data',
    '        chmod 0700 /run/redd',
    '        chmod 0600 /run/redd/redis.conf /run/redd/users.acl /run/redd/probe.pass',
    `        ${dropPriv('/run/redd/redis.conf')}`,
  );
  return {
    commandSection: [
      '    command:',
      '      - sh',
      '      - -ec',
      '      - |',
      ...lines,
    ].join('\n'),
    confVolume: `./redis.conf:/usr/local/etc/redis/redis.conf:ro${mountSuffix}`,
  };
};

/** 渲染 `sentinel` 模式附带到 `podman-compose.yml` 的 Sentinel 服务与卷声明 (凭据由 env_file ./.env.secrets 注入) */
export const buildSentinelComposeFragments = (opts: {
  enabled: boolean;
  stackPrefix: string;
  imageSep: string;
  mountSuffix: string;
  logMaxSize: string;
  sentinelNetworkSection: string;
}): { serviceSection: string; volumeSection: string } => {
  if (!opts.enabled) return { serviceSection: '', volumeSection: '' };
  const serviceSection = [
    '',
    '  sentinel:',
    `    image: \${REDIS_IMAGE_NAME}${opts.imageSep}\${REDIS_IMAGE_TAG}`,
    `    container_name: ${opts.stackPrefix}-\${FINGERPRINT}-sentinel`,
    '    restart: unless-stopped',
    '    stop_grace_period: 15s',
    '    env_file:',
    '      - ./.env.secrets',
    '    environment:',
    '      TZ: "${TZ:-Asia/Shanghai}"',
    '      REDIS_SENTINEL_PORT: "${REDIS_SENTINEL_PORT}"',
    '      SENTINEL_MASTER_NAME: "${SENTINEL_MASTER_NAME}"',
    '    command:',
    '      - sh',
    '      - -ec',
    '      - |',
    '        umask 077',
    '        if [ ! -f /data/sentinel.conf ]; then',
    '          if [ -z "$$REDIS_SENTINEL_PASSWORD" ]; then echo "ERROR: Missing REDIS_SENTINEL_PASSWORD" >&2; exit 1; fi',
    '          cp /usr/local/etc/redis/sentinel.conf.init /data/sentinel.conf.tmp',
    '          printf \'\\nrequirepass %s\\nsentinel auth-pass %s %s\\n\' "$$REDIS_SENTINEL_PASSWORD" "$$SENTINEL_MASTER_NAME" "$$REDIS_SENTINEL_PASSWORD" >> /data/sentinel.conf.tmp',
    '          mv /data/sentinel.conf.tmp /data/sentinel.conf',
    '        fi',
    '        chown -R 999:999 /data && chmod 0600 /data/sentinel.conf',
    '        if command -v gosu >/dev/null 2>&1; then exec gosu redis redis-sentinel /data/sentinel.conf; elif command -v su-exec >/dev/null 2>&1; then exec su-exec redis redis-sentinel /data/sentinel.conf; else exec redis-sentinel /data/sentinel.conf; fi',
    '    volumes:',
    `      - ./sentinel.conf.init:/usr/local/etc/redis/sentinel.conf.init:ro${opts.mountSuffix}`,
    `      - sentinel-state:/data${opts.mountSuffix ? ':Z' : ''}`,
    opts.sentinelNetworkSection,
    '    deploy:',
    '      resources:',
    '        limits:',
    '          cpus: "0.5"',
    '          memory: 256m',
    '        reservations:',
    '          memory: 64m',
    '    healthcheck:',
    '      test: ["CMD-SHELL", "REDISCLI_AUTH=\\"$$REDIS_SENTINEL_PASSWORD\\" redis-cli -p \\"$$REDIS_SENTINEL_PORT\\" ping | grep -q PONG"]',
    '      interval: 15s',
    '      timeout: 3s',
    '      retries: 3',
    '      start_period: 10s',
    '    logging:',
    '      driver: json-file',
    '      options:',
    `        max-size: "${opts.logMaxSize}"`,
  ].join('\n');

  const volumeSection = [
    '  sentinel-state:',
    `    name: ${opts.stackPrefix}-\${FINGERPRINT}-sentinel`,
    '    driver: local',
  ].join('\n');

  return { serviceSection, volumeSection };
};

export interface BuildPodmanNodeVarsInput {
  deployId: string;
  manifest: DeployManifest;
  sizing: ComputedSizing;
  plan: ReddCredentialPlan;
  locale?: ReddLocale;
  node: ResolvedPodmanNode;
  primaryNode: ResolvedPodmanNode;
  idx: number;
  stackPrefix: string;
  port: number;
  hostPort: number;
  sentinelPort: number;
  masterName: string;
  networkMode: NetworkMode;
}

/** 组装单节点无敏 Podman 模板渲染变量 (不含任何密码字段) */
export const buildPodmanNodeVars = (
  input: BuildPodmanNodeVarsInput,
): Record<string, string | number> => {
  const {
    deployId,
    manifest,
    sizing,
    plan,
    locale,
    node,
    primaryNode,
    idx,
    stackPrefix,
    port,
    hostPort,
    sentinelPort,
    masterName,
    networkMode,
  } = input;
  const imageTag = manifest.imageTag ?? '8.12.1';
  const imageSep = resolveRedisImageSep(imageTag);
  const mountSuffix = node.os === 'linux' ? ',Z' : '';
  const dataMountSuffix = node.os === 'linux' ? ':Z' : '';
  const net = buildNetworkFragments({
    manifest,
    networkMode,
    node,
    stackPrefix,
    fingerprint: plan.fingerprint,
    port,
    hostPort,
    sentinelPort,
  });
  const isSentinel = manifest.mode === 'sentinel';
  const redisBoot = buildRedisBootstrapFragments(isSentinel, mountSuffix);
  const sentinelCompose = buildSentinelComposeFragments({
    enabled: isSentinel,
    stackPrefix,
    imageSep,
    mountSuffix,
    logMaxSize: sizing.logMaxSize,
    sentinelNetworkSection: net.sentinelNetworkSection,
  });
  const checkEnvExtra = isSentinel
    ? '\n\t@test -f sentinel.conf.init || { echo "Missing sentinel.conf.init" >&2; exit 1; }'
    : '';

  return {
    DEPLOY_ID: deployId,
    NODE_NAME: node.nodeName,
    NODE_ROLE: resolveNodeRole(manifest.mode, idx),
    HARDWARE_SUMMARY: sizing.hardwareSummary,
    FORMULA_SUMMARY: sizing.formulaSummary,
    STACK_PREFIX: stackPrefix,
    FINGERPRINT: plan.fingerprint,
    REDD_LOCALE: locale === 'en' ? 'en' : 'zh',
    TZ: manifest.tz ?? 'Asia/Shanghai',
    REDIS_IMAGE_NAME: manifest.imageName ?? 'redis',
    REDIS_IMAGE_TAG: imageTag,
    REDIS_IMAGE_SEP: imageSep,
    REDIS_BIND_IP: node.bindIp,
    REDIS_BIND_LINE: buildRedisBindLine(networkMode, node.bindIp),
    REDIS_PORT: port,
    REDIS_HOST_PORT: hostPort,
    REDIS_SENTINEL_PORT: sentinelPort,
    SENTINEL_MASTER_NAME: masterName,
    PRIMARY_HOST: primaryNode.host,
    ANNOUNCE_IP: node.host,
    PERSISTENCE_MODE: sizing.persistence,
    PERSISTENCE_SECTION: buildPersistenceSection(sizing),
    REPLICATION_SECTION: buildReplicationSection({
      mode: manifest.mode,
      isPrimary: idx === 0,
      primaryHost: primaryNode.host,
      port,
      announceIp: node.host,
      replUser: plan.replUsername,
    }),
    ACTIVEDEFRAG_SECTION: buildActiveDefragSection(sizing),
    MAXMEMORY_BYTES: sizing.maxmemoryBytes,
    MAXMEMORY_MB: sizing.maxmemoryMb,
    MAXMEMORY_POLICY: sizing.maxmemoryPolicy,
    DATABASES: manifest.databases ?? 16,
    IO_THREADS: sizing.ioThreads,
    IO_THREADS_DO_READS: sizing.ioThreadsDoReads ? 'yes' : 'no',
    LAZYFREE_YN: sizing.lazyfree ? 'yes' : 'no',
    JEMALLOC_BG_YN: sizing.jemallocBgThread ? 'yes' : 'no',
    MAXCLIENTS: sizing.maxclients,
    TCP_BACKLOG: sizing.tcpBacklog,
    REPL_BACKLOG_SIZE_MB: sizing.replBacklogSizeMb,
    REPL_BUF_HARD_MB: sizing.clientOutputBufferReplicaHardMb,
    REPL_BUF_SOFT_MB: sizing.clientOutputBufferReplicaSoftMb,
    SLOWLOG_US: sizing.slowlogLogSlowerThanUs,
    HZ: sizing.hz,
    CPU_LIMIT: sizing.cpuLimit,
    MEMORY_LIMIT: sizing.memoryLimitPodman,
    MEMORY_RESERVATION: sizing.memoryReservationPodman,
    STOP_GRACE_PERIOD: sizing.stopGracePeriodSec,
    NOFILE_ULIMIT: sizing.nofileUlimit,
    LOG_MAX_SIZE: sizing.logMaxSize,
    MOUNT_SUFFIX: mountSuffix,
    DATA_MOUNT_SUFFIX: dataMountSuffix,
    REDIS_COMMAND_SECTION: redisBoot.commandSection,
    REDIS_CONF_VOLUME: redisBoot.confVolume,
    CHECK_ENV_EXTRA: checkEnvExtra,
    REQUIRED_SECRET_KEYS: isSentinel
      ? 'REDIS_ADMIN_PASSWORD REDIS_PROBE_PASSWORD REDIS_BACKUP_PASSWORD REDIS_REPL_PASSWORD REDIS_SENTINEL_PASSWORD'
      : 'REDIS_ADMIN_PASSWORD REDIS_PROBE_PASSWORD REDIS_BACKUP_PASSWORD',
    SENSITIVE_FILES: '.env.secrets',
    IS_SENTINEL: isSentinel ? '1' : '0',
    REDIS_NETWORK_SECTION: net.redisNetworkSection,
    TOP_NETWORKS_SECTION: net.topNetworksSection,
    SENTINEL_SERVICE_SECTION: sentinelCompose.serviceSection,
    SENTINEL_VOLUME_SECTION: sentinelCompose.volumeSection,
    VM_SOMAXCONN: sizing.kernel.vmSomaxconn,
    VM_TCP_MAX_SYN_BACKLOG: sizing.kernel.vmTcpMaxSynBacklog,
    VM_FILE_MAX: sizing.kernel.vmFileMax,
    VM_NF_CONNTRACK_MAX: sizing.kernel.vmNfConntrackMax,
    VM_OVERCOMMIT_MEMORY: sizing.kernel.vmOvercommitMemory,
    VM_SWAPPINESS: sizing.kernel.vmSwappiness,
    PVE_SOMAXCONN: sizing.kernel.pveSomaxconn,
    PVE_FILE_MAX: sizing.kernel.pveFileMax,
    PVE_NF_CONNTRACK_MAX: sizing.kernel.pveNfConntrackMax,
    REDIS_ADMIN_USER: plan.adminUsername,
    REDIS_PROBE_USER: plan.probeUsername,
    REDIS_BACKUP_USER: plan.backupUsername,
    REDIS_REPL_USER: plan.replUsername,
    REDIS_SENTINEL_USER: plan.sentinelUsername,
    BACKUP_DIR: node.isolatedBackupDir,
    BACKUP_MIN_FREE_MB: manifest.backupMinFreeMb ?? sizing.backupMinFreeMb,
    BACKUP_MAX_TOTAL_MB: manifest.backupMaxTotalMb ?? sizing.backupMaxTotalMb,
    KEEP_DAILY: manifest.keepDaily ?? 7,
    KEEP_WEEKLY: manifest.keepWeekly ?? 4,
    PODMAN_BIN: node.podmanBin ?? 'podman',
  };
};

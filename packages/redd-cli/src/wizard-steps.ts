/**
 * 交互式向导分步收集与校验器 (硬件、持久化、ACL 应用账号、Podman 节点、K8s 目标)。
 */
import {
  dedupeStackNameSegment,
  formatDefaultBackupDir,
} from '@iyowei/db-state';
import {
  type AppInput,
  DNS_LABEL_RE,
  DNS_SUBDOMAIN_RE,
  type DeployManifest,
  type DeployMode,
  HARDWARE_BOUNDS,
  type HardwareSpec,
  type NodeInput,
  type NodeOs,
  type PersistenceMode,
  type WorkloadType,
  parseSshInput,
  validateAppInput,
  validateNodeBindIp,
  validateSafeAbsPath,
} from '@iyowei/redd';

import { getReddLocale, rt } from './i18n.ts';
import { askText, printSubGroup, selectOption } from './ui/index.ts';

/** 校验逗号分隔 `name:user[:prefix]` 业务 ACL 列表 */
export const validateAppsInput = (raw: string): string | null => {
  const locale = getReddLocale();
  const entries = raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  if (entries.length === 0) {
    return rt(
      '至少需要配置 1 个业务 ACL 账号 (如 app:appuser 或 app:appuser:app:)',
      'Provide at least 1 app ACL account (e.g. app:appuser or app:appuser:app:)',
    );
  }
  const seenNames = new Set<string>();
  const seenUsers = new Set<string>();
  for (const entry of entries) {
    const firstColon = entry.indexOf(':');
    if (firstColon <= 0) {
      return rt(
        `格式应为「角色名:ACL用户名」或「角色名:ACL用户名:键前缀」(当前: ${entry})`,
        `Expected 'role:user' or 'role:user:keyPrefix' (got: ${entry})`,
      );
    }
    const name = entry.slice(0, firstColon);
    const rest = entry.slice(firstColon + 1);
    const secondColon = rest.indexOf(':');
    const user = secondColon === -1 ? rest : rest.slice(0, secondColon);
    const keyPrefix =
      secondColon === -1 ? undefined : rest.slice(secondColon + 1) || undefined;
    const candidate: Partial<AppInput> = {
      name,
      user,
      ...(keyPrefix !== undefined ? { keyPrefix } : {}),
    };
    const err = validateAppInput(candidate, locale);
    if (err) return err;
    if (seenNames.has(name)) {
      return rt(`存在重复角色名: ${name}`, `Duplicate role name: ${name}`);
    }
    if (seenUsers.has(user)) {
      return rt(`存在重复 ACL 用户名: ${user}`, `Duplicate ACL user: ${user}`);
    }
    seenNames.add(name);
    seenUsers.add(user);
  }
  return null;
};

export const parseAppsInput = (raw: string): AppInput[] =>
  raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
    .map((entry) => {
      const firstColon = entry.indexOf(':');
      const name = entry.slice(0, firstColon);
      const rest = entry.slice(firstColon + 1);
      const secondColon = rest.indexOf(':');
      if (secondColon === -1) return { name, user: rest };
      const user = rest.slice(0, secondColon);
      const keyPrefix = rest.slice(secondColon + 1) || undefined;
      return {
        name,
        user,
        ...(keyPrefix !== undefined ? { keyPrefix } : {}),
      };
    });

export const collectHardware = async (): Promise<HardwareSpec> => {
  const preset = await selectOption<'1c2g' | '2c4g' | '4c8g' | 'custom'>({
    label: rt(
      '目标服务器或 Pod 的硬件规格?',
      'Target server or Pod hardware tier?',
    ),
    summaryLabel: rt('硬件规格', 'Hardware Tier'),
    options: [
      {
        label: rt('1 核 2G 内存 / 20G 盘 (轻量缓存)', '1C / 2G RAM / 20G Disk'),
        badge: rt('起步推荐', 'Starter'),
        hint: rt(
          '单核 0.9C 限额, 禁用多线程与主线程碎片整理毛刺, 适合轻量业务缓存',
          'Single-core 0.9C limit, disables I/O threads & main-thread defrag jitter',
        ),
        value: '1c2g',
      },
      {
        label: rt('2 核 4G 内存 / 40G 盘 (通用生产)', '2C / 4G RAM / 40G Disk'),
        hint: rt(
          '开启 lazyfree / jemalloc 后台线程与主动碎片整理, 兼顾缓存与持久化',
          'Enables lazyfree, jemalloc background thread, and active defrag',
        ),
        value: '2c4g',
      },
      {
        label: rt('4 核 8G 内存 / 100G 盘 (高并发)', '4C / 8G RAM / 100G Disk'),
        hint: rt(
          '自动启用 3 线程 I/O (预留 1 核给 OS/持久化), 支持 8000+ 并发连接',
          'Enables 3 I/O threads (reserves 1 core for OS/fork) with 8000+ connections',
        ),
        value: '4c8g',
      },
      {
        label: rt('自定义硬件配置', 'Custom Specs'),
        hint: rt(
          '手动输入 CPU 核数、内存 GB 与磁盘 GB',
          'Enter exact CPU cores, RAM GB, and Disk GB',
        ),
        value: 'custom',
      },
    ],
  });

  let cpuCores = 1;
  let memoryGb = 2;
  let diskGb = 20;

  if (preset === '2c4g') {
    cpuCores = 2;
    memoryGb = 4;
    diskGb = 40;
  } else if (preset === '4c8g') {
    cpuCores = 4;
    memoryGb = 8;
    diskGb = 100;
  } else if (preset === 'custom') {
    const { cpuCores: cpuB, memoryGb: memB, diskGb: diskB } = HARDWARE_BOUNDS;
    cpuCores = Number(
      await askText({
        label: rt('CPU 核数?', 'CPU cores?'),
        summaryLabel: rt('CPU 核数', 'CPU Cores'),
        defaultVal: '2',
        validate: (v) =>
          Number.isFinite(Number(v)) &&
          Number(v) >= cpuB.min &&
          Number(v) <= cpuB.max
            ? null
            : rt(
                `请输入 ${cpuB.min}-${cpuB.max} 之间的数字`,
                `Enter a number between ${cpuB.min} and ${cpuB.max}`,
              ),
      }),
    );
    memoryGb = Number(
      await askText({
        label: rt('内存大小 (GB)?', 'Memory (GB)?'),
        summaryLabel: rt('内存容量', 'Memory (GB)'),
        defaultVal: '4',
        validate: (v) =>
          Number.isFinite(Number(v)) &&
          Number(v) >= memB.min &&
          Number(v) <= memB.max
            ? null
            : rt(
                `请输入 ${memB.min}-${memB.max} 之间的数字`,
                `Enter a number between ${memB.min} and ${memB.max}`,
              ),
      }),
    );
    diskGb = Number(
      await askText({
        label: rt('磁盘空间 (GB)?', 'Disk space (GB)?'),
        summaryLabel: rt('磁盘空间', 'Disk (GB)'),
        defaultVal: '40',
        validate: (v) =>
          Number.isFinite(Number(v)) &&
          Number(v) >= diskB.min &&
          Number(v) <= diskB.max
            ? null
            : rt(
                `请输入 ${diskB.min}-${diskB.max} 之间的数字`,
                `Enter a number between ${diskB.min} and ${diskB.max}`,
              ),
      }),
    );
  }

  const workload = await selectOption<WorkloadType>({
    label: rt('主要业务负载特征?', 'Primary workload profile?'),
    summaryLabel: rt('负载特征', 'Workload'),
    options: [
      {
        label: rt('纯缓存 (cache)', 'Cache (cache)'),
        badge: rt('推荐', 'Recommended'),
        hint: rt(
          '高频热点缓存, 默认按 allkeys-lru 自动淘汰冷键',
          'High-throughput cache with allkeys-lru eviction',
        ),
        value: 'cache',
      },
      {
        label: rt('均衡读写 (balanced)', 'Balanced (balanced)'),
        hint: rt(
          '状态/会话/队列混合场景, 持久化模式预留 30% COW 内存',
          'Mixed state/session/queue workloads with 30% COW RAM headroom',
        ),
        value: 'balanced',
      },
      {
        label: rt('高频写入 (write-heavy)', 'Write-Heavy (write-heavy)'),
        hint: rt(
          '持久化模式下预留 40% COW 内存并收紧慢查询阈值至 5ms',
          'Reserves 40% COW RAM under persistence and tightens slowlog to 5ms',
        ),
        value: 'write-heavy',
      },
      {
        label: rt('读多写少 (read-heavy)', 'Read-Heavy (read-heavy)'),
        hint: rt('高读吞吐场景', 'Read-dominated query traffic'),
        value: 'read-heavy',
      },
    ],
  });

  return { cpuCores, memoryGb, diskGb, workload };
};

export const collectPersistence = async (): Promise<PersistenceMode> =>
  await selectOption<PersistenceMode>({
    label: rt('选择数据持久化模式', 'Select persistence mode'),
    summaryLabel: rt('持久化模式', 'Persistence'),
    options: [
      {
        label: rt('纯内存缓存 (memory-only)', 'Memory Only (memory-only)'),
        badge: rt('低延迟', 'Low Latency'),
        hint: rt(
          '禁用自动 RDB 与 AOF (无 fork 抖动, 内存利用率 75%-80%)',
          'Disables automatic RDB/AOF (zero fork jitter, 75%-80% RAM utilization)',
        ),
        value: 'memory-only',
      },
      {
        label: rt('AOF 日志持久化 (aof)', 'AOF Log (aof)'),
        hint: rt(
          'everysec 落盘 + RDB 混合前导, 最多丢失 1 秒写入, 预留 30%-40% COW 内存',
          'everysec fsync with RDB preamble (<= 1s loss window, 30%-40% COW headroom)',
        ),
        value: 'aof',
      },
      {
        label: rt('RDB 定时快照 (rdb)', 'RDB Snapshots (rdb)'),
        hint: rt(
          '周期性后台快照, 恢复快且磁盘写入压力小',
          'Periodic background snapshots with fast recovery',
        ),
        value: 'rdb',
      },
      {
        label: rt('RDB + AOF 混合双保险 (hybrid)', 'Hybrid RDB + AOF (hybrid)'),
        hint: rt(
          '同时开启 RDB 快照与 AOF everysec, 适合高价值业务状态',
          'Runs both RDB snapshots and AOF everysec for durable business state',
        ),
        value: 'hybrid',
      },
    ],
  });

export const collectPodmanNodes = async (
  mode: DeployMode,
  instanceName: string,
): Promise<NodeInput[]> => {
  const locale = getReddLocale();
  const count = mode === 'single' ? 1 : 3;
  const nodes: NodeInput[] = [];
  for (let i = 0; i < count; i += 1) {
    const labelPrefix =
      count === 1
        ? ''
        : rt(
            `节点 ${i + 1} (${i === 0 ? '初始主节点' : '从节点'}) · `,
            `Node ${i + 1} (${i === 0 ? 'Primary' : 'Replica'}) · `,
          );
    if (count > 1) {
      printSubGroup(
        rt(
          `节点 ${i + 1} / 3 (${i === 0 ? 'Primary + Sentinel' : 'Replica + Sentinel'})`,
          `Node ${i + 1} / 3 (${i === 0 ? 'Primary + Sentinel' : 'Replica + Sentinel'})`,
        ),
        i > 0,
      );
    }
    const os = await selectOption<NodeOs>({
      label: rt(`${labelPrefix}节点操作系统?`, `${labelPrefix}Node OS?`),
      summaryLabel: rt(`${labelPrefix}操作系统`, `${labelPrefix}OS`),
      options: [
        {
          label: rt('Linux 服务器', 'Linux Server'),
          badge: rt('生产推荐', 'Recommended'),
          value: 'linux',
        },
        { label: 'macOS', value: 'macos' },
        {
          label: rt('Windows (本地 / 桌面)', 'Windows (Local / Desktop)'),
          hint: rt(
            'Podman Desktop / Docker Desktop, 产出原生 redd.cmd / redd.ps1 运维脚本',
            'Podman Desktop / Docker Desktop; emits native redd.cmd / redd.ps1 scripts',
          ),
          value: 'windows',
        },
      ],
    });
    const defaultBind = mode === 'single' ? '127.0.0.1' : `10.0.0.${i + 11}`;
    const bindIp = await askText({
      label: rt(`${labelPrefix}绑定 IPv4 地址?`, `${labelPrefix}Bind IPv4?`),
      summaryLabel: rt(`${labelPrefix}绑定 IP`, `${labelPrefix}Bind IP`),
      hint:
        mode === 'single'
          ? rt(
              '默认 127.0.0.1 仅允许本机/SSH 隧道访问 (最安全)',
              'Default 127.0.0.1 restricts to loopback/SSH tunnel (safest)',
            )
          : rt(
              '三节点哨兵须填各节点真实内网/WireGuard IP (禁 127.0.0.1 / 0.0.0.0)',
              'Sentinel HA requires real private LAN/WireGuard IP (no 127.0.0.1 / 0.0.0.0)',
            ),
      defaultVal: defaultBind,
      validate: (v) => {
        const ipErr = validateNodeBindIp(v, mode, locale);
        if (ipErr) return ipErr;
        if (nodes.some((n) => n.bindIp === v)) {
          return rt(
            `绑定 IP ${v} 与前面节点重复, 请为每个哨兵节点填写唯一内网 IP`,
            `Bind IP ${v} duplicates an earlier node; enter a unique private IP per Sentinel node`,
          );
        }
        return null;
      },
    });
    const sshRaw = await askText({
      label: rt(
        `${labelPrefix}SSH 连接目标 (可选, 本机部署直接回车跳过)?`,
        `${labelPrefix}SSH target (optional, Enter to skip for local deploy)?`,
      ),
      summaryLabel: rt(`${labelPrefix}SSH 目标`, `${labelPrefix}SSH Target`),
      hint: rt(
        '支持 user@host、~/.ssh/config 别名 (如 woz) 或 ssh 命令; 将据此自动推导目标备份目录用户名',
        'Accepts user@host, ~/.ssh/config alias, or ssh command; used to infer the default backup user',
      ),
      placeholder: 'ops@10.0.0.11',
      validate: (v) => {
        if (v.trim() === '') return null;
        try {
          parseSshInput(v, 'sshTarget', locale);
          return null;
        } catch (err) {
          return err instanceof Error ? err.message : String(err);
        }
      },
    });
    const sshTrimmed = sshRaw.trim();
    const backupSlug = dedupeStackNameSegment('redis', instanceName);
    const defaultBackup = formatDefaultBackupDir({
      tool: 'redd',
      targetOs: os,
      instanceName,
      ...(sshTrimmed !== '' ? { sshTarget: sshTrimmed } : {}),
    });
    const backupDir = await askText({
      label: rt(
        `${labelPrefix}服务器备份绝对目录?`,
        `${labelPrefix}Absolute backup directory?`,
      ),
      summaryLabel: rt(`${labelPrefix}备份目录`, `${labelPrefix}Backup Dir`),
      hint: rt(
        `已按目标主机用户推导默认值; 按 Tab 可直接修改, 生成时自动附带 /${backupSlug}-<指纹>`,
        `Inferred from target SSH/local user; press Tab to edit; appends /${backupSlug}-<fp> automatically`,
      ),
      defaultVal: defaultBackup,
      validate: (v) => validateSafeAbsPath(v, os, locale),
    });
    nodes.push({
      ...(count > 1 ? { name: `node${i + 1}`, host: bindIp } : {}),
      os,
      bindIp,
      backupDir,
      ...(sshTrimmed !== '' ? { sshTarget: sshTrimmed } : {}),
    });
  }
  return nodes;
};

export const collectK8sConfig = async (
  mode: DeployMode,
  persistence: PersistenceMode,
): Promise<NonNullable<DeployManifest['k8s']>> => {
  const namespace = await askText({
    label: rt('Kubernetes 命名空间?', 'Kubernetes namespace?'),
    summaryLabel: rt('命名空间', 'Namespace'),
    defaultVal: 'data',
    validate: (v) =>
      DNS_LABEL_RE.test(v) && v.length <= 63
        ? null
        : rt(
            '须为合规 DNS-1123 标签 (<= 63 字符)',
            'Must be a valid DNS-1123 label (<= 63 chars)',
          ),
  });
  let storageClass = '';
  if (persistence !== 'memory-only') {
    storageClass = await askText({
      label: rt(
        'StorageClass 名称 (留空使用集群默认)?',
        'StorageClass name (leave blank for cluster default)?',
      ),
      summaryLabel: rt('存储类', 'StorageClass'),
      placeholder: 'standard',
      validate: (v) =>
        v === '' || (DNS_SUBDOMAIN_RE.test(v) && v.length <= 253)
          ? null
          : rt(
              '须为合规 Kubernetes 资源名或留空',
              'Must be a valid Kubernetes resource name or blank',
            ),
    });
  }
  return {
    namespace,
    ...(storageClass ? { storageClass } : {}),
    podAntiAffinity: mode === 'k8s-sentinel' ? 'hard' : 'soft',
  };
};

/**
 * Redis 8 硬件资源公式、四层内核参数联动与安全端口推导引擎:
 * 供 `generate.ts` 与 `redd-cli/wizard.ts` 调用。
 * 核心职责: 依 `HardwareSpec`、`PersistenceMode` 与可选 `MaxmemoryPolicy` 确定性推导
 * maxmemory (精确字节数 + COW 预留)、io-threads (4C+ 留核法则)、activedefrag/lazyfree、
 * maxclients/tcp-backlog/nofile、VM/PVE sysctl、复制缓冲与备份配额 (越界抛 `SizingError`)。
 */
import { randomInt } from 'node:crypto';

import {
  SAFE_PORT_CANDIDATES,
  VALID_MAXMEMORY_POLICIES,
  VALID_PERSISTENCE,
  VALID_WORKLOADS,
  buildSizingPresentation,
  formatConnectionCapWarning,
  formatInvalidMaxmemoryPolicyError,
  formatLowMemoryWarning,
} from './formulas-text.ts';
import { type ReddLocale, loc } from './locale.ts';
import type { MaxmemoryPolicy, PersistenceMode } from './types.ts';

/** 工作负载画像: 决定持久化时的 `maxmemory` 占比、默认淘汰策略与慢日志阈值 */
export type WorkloadType = 'cache' | 'balanced' | 'write-heavy' | 'read-heavy';

/** 节点硬件规格输入, 用于推导容器配额、Redis 8 运行参数与四层内核参数 */
export interface HardwareSpec {
  /** 分配给单实例的逻辑 CPU 核数 (范围见 `HARDWARE_BOUNDS.cpuCores`, 支持小数核如 `0.5`) */
  cpuCores: number;
  /** 分配给单实例的物理内存上限, 单位 GiB (范围见 `HARDWARE_BOUNDS.memoryGb`) */
  memoryGb: number;
  /** 数据盘与备份共享容量, 单位 GiB (范围见 `HARDWARE_BOUNDS.diskGb`) */
  diskGb: number;
  /** 可选负载类型 (缺省回退 `'cache'`) */
  workload?: WorkloadType;
  /** 可选业务侧预期并发连接数 (按 `1.25x` 冗余抬升 `maxclients`, 超出内存安全上限时封顶并告警) */
  expectedAppConnections?: number;
}

/** 单条公式推导步骤的可视化展示项, 供 CLI 向导与诊断报告逐行输出 */
export interface FormulaStep {
  /** 步骤稳定标识 (`container` / `maxmemory` / `threads` / `connections` / `kernel` / `ops`) */
  key: string;
  /** 本地化步骤标题 */
  label: string;
  /** 格式化后的推导结果摘要 */
  value: string;
  /** 对应的计算表达式或约束不等式 */
  formula: string;
  /** 本地化的工程原因说明 */
  plainReason: string;
}

/** VM 与 PVE 宿主机两层 Linux sysctl 参考调优参数 (宿主层配额恒大于容器/VM 层) */
export interface KernelTuningSpec {
  /** VM 层 `net.core.somaxconn` (`max(4096, tcpBacklog * 2)`) */
  vmSomaxconn: number;
  /** VM 层 `net.ipv4.tcp_max_syn_backlog` (`max(4096, tcpBacklog * 2)`) */
  vmTcpMaxSynBacklog: number;
  /** VM 层 `fs.file-max` (`max(262144, nofileUlimit * 4)`) */
  vmFileMax: number;
  /** VM 层 `net.netfilter.nf_conntrack_max` (`clamp(maxclients * 16, 65536, 1048576)`) */
  vmNfConntrackMax: number;
  /** VM 层 `vm.overcommit_memory` (固定 `1`, 防止 BGSAVE/AOF rewrite fork 失败) */
  vmOvercommitMemory: number;
  /** VM 层 `vm.swappiness` (固定 `1`, 压低 swap 抖动同时避免彻底禁 swap 触发 OOM) */
  vmSwappiness: number;
  /** PVE 宿主机层 `net.core.somaxconn` (`max(16384, vmSomaxconn * 4)`) */
  pveSomaxconn: number;
  /** PVE 宿主机层 `fs.file-max` (`max(1048576, vmFileMax * 4)`) */
  pveFileMax: number;
  /** PVE 宿主机层 `net.netfilter.nf_conntrack_max` (`min(4194304, vmNfConntrackMax * 8)`) */
  pveNfConntrackMax: number;
}

/** `computeSizing` 输出的完整容器/K8s 配额、Redis 运行参数、内核调优与推导明细 */
export interface ComputedSizing {
  /** 容器 CPU 硬上限, 单位核 (`cpuCores < 2` 时按 `0.9x` 预留 10% 给 OS) */
  cpuLimit: number;
  /** Podman Compose 内存硬上限字面量 (如 `'8g'` 或 `'512m'`) */
  memoryLimitPodman: string;
  /** Podman Compose 内存预留字面量 (`<= 2G` 取 `min(memGb, 1)`, 否则取 50% 按 0.25G 向下对齐) */
  memoryReservationPodman: string;
  /** Kubernetes `resources.limits.memory` 字面量 (如 `'8Gi'` 或 `'512Mi'`) */
  k8sLimitMemory: string;
  /** Kubernetes `resources.requests.cpu`, 恒等于 `cpuLimit` 以满足 Guaranteed QoS */
  k8sRequestCpu: number;
  /** Kubernetes `resources.requests.memory`, 恒等于 `k8sLimitMemory` 以满足 Guaranteed QoS */
  k8sRequestMemory: string;
  /** 生效的持久化模式 */
  persistence: PersistenceMode;
  /** `maxmemory` 占总内存比例 (纯内存 0.75/0.8, 持久化常规 0.7, 写密集 0.6) */
  maxmemoryRatio: number;
  /** Redis `maxmemory` 精确字节数 (按 1 MiB 向下对齐, 下限 128 MiB) */
  maxmemoryBytes: number;
  /** Redis `maxmemory` 整数 MiB 值 (`maxmemoryBytes / 1048576`) */
  maxmemoryMb: number;
  /** 生效的 `maxmemory-policy` 淘汰策略 (缺省时纯内存或 `cache` 取 `'allkeys-lru'`, 其余取 `'noeviction'`) */
  maxmemoryPolicy: MaxmemoryPolicy;
  /** Redis `io-threads` 线程数 (`< 4C` 为 1, `>= 4C` 按 `0.75x` 取整且至少留 1 核, 上限 8) */
  ioThreads: number;
  /** 是否开启 `io-threads-do-reads` (`ioThreads > 1` 时开启) */
  ioThreadsDoReads: boolean;
  /** 是否开启内存碎片整理 `activedefrag` (`cpuCores >= 2 && memoryGb >= 2`) */
  activedefrag: boolean;
  /** 是否开启后台异步释放 `lazyfree` (`cpuCores >= 2`) */
  lazyfree: boolean;
  /** 是否开启 jemalloc 后台回收线程 (`cpuCores >= 2`) */
  jemallocBgThread: boolean;
  /** Redis 最大并发客户端连接数 `maxclients` */
  maxclients: number;
  /** Redis `tcp-backlog` 监听队列长度 (按 512 向上对齐, 范围 2048-16384) */
  tcpBacklog: number;
  /** 容器 `nofile` 文件句柄上限 (满足 `>= maxclients + 1024`, 按 65536 步进封顶 262144) */
  nofileUlimit: number;
  /** 主从复制积压缓冲区 `repl-backlog-size`, 单位 MiB (范围 16-512) */
  replBacklogSizeMb: number;
  /** 副本输出缓冲区 `client-output-buffer-limit replica` 硬上限, 单位 MiB (`>= replBacklogSizeMb * 2`) */
  clientOutputBufferReplicaHardMb: number;
  /** 副本输出缓冲区 `client-output-buffer-limit replica` 软上限, 单位 MiB (`>= hard / 4`, 下限 64) */
  clientOutputBufferReplicaSoftMb: number;
  /** AOF 自动重写触发最小体积 `auto-aof-rewrite-min-size`, 单位 MiB (约 10% `maxmemoryMb`, 范围 64-512) */
  autoAofRewriteMinSizeMb: number;
  /** Redis 后台任务频率 `hz` (`>= 4C` 为 20, 否则为 10) */
  hz: number;
  /** 慢日志阈值 `slowlog-log-slower-than`, 单位微秒 (`write-heavy` 为 5000, 其余为 10000) */
  slowlogLogSlowerThanUs: number;
  /** 容器优雅停机等待秒数 (纯内存 15s, 持久化按 `memoryGb * 10` 钳制在 30-300s) */
  stopGracePeriodSec: number;
  /** 备份脚本要求的磁盘最小剩余空间, 单位 MiB (约 5% 磁盘, 范围 512-10240) */
  backupMinFreeMb: number;
  /** 备份目录总占用软上限, 单位 MiB (约 150% 磁盘, 范围 2048-524288) */
  backupMaxTotalMb: number;
  /** 容器 json-file 单日志文件上限 (`diskGb >= 100` 为 `'100m'`, 否则 `'50m'`) */
  logMaxSize: string;
  /** Kubernetes PVC 容量字面量 (按 `diskGb` 格式化为 `Gi`/`Mi`) */
  persistenceSize: string;
  /** 联动的 VM 与 PVE 宿主机内核参数 */
  kernel: KernelTuningSpec;
  /** 生效的工作负载类型 */
  workload: WorkloadType;
  /** 单行硬件与模式摘要 (写入凭证与模板注释头) */
  hardwareSummary: string;
  /** 单行关键推导参数摘要 (写入凭证与模板注释头) */
  formulaSummary: string;
  /** 6 项结构化公式推导明细, 供 CLI 与向导展示 */
  steps: FormulaStep[];
  /** 非阻断风险告警列表 (如低内存或连接数封顶提示) */
  warnings: string[];
}

/** 硬件规格越界或枚举非法时抛出的推导异常 */
export class SizingError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'SizingError';
  }
}

/** 硬件输入字段允许的合法数值上下界 (单源供校验器与公式引擎共用) */
export const HARDWARE_BOUNDS = Object.freeze({
  cpuCores: Object.freeze({ min: 0.5, max: 256 }),
  memoryGb: Object.freeze({ min: 0.5, max: 1024 }),
  diskGb: Object.freeze({ min: 5, max: 65536 }),
});

const clamp = (n: number, min: number, max: number): number =>
  Math.min(max, Math.max(min, n));

const roundMilli = (n: number): number => Math.round(n * 1000) / 1000;
const roundQuarter = (n: number): number => Math.floor(n * 4) / 4;
const floor500 = (n: number): number => Math.floor(n / 500) * 500;
const ceil500 = (n: number): number => Math.ceil(n / 500) * 500;
const roundUp512 = (n: number): number => Math.ceil(n / 512) * 512;
const round16 = (n: number): number => Math.round(n / 16) * 16;
const round32 = (n: number): number => Math.round(n / 32) * 32;

const formatPodmanMem = (gb: number): string =>
  Number.isInteger(gb) ? `${gb}g` : `${Math.round(gb * 1024)}m`;

const formatK8sSize = (gb: number): string =>
  Number.isInteger(gb) ? `${gb}Gi` : `${Math.round(gb * 1024)}Mi`;

const validateHardwareBounds = (
  hw: HardwareSpec,
  persistence: PersistenceMode,
  locale?: ReddLocale,
): WorkloadType => {
  const { cpuCores: cpuB, memoryGb: memB, diskGb: diskB } = HARDWARE_BOUNDS;
  if (
    !Number.isFinite(hw.cpuCores) ||
    hw.cpuCores < cpuB.min ||
    hw.cpuCores > cpuB.max
  ) {
    throw new SizingError(
      loc(
        locale,
        `hardware.cpuCores 须在 ${cpuB.min}-${cpuB.max} 核之间 (当前填了 ${hw.cpuCores}), 请填入正数核数如 1、2 或 4`,
        `hardware.cpuCores must be between ${cpuB.min} and ${cpuB.max} cores (got ${hw.cpuCores}); provide a positive core count such as 1, 2, or 4`,
      ),
    );
  }
  if (
    !Number.isFinite(hw.memoryGb) ||
    hw.memoryGb < memB.min ||
    hw.memoryGb > memB.max
  ) {
    throw new SizingError(
      loc(
        locale,
        `hardware.memoryGb 须在 ${memB.min}-${memB.max} GB 之间 (当前填了 ${hw.memoryGb}), 生产环境建议至少 2 GB`,
        `hardware.memoryGb must be between ${memB.min} and ${memB.max} GB (got ${hw.memoryGb}); at least 2 GB is recommended for production`,
      ),
    );
  }
  if (
    !Number.isFinite(hw.diskGb) ||
    hw.diskGb < diskB.min ||
    hw.diskGb > diskB.max
  ) {
    throw new SizingError(
      loc(
        locale,
        `hardware.diskGb 须在 ${diskB.min}-${diskB.max} GB 之间 (当前填了 ${hw.diskGb}), 请至少分配 ${diskB.min} GB 磁盘空间`,
        `hardware.diskGb must be between ${diskB.min} and ${diskB.max} GB (got ${hw.diskGb}); allocate at least ${diskB.min} GB of disk space`,
      ),
    );
  }
  if (
    hw.expectedAppConnections !== undefined &&
    (!Number.isSafeInteger(hw.expectedAppConnections) ||
      hw.expectedAppConnections < 1)
  ) {
    throw new SizingError(
      loc(
        locale,
        `hardware.expectedAppConnections 须为 >= 1 的安全整数 (当前填了 ${String(hw.expectedAppConnections)})`,
        `hardware.expectedAppConnections must be a safe integer >= 1 (got ${String(hw.expectedAppConnections)})`,
      ),
    );
  }
  const workload: WorkloadType = hw.workload ?? 'cache';
  if (typeof workload !== 'string' || !VALID_WORKLOADS.has(workload)) {
    throw new SizingError(
      loc(
        locale,
        `不支持的 workload 类型 "${String(workload)}", 可选值为 cache、balanced、write-heavy 或 read-heavy`,
        `Unsupported workload type "${String(workload)}"; expected cache, balanced, write-heavy, or read-heavy`,
      ),
    );
  }
  if (!VALID_PERSISTENCE.has(persistence)) {
    throw new SizingError(
      loc(
        locale,
        `不支持的 persistence 模式 "${String(persistence)}", 可选值为 memory-only、rdb、aof 或 hybrid`,
        `Unsupported persistence mode "${String(persistence)}"; expected memory-only, rdb, aof, or hybrid`,
      ),
    );
  }
  return workload;
};

const resolveMaxmemoryRatio = (
  persistence: PersistenceMode,
  workload: WorkloadType,
  memGb: number,
): number => {
  if (persistence === 'memory-only') {
    return memGb <= 2 ? 0.75 : 0.8;
  }
  if (workload === 'write-heavy') return 0.6;
  return 0.7;
};

const resolveIoThreads = (cpuCores: number): number => {
  if (cpuCores < 4) return 1;
  const maxSafe = Math.min(8, Math.floor(cpuCores) - 1);
  return clamp(Math.floor(cpuCores * 0.75), 2, maxSafe);
};

interface MaxClientsResolution {
  maxclients: number;
  formula: string;
}

const resolveMaxClients = (
  memGb: number,
  expectedAppConnections: number | undefined,
  warnings: string[],
  locale?: ReddLocale,
): MaxClientsResolution => {
  const base = clamp(floor500(memGb * 1000), 1000, 50000);
  const baseFormula = `clamp(floor500(${memGb} x 1000), 1000, 50000)`;
  const hardCeiling = clamp(floor500(memGb * 2500), 2000, 65000);
  const ceilingFormula = `clamp(floor500(${memGb} x 2500), 2000, 65000)`;

  if (expectedAppConnections === undefined) {
    return { maxclients: base, formula: baseFormula };
  }
  const needed = ceil500(expectedAppConnections * 1.25);
  if (needed <= base) {
    return { maxclients: base, formula: baseFormula };
  }
  if (needed <= hardCeiling) {
    return {
      maxclients: needed,
      formula: `ceil500(${expectedAppConnections} x 1.25)`,
    };
  }
  warnings.push(
    formatConnectionCapWarning(
      expectedAppConnections,
      memGb,
      hardCeiling,
      locale,
    ),
  );
  return { maxclients: hardCeiling, formula: ceilingFormula };
};

const computeNofileUlimit = (maxclients: number): number => {
  const minNeeded = maxclients + 1024;
  const step = 65536;
  if (minNeeded <= step) return step;
  return clamp(Math.ceil(minNeeded / step) * step, step, 262144);
};

/** `computeSizing` 可选推导参数 */
export interface ComputeSizingOptions {
  /** 持久化模式 (缺省 `'memory-only'`) */
  persistence?: PersistenceMode;
  /** 可选覆盖默认淘汰策略 (非法值抛 `SizingError`) */
  maxmemoryPolicy?: MaxmemoryPolicy;
  /** 错误信息与推导步骤文案语言 (`'zh'` 默认, `'en'` 英文) */
  locale?: ReddLocale;
}

/**
 * 按硬件规格、持久化模式与负载特征推导 Redis 8 全套运行、容器、K8s 与四层内核调优参数。
 *
 * ### 数据流转示例
 * ```text
 * Input:  hw = { cpuCores: 4, memoryGb: 8, diskGb: 50, workload: 'balanced' }, persistence = 'aof'
 * Step 1: validateHardwareBounds 校验边界 (CPU 0.5-256 / RAM 0.5-1024G / Disk 5-65536G);
 *         容器/K8s 配额 -> cpuLimit=4, k8sRequestCpu=4 (requests==limits, Guaranteed QoS)
 * Step 2: maxmemory -> 持久化模式 70% = 5734 MiB (预留 30% 给 BGSAVE/AOF rewrite COW), maxmemoryPolicy='noeviction'
 * Step 3: 线程与后台 -> 4C -> ioThreads=3 (留 1 核), doReads=true, defrag/lazyfree/jemallocBg=true
 * Step 4: 连接与内核 -> maxclients=8000, tcpBacklog=4096, nofile=65536, VM somaxconn=8192 / conntrack=128000, PVE conntrack=1024000
 * Output: ComputedSizing { cpuLimit: 4, k8sRequestCpu: 4, maxmemoryMb: 5734, maxmemoryPolicy: 'noeviction', ioThreads: 3, maxclients: 8000, ..., steps: [6 项], warnings: [] }
 * ```
 */
export const computeSizing = (
  hw: HardwareSpec,
  options: ComputeSizingOptions = {},
): ComputedSizing => {
  const persistence: PersistenceMode = options.persistence ?? 'memory-only';
  const locale = options.locale;
  const workload = validateHardwareBounds(hw, persistence, locale);
  const warnings: string[] = [];

  if (hw.memoryGb < 1 || (persistence !== 'memory-only' && hw.memoryGb < 2)) {
    warnings.push(formatLowMemoryWarning(hw.memoryGb, locale));
  }

  const cpuLimit =
    hw.cpuCores < 2 ? roundMilli(hw.cpuCores * 0.9) : roundMilli(hw.cpuCores);
  const memGb = hw.memoryGb;

  const memResGb =
    memGb <= 2 ? Math.min(memGb, 1) : Math.max(1, roundQuarter(memGb * 0.5));
  const k8sRequestCpu = cpuLimit;
  const memoryLimitPodman = formatPodmanMem(memGb);
  const memoryReservationPodman = formatPodmanMem(memResGb);
  const k8sLimitMemory = formatK8sSize(memGb);
  const k8sRequestMemory = formatK8sSize(memGb);
  const persistenceSize = formatK8sSize(hw.diskGb);

  const maxmemoryRatio = resolveMaxmemoryRatio(persistence, workload, memGb);
  const rawMaxBytes = Math.floor(memGb * 1024 * 1024 * 1024 * maxmemoryRatio);
  const maxmemoryBytes = Math.max(
    128 * 1024 * 1024,
    Math.floor(rawMaxBytes / 1048576) * 1048576,
  );
  const maxmemoryMb = Math.floor(maxmemoryBytes / 1048576);

  const defaultPolicy: MaxmemoryPolicy =
    persistence === 'memory-only' || workload === 'cache'
      ? 'allkeys-lru'
      : 'noeviction';
  if (
    options.maxmemoryPolicy !== undefined &&
    !VALID_MAXMEMORY_POLICIES.has(options.maxmemoryPolicy)
  ) {
    throw new SizingError(
      formatInvalidMaxmemoryPolicyError(options.maxmemoryPolicy, locale),
    );
  }
  const maxmemoryPolicy: MaxmemoryPolicy =
    options.maxmemoryPolicy ?? defaultPolicy;

  const ioThreads = resolveIoThreads(hw.cpuCores);
  const ioThreadsDoReads = ioThreads > 1;
  const lazyfree = hw.cpuCores >= 2;
  const jemallocBgThread = hw.cpuCores >= 2;
  const activedefrag = hw.cpuCores >= 2 && memGb >= 2;

  const { maxclients, formula: maxclientsFormula } = resolveMaxClients(
    memGb,
    hw.expectedAppConnections,
    warnings,
    locale,
  );
  const nofileUlimit = computeNofileUlimit(maxclients);
  const tcpBacklog = clamp(
    roundUp512(Math.max(2048, Math.round(maxclients * 0.5))),
    2048,
    16384,
  );

  const vmSomaxconn = Math.max(4096, tcpBacklog * 2);
  const vmTcpMaxSynBacklog = Math.max(4096, tcpBacklog * 2);
  const vmFileMax = Math.max(262144, nofileUlimit * 4);
  const vmNfConntrackMax = clamp(maxclients * 16, 65536, 1048576);
  const kernel: KernelTuningSpec = {
    vmSomaxconn,
    vmTcpMaxSynBacklog,
    vmFileMax,
    vmNfConntrackMax,
    vmOvercommitMemory: 1,
    vmSwappiness: 1,
    pveSomaxconn: Math.max(16384, vmSomaxconn * 4),
    pveFileMax: Math.max(1048576, vmFileMax * 4),
    pveNfConntrackMax: Math.min(4194304, vmNfConntrackMax * 8),
  };

  const replBacklogSizeMb = clamp(round16(memGb * 16), 16, 512);
  const clientOutputBufferReplicaHardMb = Math.max(256, replBacklogSizeMb * 2);
  const clientOutputBufferReplicaSoftMb = Math.max(
    64,
    Math.floor(clientOutputBufferReplicaHardMb / 4),
  );
  const autoAofRewriteMinSizeMb = clamp(
    round32(Math.max(64, maxmemoryMb * 0.1)),
    64,
    512,
  );
  const hz = hw.cpuCores >= 4 ? 20 : 10;
  const slowlogLogSlowerThanUs = workload === 'write-heavy' ? 5000 : 10000;
  const stopGracePeriodSec =
    persistence === 'memory-only' ? 15 : clamp(Math.round(memGb * 10), 30, 300);

  const backupMinFreeMb = clamp(
    Math.round((hw.diskGb * 1024 * 0.05) / 256) * 256,
    512,
    10240,
  );
  const backupMaxTotalMb = clamp(
    Math.round((hw.diskGb * 1024 * 1.5) / 1024) * 1024,
    2048,
    524288,
  );
  const logMaxSize = hw.diskGb >= 100 ? '100m' : '50m';

  const formulaSummary = `maxmem=${maxmemoryMb}MiB(${maxmemoryPolicy}), io=${ioThreads}, clients=${maxclients}, backlog=${tcpBacklog}, nofile=${nofileUlimit}, grace=${stopGracePeriodSec}s`;

  const { hardwareSummary, steps } = buildSizingPresentation({
    cpuCores: hw.cpuCores,
    cpuLimit,
    memGb,
    diskGb: hw.diskGb,
    memoryLimitPodman,
    memoryReservationPodman,
    persistence,
    maxmemoryRatio,
    maxmemoryMb,
    maxmemoryBytes,
    maxmemoryPolicy,
    ioThreads,
    ioThreadsDoReads,
    activedefrag,
    lazyfree,
    jemallocBgThread,
    maxclients,
    maxclientsFormula,
    tcpBacklog,
    nofileUlimit,
    replBacklogSizeMb,
    stopGracePeriodSec,
    slowlogUs: slowlogLogSlowerThanUs,
    hz,
    kernel,
    workload,
    locale,
  });

  return {
    cpuLimit,
    memoryLimitPodman,
    memoryReservationPodman,
    k8sLimitMemory,
    k8sRequestCpu,
    k8sRequestMemory,
    persistence,
    maxmemoryRatio,
    maxmemoryBytes,
    maxmemoryMb,
    maxmemoryPolicy,
    ioThreads,
    ioThreadsDoReads,
    activedefrag,
    lazyfree,
    jemallocBgThread,
    maxclients,
    tcpBacklog,
    nofileUlimit,
    replBacklogSizeMb,
    clientOutputBufferReplicaHardMb,
    clientOutputBufferReplicaSoftMb,
    autoAofRewriteMinSizeMb,
    hz,
    slowlogLogSlowerThanUs,
    stopGracePeriodSec,
    backupMinFreeMb,
    backupMaxTotalMb,
    logMaxSize,
    persistenceSize,
    kernel,
    workload,
    hardwareSummary,
    formulaSummary,
    steps,
    warnings,
  };
};

/** 计算正整数的十进制数根 (1-9), 如 digitalRoot(16479) === 9 */
export const digitalRoot = (n: number, locale?: ReddLocale): number => {
  if (!Number.isSafeInteger(n) || n <= 0) {
    throw new RangeError(
      loc(
        locale,
        `digitalRoot 仅支持正整数 (当前收到 ${String(n)})`,
        `digitalRoot only accepts positive integers (got ${String(n)})`,
      ),
    );
  }
  return 1 + ((n - 1) % 9);
};

/**
 * 随机推荐一个数根为 3 / 6 / 9 的 5 位安全监听端口 (区间 10002-29997):
 * - 严格低于 30000 以避开 K8s NodePort (30000-32767) 与系统临时端口 (>=32768);
 * - 排除 16379 (Cluster 总线)、26379 (Sentinel 默认) 等基础设施与常见扫描端口。
 */
export const recommendSafePort = (rng?: () => number): number => {
  if (!rng) {
    return SAFE_PORT_CANDIDATES[randomInt(0, SAFE_PORT_CANDIDATES.length)]!;
  }
  const raw = rng();
  const clamped = Number.isFinite(raw)
    ? Math.min(Math.max(raw, 0), 1 - Number.EPSILON)
    : 0;
  return SAFE_PORT_CANDIDATES[
    Math.floor(clamped * SAFE_PORT_CANDIDATES.length)
  ]!;
};

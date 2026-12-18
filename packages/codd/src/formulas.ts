/**
 * 硬件资源公式与安全端口推导引擎: 供 `generate.ts` 与 `codd-cli/wizard.ts` 调用。
 * 核心职责: 依 `HardwareSpec` (CPU/内存/磁盘/负载) 确定性推导 WiredTiger 缓存、连接上限、
 * oplog、压缩算法、ulimit、优雅停机窗口与备份配额 (越界抛 `SizingError`); 同时提供
 * 10002-29997 区间内避开扫描与基础设施端口黑名单的 5 位安全端口推荐 (`recommendSafePort`)。
 */
import { randomInt } from 'node:crypto';

import {
  buildSizingPresentation,
  formatConnectionCapWarning,
  formatLowMemoryWarning,
  formatTightAppPoolWarning,
} from './formulas-text.ts';
import { type CoddLocale, loc } from './locale.ts';

export type WorkloadType = 'balanced' | 'write-heavy' | 'read-heavy';

export interface HardwareSpec {
  cpuCores: number;
  memoryGb: number;
  diskGb: number;
  workload?: WorkloadType;
  expectedAppConnections?: number;
}

export interface FormulaStep {
  key: string;
  label: string;
  value: string;
  formula: string;
  plainReason: string;
}

export interface AppPoolBudget {
  appCount: number;
  maxIncomingConnections: number;
  reservedSystemConnections: number;
  sdamConnectionsPerApp: number;
  usableAppConnections: number;
  recommendedMaxPoolSize: number;
  tight: boolean;
  summary: string;
  warning?: string;
}

export interface ComputedSizing {
  cpuLimit: number;
  memoryLimitPodman: string;
  memoryReservationPodman: string;
  k8sLimitMemory: string;
  k8sRequestCpu: number;
  k8sRequestMemory: string;
  wtCacheGb: number;
  maxIncomingConnections: number;
  oplogSizeMb: number;
  blockCompressor: 'zstd' | 'snappy';
  slowOpThresholdMs: number;
  nofileUlimit: number;
  nprocUlimit: number;
  stopGracePeriodSec: number;
  backupConcurrency: number;
  backupMinFreeMb: number;
  backupMaxTotalMb: number;
  logMaxSize: string;
  persistenceSize: string;
  workload: WorkloadType;
  hardwareSummary: string;
  formulaSummary: string;
  steps: FormulaStep[];
  warnings: string[];
}

export class SizingError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'SizingError';
  }
}

export const HARDWARE_BOUNDS = Object.freeze({
  cpuCores: Object.freeze({ min: 1, max: 256 }),
  memoryGb: Object.freeze({ min: 1, max: 1024 }),
  diskGb: Object.freeze({ min: 10, max: 65536 }),
});

const clamp = (n: number, min: number, max: number): number =>
  Math.min(max, Math.max(min, n));

const roundMilli = (n: number): number => Math.round(n * 1000) / 1000;
const roundQuarter = (n: number): number => Math.floor(n * 4) / 4;
const floor50 = (n: number): number => Math.floor(n / 50) * 50;
const ceil50 = (n: number): number => Math.ceil(n / 50) * 50;
const round10 = (n: number): number => Math.round(n / 10) * 10;

const formatPodmanMem = (gb: number): string =>
  Number.isInteger(gb) ? `${gb}g` : `${Math.round(gb * 1024)}m`;

const formatK8sSize = (gb: number): string =>
  Number.isInteger(gb) ? `${gb}Gi` : `${Math.round(gb * 1024)}Mi`;

const OPLOG_DISK_RATIO: Record<WorkloadType, number> = {
  balanced: 0.03,
  'write-heavy': 0.08,
  'read-heavy': 0.02,
};

const validateHardwareBounds = (
  hw: HardwareSpec,
  locale?: CoddLocale,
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
        `hardware.cpuCores 须在 ${cpuB.min}-${cpuB.max} 核之间 (当前填了 ${hw.cpuCores}), 请填入正数核数如 2 或 4`,
        `hardware.cpuCores must be between ${cpuB.min} and ${cpuB.max} cores (got ${hw.cpuCores}); provide a positive core count such as 2 or 4`,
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
        `hardware.diskGb 须在 ${diskB.min}-${diskB.max} GB 之间 (当前填了 ${hw.diskGb}), 请至少分配 ${diskB.min} GB 数据盘`,
        `hardware.diskGb must be between ${diskB.min} and ${diskB.max} GB (got ${hw.diskGb}); allocate at least ${diskB.min} GB for data`,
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
  const workload: WorkloadType = hw.workload ?? 'balanced';
  if (
    typeof workload !== 'string' ||
    !Object.hasOwn(OPLOG_DISK_RATIO, workload)
  ) {
    throw new SizingError(
      loc(
        locale,
        `不支持的 workload 类型 "${String(workload)}", 可选值为 balanced, write-heavy 或 read-heavy`,
        `Unsupported workload type "${String(workload)}"; expected balanced, write-heavy, or read-heavy`,
      ),
    );
  }
  return workload;
};

const resolveWtRatio = (workload: WorkloadType, memGb: number): number => {
  if (workload === 'write-heavy') return 0.45;
  if (workload === 'read-heavy' && memGb > 8) return 0.55;
  return 0.5;
};

const resolveBlockCompressor = (
  workload: WorkloadType,
  cpuLimit: number,
): 'zstd' | 'snappy' => {
  if (workload === 'write-heavy') return 'snappy';
  return cpuLimit >= 2 ? 'zstd' : 'snappy';
};

interface MaxConnectionsResolution {
  maxIncomingConnections: number;
  formula: string;
}

const resolveMaxConnections = (
  memGb: number,
  wtCacheGb: number,
  expectedAppConnections: number | undefined,
  warnings: string[],
  locale?: CoddLocale,
): MaxConnectionsResolution => {
  const nonCacheGb = Math.max(0.5, memGb - wtCacheGb);
  const baseMaxConns = clamp(floor50(nonCacheGb * 80), 100, 5000);
  const baseFormula = `clamp(floor50((${memGb} - ${wtCacheGb}) x 80), 100, 5000)`;
  const hardRamSafeCeiling = clamp(floor50(nonCacheGb * 130), 100, 5000);
  const ceilingFormula = `clamp(floor50((${memGb} - ${wtCacheGb}) x 130), 100, 5000)`;

  if (expectedAppConnections === undefined) {
    return { maxIncomingConnections: baseMaxConns, formula: baseFormula };
  }
  const needed = ceil50(expectedAppConnections * 1.25);
  if (needed <= baseMaxConns) {
    return { maxIncomingConnections: baseMaxConns, formula: baseFormula };
  }
  if (needed <= hardRamSafeCeiling) {
    return {
      maxIncomingConnections: needed,
      formula: `ceil50(${expectedAppConnections} x 1.25)`,
    };
  }
  warnings.push(
    formatConnectionCapWarning(
      expectedAppConnections,
      memGb,
      hardRamSafeCeiling,
      locale,
    ),
  );
  return {
    maxIncomingConnections: hardRamSafeCeiling,
    formula: ceilingFormula,
  };
};

/**
 * 按硬件规格与负载类型推导 MongoDB 9.0 与 Podman/K8s 全套运行参数, 并返回可展示的 `steps` 与 `warnings`。
 *
 * ### 数据流转示例
 * ```text
 * Input:  hw = { cpuCores: 4, memoryGb: 8, diskGb: 100, workload: 'balanced' }
 * Step 1: validateHardwareBounds 校验边界 (CPU 1-256 / RAM 1-1024G / Disk 10-65536G)
 * Step 2: 容器配额 -> memoryLimitPodman='8g', memoryReservationPodman='4g', k8sRequestCpu=2, k8sRequestMemory='8Gi'
 * Step 3: WT 缓存  -> balanced 取 0.5 x (8-1) = 3.5G (write-heavy 0.45 / read-heavy 大机 0.55)
 * Step 4: 并发/日志 -> nonCache=4.5G -> maxIncomingConnections=350; oplogSizeMb=round10(100*1024*0.03)=3070
 * Step 5: 运维参数 -> blockCompressor='zstd' (write-heavy 选 snappy / 非写重且>=2C 选 zstd), nofileUlimit=65536, stopGracePeriodSec=64, backupConcurrency=2
 * Output: ComputedSizing { wtCacheGb: 3.5, maxIncomingConnections: 350, oplogSizeMb: 3070, ..., steps: [6 项], warnings: [] }
 * ```
 */
export const computeSizing = (
  hw: HardwareSpec,
  locale?: CoddLocale,
): ComputedSizing => {
  const workload = validateHardwareBounds(hw, locale);
  const warnings: string[] = [];
  if (hw.memoryGb < 2) {
    warnings.push(formatLowMemoryWarning(hw.memoryGb, locale));
  }

  const cpuLimit = roundMilli(hw.cpuCores);
  const memGb = hw.memoryGb;

  // 1) 容器软保护与 K8s requests: K8s 内存 requests == limits 防节点内存压力下 OOM 驱逐数据库
  const memResGb =
    memGb <= 2 ? Math.min(memGb, 1) : Math.max(1, roundQuarter(memGb * 0.5));
  const k8sReqCpu = roundMilli(
    cpuLimit <= 2 ? cpuLimit : Math.max(1, roundQuarter(cpuLimit * 0.5)),
  );
  const k8sReqMemGb = memGb;
  const memoryLimitPodman = formatPodmanMem(memGb);
  const memoryReservationPodman = formatPodmanMem(memResGb);
  const k8sLimitMemory = formatK8sSize(memGb);
  const k8sRequestMemory = formatK8sSize(k8sReqMemGb);
  const persistenceSize = formatK8sSize(hw.diskGb);

  // 2) WiredTiger Cache: 按负载特征分化比例, 为 OS Page Cache、脏页刷盘与 TCMalloc 留足边界
  // - write-heavy: 0.45 x (RAM - 1G), 控制脏页累积并留余量缩短 Checkpoint 阻塞
  // - read-heavy (>8G): 0.55 x (RAM - 1G), 大机多拨 5% 给热数据索引缓存
  // - balanced / read-heavy (<=8G): 遵循官方标准 0.5 x (RAM - 1G)
  const wtRatio = resolveWtRatio(workload, memGb);
  const wtCacheGb = Math.max(0.25, roundQuarter(wtRatio * (memGb - 1)));

  // 3) 最大入站连接: 非缓存富余内存按每 GB 承载 80 个安全连接 (expectedAppConnections 触发 1.25x 上浮或 130/GB 硬顶), 保底 100, 上限 5000
  const { maxIncomingConnections, formula: maxConnsFormula } =
    resolveMaxConnections(
      memGb,
      wtCacheGb,
      hw.expectedAppConnections,
      warnings,
      locale,
    );

  // 4) oplogSizeMB: 磁盘容量 * 负载系数, 保底 990MB (WiredTiger 官方下限), 封顶 51200MB (50GB)
  const ratio = OPLOG_DISK_RATIO[workload];
  const oplogSizeMb = clamp(round10(hw.diskGb * 1024 * ratio), 990, 51200);

  // 5) 压缩 (write-heavy 优先低 CPU 开销 snappy, balanced/read-heavy >=2C 用 zstd)、
  //    进程句柄 ulimit (官方要求 >=64000, 对齐 2^16=65536; nproc 保留参考值不硬写以兼容 rootless Podman)、
  //    优雅停机窗口与备份并发度
  const blockCompressor = resolveBlockCompressor(workload, cpuLimit);
  const slowOpThresholdMs = workload === 'write-heavy' ? 80 : 100;
  const nofileUlimit = clamp(maxIncomingConnections * 4, 65536, 262144);
  const nprocUlimit = nofileUlimit;
  const stopGracePeriodSec = clamp(Math.round(memGb * 8), 30, 300);
  const backupConcurrency = clamp(Math.floor(cpuLimit / 2), 1, 8);
  const backupMinFreeMb = clamp(
    Math.round((hw.diskGb * 1024 * 0.05) / 256) * 256,
    1024,
    10240,
  );
  const backupMaxTotalMb = clamp(
    Math.round((hw.diskGb * 1024 * 1.5) / 1024) * 1024,
    4096,
    524288,
  );
  const logMaxSize = hw.diskGb >= 100 ? '100m' : '50m';

  const formulaSummary = `WT=${wtCacheGb}G, maxConns=${maxIncomingConnections}, oplog=${oplogSizeMb}MB, codec=${blockCompressor}, ulimit=${nofileUlimit}, grace=${stopGracePeriodSec}s`;
  const { hardwareSummary, steps } = buildSizingPresentation({
    cpuLimit,
    memGb,
    diskGb: hw.diskGb,
    memResGb,
    memoryLimitPodman,
    memoryReservationPodman,
    wtRatio,
    wtCacheGb,
    nonCacheMarginGb: roundQuarter(memGb - wtCacheGb),
    maxIncomingConnections,
    maxConnsFormula,
    oplogSizeMb,
    oplogRatio: ratio,
    blockCompressor,
    slowOpThresholdMs,
    nofileUlimit,
    stopGracePeriodSec,
    workload,
    locale,
  });

  return {
    cpuLimit,
    memoryLimitPodman,
    memoryReservationPodman,
    k8sLimitMemory,
    k8sRequestCpu: k8sReqCpu,
    k8sRequestMemory,
    wtCacheGb,
    maxIncomingConnections,
    oplogSizeMb,
    blockCompressor,
    slowOpThresholdMs,
    nofileUlimit,
    nprocUlimit,
    stopGracePeriodSec,
    backupConcurrency,
    backupMinFreeMb,
    backupMaxTotalMb,
    logMaxSize,
    persistenceSize,
    workload,
    hardwareSummary,
    formulaSummary,
    steps,
    warnings,
  };
};

const MIN_RECOMMENDED_PORT = 10002;
const MAX_RECOMMENDED_PORT = 29997;

/** 推荐安全 5 位端口黑名单: 避开 MongoDB 默认/扫描段与常见基础设施、代理、缓存服务端口 */
const EXCLUDED_RECOMMENDED_PORTS = new Set<number>([
  10050, 10051, 10080, 10250, 10255, 10256, 10257, 10259, 10809, 11211, 11214,
  12345, 15672, 15692, 16379, 18080, 18888, 20000, 21810, 22222, 23333, 25565,
  25672, 26257, 26379, 27000, 27017, 27018, 27019, 27020, 28017, 28080, 28888,
]);

const SAFE_PORT_CANDIDATES: readonly number[] = (() => {
  const list: number[] = [];
  for (let p = MIN_RECOMMENDED_PORT; p <= MAX_RECOMMENDED_PORT; p += 3) {
    if (!EXCLUDED_RECOMMENDED_PORTS.has(p)) {
      list.push(p);
    }
  }
  return list;
})();

/** 计算正整数的十进制数根 (1-9), 如 digitalRoot(27117) === 9 */
export const digitalRoot = (n: number, locale?: CoddLocale): number => {
  if (!Number.isInteger(n) || n <= 0) {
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
 * - 数学上正整数数根属于 {3, 6, 9} 等价于能被 3 整除;
 * - 严格低于 30000 以避开 K8s NodePort (30000-32767) 与系统临时端口 (>=32768);
 * - 排除 27017-27019 等 MongoDB 默认扫描段及常见基础设施端口。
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

const SDAM_CONNECTIONS_PER_APP = 2;
const MIN_SYSTEM_RESERVED_CONNECTIONS = 15;
const SYSTEM_RESERVE_RATIO = 0.2;

/**
 * 根据实例最大入站连接数与共享业务库数量，推算每个应用推荐的 `maxPoolSize` 安全预算:
 * - 为备份、运维、`mongo-init` 及副本集内部心跳预留 `max(15, ceil(20% * maxConns))` 连接;
 * - 每个应用驱动除业务连接池外还会额外占用约 2 条 SDAM 拓扑监控连接;
 * - 当单应用可用连接池不足 5 时标记 `tight=true` 并输出双语告警，防止低配辅助服务超配反噬共享库。
 */
export const computeAppPoolBudget = (
  maxIncomingConnections: number,
  appCount: number,
  locale?: CoddLocale,
): AppPoolBudget => {
  const safeMaxConns =
    Number.isFinite(maxIncomingConnections) && maxIncomingConnections >= 1
      ? Math.floor(maxIncomingConnections)
      : 100;
  const safeAppCount =
    Number.isFinite(appCount) && appCount >= 1 ? Math.floor(appCount) : 1;
  const reservedSystemConnections = Math.min(
    safeMaxConns,
    Math.max(
      MIN_SYSTEM_RESERVED_CONNECTIONS,
      Math.ceil(safeMaxConns * SYSTEM_RESERVE_RATIO),
    ),
  );
  const usableAppConnections = Math.max(
    0,
    safeMaxConns - reservedSystemConnections,
  );
  const rawPerAppPool =
    Math.floor(usableAppConnections / safeAppCount) - SDAM_CONNECTIONS_PER_APP;
  const recommendedMaxPoolSize = Math.max(2, rawPerAppPool);
  const tight = rawPerAppPool < 5;
  const summary = loc(
    locale,
    `每应用推荐 maxPoolSize <= ${recommendedMaxPoolSize} (${safeAppCount} 业务库共享 ${safeMaxConns} 连接, 预留 ${reservedSystemConnections} 系统连接 + 每应用 ${SDAM_CONNECTIONS_PER_APP} 条 SDAM)`,
    `Recommended maxPoolSize <= ${recommendedMaxPoolSize}/app (${safeAppCount} app(s) sharing ${safeMaxConns} conns; ${reservedSystemConnections} system reserved + ${SDAM_CONNECTIONS_PER_APP} SDAM/app)`,
  );
  const warning = tight
    ? formatTightAppPoolWarning(
        safeAppCount,
        safeMaxConns,
        recommendedMaxPoolSize,
        locale,
      )
    : undefined;

  return {
    appCount: safeAppCount,
    maxIncomingConnections: safeMaxConns,
    reservedSystemConnections,
    sdamConnectionsPerApp: SDAM_CONNECTIONS_PER_APP,
    usableAppConnections,
    recommendedMaxPoolSize,
    tight,
    summary,
    ...(warning !== undefined ? { warning } : {}),
  };
};

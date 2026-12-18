/**
 * `formulas.ts` 双语展示与公式说明内部组装器 (仅内部消费, 不进入公开 `.d.ts` 发行面)。
 * 集中生成 `hardwareSummary`、`FormulaStep[]` (`label` / `value` / `formula` / `plainReason`)
 * 及内存/连接数告警的原生中英文文本, 避免 CLI 侧做正则回译。
 */
import { type CoddLocale, loc } from './locale.ts';

type Workload = 'balanced' | 'write-heavy' | 'read-heavy';

export interface FormulaStepData {
  key: string;
  label: string;
  value: string;
  formula: string;
  plainReason: string;
}

export interface SizingTextInput {
  cpuLimit: number;
  memGb: number;
  diskGb: number;
  memResGb: number;
  memoryLimitPodman: string;
  memoryReservationPodman: string;
  wtRatio: number;
  wtCacheGb: number;
  nonCacheMarginGb: number;
  maxIncomingConnections: number;
  maxConnsFormula: string;
  oplogSizeMb: number;
  oplogRatio: number;
  blockCompressor: 'zstd' | 'snappy';
  slowOpThresholdMs: number;
  nofileUlimit: number;
  stopGracePeriodSec: number;
  workload: Workload;
  locale?: CoddLocale;
}

const WORKLOAD_ZH: Record<Workload, string> = {
  balanced: '读写均衡',
  'write-heavy': '高频写入',
  'read-heavy': '高频读取',
};

const WORKLOAD_EN: Record<Workload, string> = {
  balanced: 'Balanced',
  'write-heavy': 'Write-Heavy',
  'read-heavy': 'Read-Heavy',
};

const formatCompressorFormula = (
  workload: Workload,
  cpuLimit: number,
  locale?: CoddLocale,
): string => {
  if (workload === 'write-heavy') {
    return loc(
      locale,
      '高频写入优先低开销 snappy 块压缩 + 协议压缩',
      'Write-heavy prefers low-overhead snappy block + wire compression',
    );
  }
  return cpuLimit >= 2
    ? loc(
        locale,
        'CPU >= 2 核启用 zstd 块压缩 + 协议压缩',
        'CPU >= 2 cores enables zstd block + wire compression',
      )
    : loc(
        locale,
        '单核启用低开销 snappy + 协议压缩',
        'Single core enables low-overhead snappy + wire compression',
      );
};

const formatCompressorPlainReason = (
  workload: Workload,
  cpuLimit: number,
  locale?: CoddLocale,
): string => {
  if (workload === 'write-heavy') {
    return loc(
      locale,
      '高写入场景选用极速 snappy 减少压缩 CPU 抢占, 保住写入吞吐与低延迟',
      'Low-CPU Snappy compression preserves write throughput and low latency',
    );
  }
  return cpuLimit >= 2
    ? loc(
        locale,
        '自动压缩落盘数据与网络传输包, 节省约 70% 硬盘空间与流量',
        'Zstd block and wire compression saves ~70% storage and bandwidth',
      )
    : loc(
        locale,
        '单核 CPU 采用轻量 snappy 压缩, 省空间且不卡 CPU',
        'Lightweight Snappy compression saves space without starving a single core',
      );
};

export const formatLowMemoryWarning = (
  memoryGb: number,
  locale?: CoddLocale,
): string =>
  loc(
    locale,
    `当前仅分配了 ${memoryGb} GB 内存 (低于 2 GB 推荐值): 查询排序、并发超过 50 连接或执行 make drill 沙箱演练时易因内存不足触发 OOM, 建议至少升至 2 GB`,
    `Only ${memoryGb} GB RAM allocated (< 2 GB recommended): heavy sorts, >50 concurrent connections, or running make drill may risk OOM; consider upgrading to at least 2 GB`,
  );

export const formatConnectionCapWarning = (
  expected: number,
  memGb: number,
  ceiling: number,
  locale?: CoddLocale,
): string =>
  loc(
    locale,
    `预期连接数 ${expected} 超出当前 ${memGb}G 内存的承受上限: 已自动保护性限制为 ${ceiling} 个连接, 如需更高并发请调大 memoryGb 或收紧后端连接池 maxPoolSize`,
    `Requested ${expected} connections exceeds safe ceiling for ${memGb} GB RAM: capped at ${ceiling} connections; increase memoryGb or tighten application maxPoolSize`,
  );

export const formatTightAppPoolWarning = (
  appCount: number,
  maxIncomingConnections: number,
  recommendedMaxPoolSize: number,
  locale?: CoddLocale,
): string =>
  loc(
    locale,
    `当前 ${appCount} 个业务库共享 maxIncomingConnections=${maxIncomingConnections}, 扣除系统预留与驱动 SDAM 监控连接后每应用安全连接池上限仅约 maxPoolSize=${recommendedMaxPoolSize}; 建议调高 memoryGb / expectedAppConnections 或严格收紧各服务连接池并显式设置 appName`,
    `${appCount} apps share maxIncomingConnections=${maxIncomingConnections}; after reserving system & driver SDAM sockets, safe per-app pool budget is only ~maxPoolSize=${recommendedMaxPoolSize}. Raise memoryGb/expectedAppConnections or strictly cap per-service maxPoolSize and set appName`,
  );

export const buildSizingPresentation = (
  input: SizingTextInput,
): { hardwareSummary: string; steps: FormulaStepData[] } => {
  const {
    cpuLimit,
    memGb,
    diskGb,
    memResGb,
    memoryLimitPodman,
    memoryReservationPodman,
    wtRatio,
    wtCacheGb,
    nonCacheMarginGb,
    maxIncomingConnections,
    maxConnsFormula,
    oplogSizeMb,
    oplogRatio,
    blockCompressor,
    slowOpThresholdMs,
    nofileUlimit,
    stopGracePeriodSec,
    workload,
    locale,
  } = input;

  const hardwareSummary = loc(
    locale,
    `${cpuLimit} 核 · ${memGb} GB 内存 · ${diskGb} GB 硬盘 · ${WORKLOAD_ZH[workload]}`,
    `${cpuLimit} Cores · ${memGb} GB RAM · ${diskGb} GB Disk · ${WORKLOAD_EN[workload]}`,
  );

  const memFormula =
    memGb <= 2
      ? loc(
          locale,
          `小内存保底 ${memoryReservationPodman} 软保护线`,
          `Small-RAM floor ${memoryReservationPodman} soft reservation`,
        )
      : loc(
          locale,
          `软保护 ${memoryReservationPodman} / 硬上限 ${memoryLimitPodman}`,
          `Soft reserve ${memoryReservationPodman} / Hard limit ${memoryLimitPodman}`,
        );

  const steps: FormulaStepData[] = [
    {
      key: 'WT_CACHE_GB',
      label: loc(locale, '热数据内存缓存', 'WiredTiger Cache'),
      value: `${wtCacheGb} GB`,
      formula: `max(0.25, ${wtRatio} x (${memGb}G - 1G))`,
      plainReason: loc(
        locale,
        `留出 ${nonCacheMarginGb} GB 余量给网络连接与查询排序, 防止内存爆满`,
        `Reserves ${nonCacheMarginGb} GB headroom for OS page cache, sorting, and client connections`,
      ),
    },
    {
      key: 'MEMORY_RESERVATION',
      label: loc(locale, '容器内存上限', 'Container Memory'),
      value: `${memGb} GB`,
      formula: memFormula,
      plainReason: loc(
        locale,
        `平时用多少占多少, 最高不超过 ${memGb} GB (保底预留 ${memResGb} GB)`,
        `Elastic memory usage capped at ${memGb} GB (${memResGb} GB soft reservation)`,
      ),
    },
    {
      key: 'maxIncomingConnections',
      label: loc(locale, '最大同时连接数', 'Max Connections'),
      value: loc(
        locale,
        `${maxIncomingConnections} 个`,
        `${maxIncomingConnections}`,
      ),
      formula: maxConnsFormula,
      plainReason: loc(
        locale,
        '按剩余内存折算的安全并发上限, 避免连接过多拖垮数据库',
        'Derived from non-cache RAM headroom to prevent OOM under load',
      ),
    },
    {
      key: 'oplogSizeMB',
      label: loc(locale, '主从同步日志池', 'Oplog Window'),
      value: `${oplogSizeMb} MB`,
      formula: `clamp(${diskGb}G x 1024 x ${(oplogRatio * 100).toFixed(0)}%, 990, 51200)`,
      plainReason: loc(
        locale,
        '记录最近的数据变更, 支持多表事务与从节点断线重连后自动追平',
        'Records recent mutations for multi-document transactions and replica catch-up',
      ),
    },
    {
      key: 'blockCompressor',
      label: loc(locale, '存储与网络压缩', 'Compression'),
      value: loc(
        locale,
        `${blockCompressor} 开启`,
        `${blockCompressor} enabled`,
      ),
      formula: formatCompressorFormula(workload, cpuLimit, locale),
      plainReason: formatCompressorPlainReason(workload, cpuLimit, locale),
    },
    {
      key: 'ulimit / grace / slowOp',
      label: loc(locale, '句柄上限与停机保护', 'Limits & Grace'),
      value: `${nofileUlimit} / ${stopGracePeriodSec}s`,
      formula: loc(
        locale,
        `nofile=clamp(连接x4, 65536, 262144; 官方>=64000 对齐 2^16), 停机窗口 ${stopGracePeriodSec}s`,
        `nofile=clamp(conns x 4, 65536, 262144; MongoDB >=64000 aligned to 2^16), grace ${stopGracePeriodSec}s`,
      ),
      plainReason: loc(
        locale,
        `容器显式提升文件句柄至 ${nofileUlimit} (>=64000), 进程数继承宿主机合法上限以兼容 rootless Podman; 重启最多等 ${stopGracePeriodSec} 秒安全刷盘, 慢查询线 ${slowOpThresholdMs}ms`,
        `Raises nofile to ${nofileUlimit} (>=64000) while inheriting host nproc for rootless Podman; grants ${stopGracePeriodSec}s graceful flush on stop, slowOp threshold ${slowOpThresholdMs}ms`,
      ),
    },
  ];

  return { hardwareSummary, steps };
};

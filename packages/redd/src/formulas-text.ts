/**
 * `formulas.ts` 的双语展示文案与告警构建辅助 (内部模块, 不进入公开 `.d.ts`)。
 */
import type {
  FormulaStep,
  KernelTuningSpec,
  WorkloadType,
} from './formulas.ts';
import { type ReddLocale, loc } from './locale.ts';
import type { MaxmemoryPolicy, PersistenceMode } from './types.ts';

export interface SizingPresentationInput {
  cpuCores: number;
  cpuLimit: number;
  memGb: number;
  diskGb: number;
  memoryLimitPodman: string;
  memoryReservationPodman: string;
  persistence: PersistenceMode;
  maxmemoryRatio: number;
  maxmemoryMb: number;
  maxmemoryBytes: number;
  maxmemoryPolicy: MaxmemoryPolicy;
  ioThreads: number;
  ioThreadsDoReads: boolean;
  activedefrag: boolean;
  lazyfree: boolean;
  jemallocBgThread: boolean;
  maxclients: number;
  maxclientsFormula: string;
  tcpBacklog: number;
  nofileUlimit: number;
  replBacklogSizeMb: number;
  stopGracePeriodSec: number;
  slowlogUs: number;
  hz: number;
  kernel: KernelTuningSpec;
  workload: WorkloadType;
  locale?: ReddLocale;
}

export const VALID_WORKLOADS: ReadonlySet<string> = new Set([
  'cache',
  'balanced',
  'write-heavy',
  'read-heavy',
]);

export const VALID_PERSISTENCE: ReadonlySet<string> = new Set([
  'memory-only',
  'rdb',
  'aof',
  'hybrid',
]);

export const VALID_MAXMEMORY_POLICIES: ReadonlySet<string> = new Set([
  'allkeys-lru',
  'allkeys-lfu',
  'volatile-lru',
  'volatile-lfu',
  'allkeys-random',
  'volatile-random',
  'volatile-ttl',
  'noeviction',
]);

export const formatInvalidMaxmemoryPolicyError = (
  policy: unknown,
  locale?: ReddLocale,
): string =>
  loc(
    locale,
    `不支持的 maxmemoryPolicy "${String(policy)}"`,
    `Unsupported maxmemoryPolicy "${String(policy)}"`,
  );

export const SAFE_PORT_CANDIDATES: readonly number[] = (() => {
  const excluded = new Set<number>([
    10050, 10051, 10080, 10250, 10255, 10256, 10257, 10259, 10809, 11211, 11214,
    12345, 15672, 15692, 16379, 16380, 18080, 18888, 20000, 21810, 22222, 23333,
    25565, 25672, 26257, 26379, 26380, 27000, 27017, 27018, 27019, 27020, 28017,
    28080, 28888,
  ]);
  const list: number[] = [];
  for (let p = 10002; p <= 29997; p += 3) {
    if (!excluded.has(p)) list.push(p);
  }
  return list;
})();

export const formatLowMemoryWarning = (
  memoryGb: number,
  locale?: ReddLocale,
): string =>
  loc(
    locale,
    `当前内存仅 ${memoryGb} GB (生产建议 >= 1 GB, 启用持久化时建议 >= 2 GB 以预留 fork COW 空间)`,
    `Memory is only ${memoryGb} GB (>= 1 GB recommended for production, >= 2 GB with persistence for fork COW headroom)`,
  );

export const formatConnectionCapWarning = (
  expectedAppConnections: number,
  memGb: number,
  hardCeiling: number,
  locale?: ReddLocale,
): string =>
  loc(
    locale,
    `期望连接数 ${expectedAppConnections} (含 1.25x 冗余) 超出 ${memGb} GB 内存安全上限 (${hardCeiling}), 已自动封顶至 ${hardCeiling}; 请调高 memoryGb 或收紧连接池`,
    `Expected connections ${expectedAppConnections} (with 1.25x margin) exceed the RAM-safe ceiling (${hardCeiling}) for ${memGb} GB; capped at ${hardCeiling} — increase memoryGb or shrink client pools`,
  );

const formatMaxmemoryLabel = (mb: number): string =>
  mb >= 1024
    ? `${(mb / 1024).toFixed(2).replace(/\.?0+$/, '')} GiB (${mb} MiB)`
    : `${mb} MiB`;

export const buildSizingPresentation = (
  input: SizingPresentationInput,
): { hardwareSummary: string; steps: FormulaStep[] } => {
  const { locale } = input;
  const hardwareSummary = `${input.cpuCores}C / ${input.memGb}G RAM / ${input.diskGb}G Disk (${input.workload}, ${input.persistence})`;

  const pct = Math.round(input.maxmemoryRatio * 100);
  const ioSummary =
    input.ioThreads > 1
      ? `io-threads=${input.ioThreads}, do-reads=${input.ioThreadsDoReads ? 'yes' : 'no'}`
      : 'io-threads=1 (single-thread)';
  const bgSummary = `defrag=${input.activedefrag ? 'yes' : 'no'}, lazyfree=${input.lazyfree ? 'yes' : 'no'}, jemalloc-bg=${input.jemallocBgThread ? 'yes' : 'no'}`;

  const steps: FormulaStep[] = [
    {
      key: 'container',
      label: loc(locale, '容器与 K8s 配额', 'Container & K8s Quota'),
      value: `CPU ${input.cpuLimit}C · RAM ${input.memoryLimitPodman} (res ${input.memoryReservationPodman})`,
      formula:
        input.cpuCores < 2
          ? 'cpuLimit = cpuCores x 0.9 (reserve 10% for OS); K8s req == lim (Guaranteed QoS)'
          : 'cpuLimit = cpuCores; K8s req == lim (Guaranteed QoS)',
      plainReason:
        input.cpuCores < 2
          ? loc(
              locale,
              '<2 核环境预留 10% CPU 防宿主抖动, K8s CPU/内存均设 requests==limits (Guaranteed QoS) 防 OOM 驱逐',
              'Reserves 10% CPU on <2C hosts to avoid starvation; K8s sets CPU & memory requests == limits (Guaranteed QoS) to prevent OOM eviction',
            )
          : loc(
              locale,
              '2 核及以上全额分配 CPU 配额, K8s CPU/内存均设 requests==limits (Guaranteed QoS) 防 OOM 驱逐',
              'Allocates full CPU quota on >=2C hosts; K8s sets CPU & memory requests == limits (Guaranteed QoS) to prevent OOM eviction',
            ),
    },
    {
      key: 'maxmemory',
      label: loc(locale, 'Redis 内存上限', 'Redis maxmemory'),
      value: `${formatMaxmemoryLabel(input.maxmemoryMb)} · ${input.maxmemoryPolicy}`,
      formula: `floor1MiB(${input.memGb} GiB x ${pct}%) = ${input.maxmemoryBytes} B`,
      plainReason:
        input.persistence === 'memory-only'
          ? loc(
              locale,
              `纯内存模式无 fork COW 峰值, 分配 ${pct}% 内存给数据, 余量供客户端缓冲与 allocator`,
              `Memory-only mode has no fork COW spike; allocates ${pct}% for data and leaves headroom for client buffers & allocator`,
            )
          : loc(
              locale,
              `持久化模式 (${input.persistence}) 按 ${pct}% 封顶, 留足 ${100 - pct}% 物理内存吸收 BGSAVE/AOF rewrite 写时复制 (COW)`,
              `Persistence (${input.persistence}) caps at ${pct}%, preserving ${100 - pct}% RAM for BGSAVE/AOF rewrite copy-on-write headroom`,
            ),
    },
    {
      key: 'threads',
      label: loc(locale, 'I/O 线程与后台维护', 'I/O Threads & Background'),
      value: `${ioSummary} · ${bgSummary}`,
      formula:
        input.cpuCores < 4
          ? 'cpu < 4 -> io-threads=1; cpu >= 2 -> lazyfree/jemalloc-bg=yes; cpu >= 2 && RAM >= 2G -> defrag=yes'
          : `clamp(floor(${input.cpuCores} x 0.75), 2, min(8, ${Math.floor(input.cpuCores)} - 1)) = ${input.ioThreads}`,
      plainReason: loc(
        locale,
        '4 核以下禁用 I/O 多线程避开上下文切换开销; 4 核及以上始终至少预留 1 核给 OS 与持久化子进程',
        'Disables I/O threads below 4 cores to avoid context-switch overhead; on >=4 cores always reserves >=1 core for OS & fork',
      ),
    },
    {
      key: 'connections',
      label: loc(locale, '连接上限与队列对齐', 'Connections & Backlog'),
      value: `maxclients=${input.maxclients} · backlog=${input.tcpBacklog} · nofile=${input.nofileUlimit}`,
      formula: `${input.maxclientsFormula}; nofile >= maxclients + 1024; somaxconn >= 2 x backlog`,
      plainReason: loc(
        locale,
        '统一推导连接数、TCP 半连接队列与句柄上限, 消除 tcp-backlog 被 Linux somaxconn 静默截断的隐患',
        'Co-derives maxclients, tcp-backlog, and nofile so Linux somaxconn never silently truncates tcp-backlog',
      ),
    },
    {
      key: 'kernel',
      label: loc(locale, '四层内核参数联动', 'VM / PVE Kernel Sysctl'),
      value: `VM somaxconn=${input.kernel.vmSomaxconn}, file-max=${input.kernel.vmFileMax} (PVE conntrack=${input.kernel.pveNfConntrackMax})`,
      formula: `VM file-max >= 4 x nofile; PVE conntrack = min(4194304, 8 x VM ${input.kernel.vmNfConntrackMax})`,
      plainReason: loc(
        locale,
        '同步输出 VM 与 PVE 宿主机参考 sysctl 与 THP 关闭脚本, 保证宿主层恒大于容器层配额',
        'Emits aligned VM and PVE host reference sysctl + THP disable script so host limits always exceed container limits',
      ),
    },
    {
      key: 'ops',
      label: loc(locale, '复制缓冲、慢日志与停机', 'Repl, Slowlog & Grace'),
      value: `repl-backlog=${input.replBacklogSizeMb}MB · slowlog=${input.slowlogUs / 1000}ms · hz=${input.hz} · grace=${input.stopGracePeriodSec}s`,
      formula: `replBacklog=clamp(round16(RAM x 16MB), 16, 512); replBufHard >= 2 x replBacklog`,
      plainReason: loc(
        locale,
        '确保副本输出缓冲区硬顶严格 >= 复制积压缓冲区, 并预留足够优雅停机窗口完成落盘',
        'Guarantees replica output buffer hard limit >= repl-backlog-size and sufficient stop grace period for flushing',
      ),
    },
  ];

  return { hardwareSummary, steps };
};

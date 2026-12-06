/**
 * `@iyowei/doze` 公共领域类型、配置契约与可注入传输接口 (纯类型声明, 零运行时副作用)。
 */
import type { DozeLocale } from './locale.ts';

/** 远端目标操作系统类型 */
export type DozeOs = 'windows' | 'linux' | 'macos';

/** 远端操作系统偏好 (`auto` 表示经 SSH 自动识别) */
export type DozeOsPreference = 'auto' | DozeOs;

/** 休眠模式: `sleep` (S3 / Modern Standby S0ix) 或 `hibernate` (深度休眠 S4) */
export type DozeMode = 'sleep' | 'hibernate';

/** 下线确认探测途径 */
export type DozeProbeMethod = 'none' | 'tcp' | 'ssh';

/** 单个可选配置的目标主机条目 */
export interface DozeTargetConfig {
  /** SSH 目标别名 (`~/.ssh/config` Host) 或 `user@host` */
  ssh: string;
  /** 远端目标操作系统 (缺省 `'auto'`) */
  os?: DozeOsPreference;
  /** 可选显式下线探测主机名/IP (覆盖 `ssh -G` 解析出的 hostname) */
  host?: string;
  /** 可选显式下线探测 TCP 端口 (缺省取 `ssh -G` 端口或 `22`) */
  port?: number;
  /** 默认是否使用深度休眠 S4 (`hibernate`, 缺省 `false`) */
  hibernate?: boolean;
  /** 远端脱离延迟触发毫秒数 (`0..600_000`, 缺省 `1_500`) */
  delayMs?: number;
  /** 等待主机下线确认超时毫秒数 (`1_000..300_000`, 缺省 `30_000`) */
  waitTimeoutMs?: number;
  /** 单次 SSH 命令连接与执行超时毫秒数 (`2_000..60_000`, 缺省 `10_000`) */
  sshTimeoutMs?: number;
  /** 可选备注说明 */
  note?: string;
}

/** 可选配置文件格式 (`config.json` v1) */
export interface DozeConfig {
  version: 1;
  defaultTarget?: string;
  targets: Record<string, DozeTargetConfig>;
}

/** 已解析的配置加载结果 */
export interface LoadedDozeConfig {
  path: string;
  config: DozeConfig;
}

/** 解析配置路径与环境所需的上下文参数 */
export interface DozePathContext {
  configPath?: string;
  platform?: NodeJS.Platform;
  homedir?: string;
  env?: Record<string, string | undefined>;
}

/** 本机 `ssh -G` 解析出的远端连接端点摘要 */
export interface SshEndpointInfo {
  hostname?: string;
  port: number;
  user?: string;
  proxyJump?: string;
  proxyCommand?: string;
}

/** TCP 端口连通探测结果 */
export interface TcpProbeResult {
  reachable: boolean;
  latencyMs: number;
  reason?: string;
}

/** 阻止主机进入睡眠的活跃唤醒锁条目 (`powercfg /requests` / `systemd-inhibit` / `pmset -g assertions`) */
export interface SleepBlocker {
  category: string;
  process: string;
  reason?: string;
}

/** 远端休眠告警条目 */
export interface DozeWarning {
  code:
    'PROBE_HOST_UNRESOLVED' | 'PROXY_JUMP_SSH_PROBE' | 'BLOCKERS_UNAVAILABLE';
  message: string;
}

/** 远程休眠阶段进度事件 (供 CLI 流光进度条实时刷新) */
export type DozeProgressEvent =
  | { phase: 'precheck'; host: string; port: number }
  | { phase: 'detect-os'; ssh: string }
  | { phase: 'dispatch'; ssh: string; os: DozeOs; mode: DozeMode }
  | {
      phase: 'waiting';
      endpoint: string;
      elapsedMs: number;
      timeoutMs: number;
      attempt: number;
    };

/** 远程休眠主流程入参 */
export interface DozeTargetOptions extends DozePathContext {
  /** 配置别名或直接传入 SSH 目标 (如 `win` / `user@192.168.1.50`; 省略时读取 config 的 `defaultTarget`) */
  target?: string;
  /** 覆盖远端操作系统偏好 (缺省来自配置或 `'auto'`) */
  os?: DozeOsPreference;
  /** 覆盖下线探测主机地址 */
  host?: string;
  /** 覆盖下线探测 TCP 端口 */
  port?: number;
  /** 是否进入深度休眠 S4 (缺省来自配置或 `false`) */
  hibernate?: boolean;
  /** 远端脱离延迟毫秒数 (缺省来自配置或 `1_500`) */
  delayMs?: number;
  /** 是否等待确认主机下线 (缺省 `true`) */
  wait?: boolean;
  /** 等待主机下线超时毫秒数 (缺省来自配置或 `30_000`) */
  waitTimeoutMs?: number;
  /** 单次 SSH 超时毫秒数 (缺省来自配置或 `10_000`) */
  sshTimeoutMs?: number;
  /** 下线确认轮询间隔毫秒数 (缺省 TCP `1_000` / SSH `2_500`) */
  pollIntervalMs?: number;
  /** 仅预览执行计划, 绝不执行远端休眠 */
  dryRun?: boolean;
  /** 即使 TCP 预检离线也强制尝试经 SSH 下发休眠 */
  force?: boolean;
  /** 错误、告警与诊断文案语言 (缺省 `'zh'`) */
  locale?: DozeLocale;
  /** 进度回调 */
  onProgress?: (event: DozeProgressEvent) => void;
  /** 可选取消信号 (中断探测与等待轮询并抛 `CANCELLED`) */
  signal?: AbortSignal;
}

/** 远程休眠执行结果报告 */
export interface DozeReport {
  target: string;
  ssh: string;
  os: DozeOs | 'auto';
  mode: DozeMode;
  status: 'already-offline' | 'dry-run' | 'dispatched' | 'asleep' | 'timeout';
  dispatched: boolean;
  delayMs: number;
  probeMethod: DozeProbeMethod;
  host?: string;
  port?: number;
  remoteCommand?: string;
  plannedCommand?: string;
  warnings: DozeWarning[];
  elapsedMs: number;
}

/** 远端主机只读诊断结果 (由内部 SSH 传输返回给 `diagnoseDoze`) */
export interface RemoteDoctorInspectResult {
  os: DozeOs;
  canSleep: boolean;
  hibernateAllowed?: boolean;
  suspendAllowed?: boolean;
  sleepCommand?: string;
  blockers: SleepBlocker[];
  blockersNote?: string;
  reason?: string;
}

/** `doze doctor` 只读诊断报告 */
export interface DozeDoctorReport {
  configPath: string;
  configExists: boolean;
  configError?: string;
  targetName?: string;
  targetFromConfig?: boolean;
  ssh?: string;
  sshBinAvailable: boolean;
  sshBin?: string;
  endpoint?: SshEndpointInfo;
  tcpReachable?: boolean;
  tcpLatencyMs?: number;
  sshReachable?: boolean;
  remoteOs?: DozeOs;
  canSleep?: boolean;
  hibernateAllowed?: boolean;
  suspendAllowed?: boolean;
  sleepCommand?: string;
  blockers: SleepBlocker[];
  blockersNote?: string;
  warnings: DozeWarning[];
  error?: string;
}

/** 底层网络探测可注入依赖 */
export interface DozeNetworkDeps {
  probeTcp?: (
    host: string,
    port: number,
    timeoutMs: number,
    signal?: AbortSignal,
  ) => Promise<TcpProbeResult>;
}

/** SSH 传输与远端诊断可注入依赖 (供单测与契约测试全隔离替身) */
export interface DozeSshDeps {
  findSshBinary?: () => string | null;
  resolveEndpoint?: (options: {
    ssh: string;
    timeoutMs: number;
    signal?: AbortSignal;
    locale?: DozeLocale;
  }) => Promise<SshEndpointInfo | null>;
  detectOs?: (options: {
    ssh: string;
    timeoutMs: number;
    signal?: AbortSignal;
    locale?: DozeLocale;
  }) => Promise<DozeOs>;
  dispatchSleep?: (options: {
    ssh: string;
    os: DozeOs;
    mode: DozeMode;
    delayMs: number;
    timeoutMs: number;
    signal?: AbortSignal;
    locale?: DozeLocale;
  }) => Promise<{ remoteCommand?: string }>;
  probeSshReachable?: (options: {
    ssh: string;
    timeoutMs: number;
    signal?: AbortSignal;
    locale?: DozeLocale;
  }) => Promise<boolean>;
  inspectHost?: (options: {
    ssh: string;
    osPreference: DozeOsPreference;
    timeoutMs: number;
    signal?: AbortSignal;
    locale?: DozeLocale;
  }) => Promise<{
    reachable: boolean;
    inspect?: RemoteDoctorInspectResult;
    reason?: string;
  }>;
}

/** 时钟与延迟可注入依赖 */
export interface DozeClockDeps {
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
}

/** 综合控制器依赖注入项 */
export interface DozeDeps {
  network?: DozeNetworkDeps;
  ssh?: DozeSshDeps;
  clock?: DozeClockDeps;
}

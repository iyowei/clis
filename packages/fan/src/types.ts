/**
 * `@iyowei/fan` 公共领域类型、持久化契约与传输抽象 (纯类型声明, 零运行时副作用)。
 */
import type { FanLocale } from './locale.ts';

export type FanMode = 'auto' | 'manual';

/** 手动转速控制策略: `'floor'` 表示保底下限 (高温时允许守护自动提速), `'fixed'` 表示锁死固定转速 */
export type ManualControlStrategy = 'floor' | 'fixed';

/** 单把风扇的实时状态快照 */
export interface FanInfo {
  index: number;
  actualRpm: number;
  targetRpm: number;
  minRpm: number;
  maxRpm: number;
  mode: FanMode;
  percent: number;
}

/** 持久化存储中单把风扇的目标配置 */
export type PersistedFanEntry =
  | { mode: 'auto' }
  | {
      mode: 'manual';
      kind: 'rpm' | 'percent';
      value: number;
      /** 缺省视为 `'floor'` (保底下限 + 高温自动升速) */
      strategy?: ManualControlStrategy;
    };

/** 持久化状态文件格式 (`state.json` v1) */
export interface FanPersistedState {
  version: 1;
  updatedAt: string;
  /** 可选自定义积极散热起始温度阈值 (°C, 允许 30–85°C; 缺省表示默认 45°C, 同时作用于 `auto` 与 `floor` 模式) */
  boostTempC?: number;
  /** 可选自定义积极散热满速温度阈值 (°C, 允许 35–95°C 且至少高于起始温度 5°C; 缺省时起始温度 `<= 58°C` 回落 `63°C`, 旧版高起始温度 `> 58°C` 自动顺延 `min(95, boostTempC + 18)`) */
  boostFullTempC?: number;
  fans: Record<string, PersistedFanEntry>;
}

/** 告警条目 (结构化判别码 + 人类可读提示) */
export interface FanWarning {
  code:
    | 'FAN_CLAMPED'
    | 'MACS_FAN_CONTROL_RUNNING'
    | 'STATE_CORRUPT'
    | 'EXTERNAL_AUTO_OVERRIDE'
    | 'DAEMON_SYNC_FAILED';
  message: string;
  fanIndex?: number;
  /** 可选结构化明细 (供渲染层避免从 message 正则拆解) */
  detail?: string;
}

/** 转速设定目标 (绝对 RPM 或 `[min, max]` 区间百分比) */
export type SpeedSpec =
  { kind: 'rpm'; rpm: number } | { kind: 'percent'; percent: number };

/** 面向单次操作的风扇筛选参数 */
export interface TargetFanOptions {
  fanIndex?: number;
  /** 是否自动记住到持久化配置 (默认 true; 传 false 表示仅本次生效) */
  persist?: boolean;
}

/** 支持切换保底下限或锁定恒定转速的参数 */
export interface MinFanOptions extends TargetFanOptions {
  /** 是否锁定为固定转速而不随高温自动提速 (默认 false, 即保底下限模式) */
  fixed?: boolean;
}

/** 手动设置指定转速的参数 */
export interface SetSpeedOptions extends MinFanOptions {
  speed: string | SpeedSpec;
}

/** 设置或重置系统积极散热温度阈值的参数 (支持单起始温度、双参数或 `'45..63'` 区间语法) */
export interface SetBoostTempOptions {
  /** 起始温度 (30–85°C, 如 `50` / `'50°C'`)、区间 (`'45..63'`) 或 `'default'` / `'reset'` 恢复默认 `45°C..63°C` */
  temp: string | number;
  /** 可选满速温度 (35–95°C, 须比起始温度至少高 5°C; 缺省时保留当前满速温度, 默认 `63°C`) */
  fullTemp?: string | number;
}

/** 守护同步动作结果 */
export type PersistDaemonAction = 'unchanged' | 'installed' | 'updated';

/** 触发后台守护提权同步的原因 (供 CLI 在 sudo 密码提示前向用户温和说明) */
export type DaemonSyncReason =
  'install' | 'migrate-legacy' | 'upgrade' | 'restart';

/** 确保守护服务已安装且原生辅助程序 `fan-helper` 与 plist 为最新版的返回结果 */
export interface PersistDaemonSyncResult {
  status: PersistDaemonStatus;
  action: PersistDaemonAction;
  /** 是否刚完成旧版 Python `fan-daemon.py` 到原生 `fan-helper` 的无损迁移 */
  migratedFromLegacy?: boolean;
}

/** 查询或变更操作后的统一返回结构 */
export interface FanStatusReport {
  fans: FanInfo[];
  /** 当前芯片/核心热点温度 (°C, 仅在硬件传感器可读且正常时附带) */
  hotspotTempC?: number;
  macsFanControlRunning: boolean;
  warnings: FanWarning[];
  persisted?: FanPersistedState | null;
  didPersist?: boolean;
  daemonAction?: PersistDaemonAction;
  daemonMigratedFromLegacy?: boolean;
}

/** 单次写入动作 (用于批处理底层 AppleSMC 调用) */
export type FanWriteRequest =
  | { kind: 'manual'; fanIndex: number; targetRpm: number }
  | { kind: 'auto'; fanIndex: number };

/** 可注入的底层硬件传输接口 (供 macOS AppleSMC 真机实现与测试桩共享) */
export interface FanTransport {
  readFans(): FanInfo[];
  applyWrites(requests: readonly FanWriteRequest[]): FanInfo[];
  isMacsFanControlRunning(): boolean;
  /** 可选读取最近一次采样到的芯片热点温度 (°C, 不可用时返回 undefined) */
  readHotspotTempC?(): number | undefined;
}

/** 可注入的持久化状态存储接口 */
export interface FanStateStore {
  readonly path: string;
  read(): FanPersistedState | null;
  write(state: FanPersistedState): void;
}

/** 经受控本地 Unix Domain Socket 向 root 守护下发白名单写指令的参数 */
export interface FanDaemonIpcMutateInput {
  requests: readonly FanWriteRequest[];
  persist: boolean;
  updates?: Readonly<Record<string, PersistedFanEntry>>;
  /** `persist === true` 时可选更新或重置 (`null`) 积极散热起始温度阈值 (°C) */
  boostTempC?: number | null;
  /** `persist === true` 时可选更新或重置 (`null`) 积极散热满速温度阈值 (°C) */
  boostFullTempC?: number | null;
  /** `persist === false` 时是否解除受影响风扇的临时 `--once` 脱离状态 (供 `fan apply` 使用) */
  reattach?: boolean;
}

/** root 守护处理完单次 IPC 写指令后的返回快照 */
export interface FanDaemonIpcMutateResult {
  fans: FanInfo[];
  hotspotTempC?: number;
  persisted?: FanPersistedState | null;
  didPersist: boolean;
}

/** 可注入的本地守护 Unix Domain Socket IPC 客户端接口 */
export interface FanDaemonIpc {
  readonly socketPath: string;
  ping(): boolean;
  waitReady(timeoutMs?: number): boolean;
  mutate(input: FanDaemonIpcMutateInput): FanDaemonIpcMutateResult;
}

/** 开机与唤醒持久化守护服务状态 */
export interface PersistDaemonStatus {
  installed: boolean;
  running: boolean;
  label: string;
  plistPath: string;
  daemonScriptPath: string;
  statePath: string;
  logPath: string;
  /** 本地 IPC Unix Domain Socket 路径 */
  socketPath?: string;
  /** 本地 IPC 通道是否就绪且通过安全校验 (免重复 sudo 写入) */
  ipcReady?: boolean;
  state: FanPersistedState | null;
  /** 读取持久化状态失败时的错误说明 (文件损坏或遇符号链接) */
  stateError?: string;
}

/** 控制器构造选项 */
export interface FanControllerOptions {
  transport?: FanTransport;
  stateStore?: FanStateStore;
  /** 可注入的本地守护 Unix Domain Socket IPC 客户端 (传 false 禁用 IPC, 默认在真机 darwin 启用) */
  daemonIpc?: FanDaemonIpc | false;
  /** 持久化设定 (set/max/min/auto/setBoostTemp 且 persist !== false) 时自动确保后台守护就绪并同步至最新原生辅助程序与 plist (传 false 禁用) */
  ensureDaemon?: (() => PersistDaemonSyncResult) | false;
  /** 宿主平台覆盖 (供跨平台测试注入, 默认取 `process.platform`) */
  platform?: NodeJS.Platform;
  /** 错误、告警与状态明细输出语言 (默认 `'zh'`) */
  locale?: FanLocale;
}

/** 编排层风扇控制器接口 */
export interface FanController {
  status(options?: TargetFanOptions): FanStatusReport;
  set(options: SetSpeedOptions): FanStatusReport;
  max(options?: TargetFanOptions): FanStatusReport;
  min(options?: MinFanOptions): FanStatusReport;
  auto(options?: TargetFanOptions): FanStatusReport;
  apply(): FanStatusReport;
  setBoostTemp(options: SetBoostTempOptions): FanStatusReport;
}
